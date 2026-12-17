use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use annotator_core::asr::whisper::WhisperEngine;
use annotator_core::config;
use annotator_core::diarize::SherpaDiarizer;
use annotator_core::vad::SileroVad;
use anyhow::Result;

use crate::lock;

pub(crate) const IDLE_TIMEOUT: Duration = Duration::from_secs(5 * 60);

pub(crate) struct Onnx {
    pub vad: Arc<SileroVad>,
    pub diarizer: Arc<SherpaDiarizer>,
}

pub(crate) struct EngineCache<W = WhisperEngine> {
    inner: Arc<Inner<W>>,
}

struct Inner<W> {
    activity: Mutex<Activity>,
    changed: Condvar,
    whisper: Mutex<HashMap<(&'static str, PathBuf), Arc<W>>>,
    onnx: Mutex<Option<Arc<Onnx>>>,
}

#[derive(Default)]
struct Activity {
    active: usize,
    idle_since: Option<Instant>,
    reset_after_panic: bool,
    shutdown: bool,
}

pub(crate) struct EngineLease<W = WhisperEngine>(Arc<EngineCache<W>>);

impl<W: Send + Sync + 'static> EngineCache<W> {
    pub(crate) fn new(timeout: Duration) -> Self {
        let inner = Arc::new(Inner {
            activity: Mutex::default(),
            changed: Condvar::new(),
            whisper: Mutex::default(),
            onnx: Mutex::default(),
        });
        let worker = inner.clone();
        thread::spawn(move || worker.evict_when_idle(timeout));
        Self { inner }
    }

    pub(crate) fn acquire(self: &Arc<Self>) -> EngineLease<W> {
        let mut activity = lock(&self.inner.activity);
        activity.active += 1;
        activity.idle_since = None;
        self.inner.changed.notify_one();
        EngineLease(self.clone())
    }
}

impl<W> Inner<W> {
    fn clear_models(&self) {
        lock(&self.whisper).clear();
        lock(&self.onnx).take();
    }

    fn evict_when_idle(&self, timeout: Duration) {
        let mut activity = lock(&self.activity);
        while !activity.shutdown {
            if let Some(since) = activity.idle_since {
                let remaining = timeout.saturating_sub(since.elapsed());
                if remaining.is_zero() {
                    self.clear_models();
                    activity.idle_since = None;
                    continue;
                }
                activity = self
                    .changed
                    .wait_timeout(activity, remaining)
                    .unwrap_or_else(|e| e.into_inner())
                    .0;
            } else {
                activity = self
                    .changed
                    .wait(activity)
                    .unwrap_or_else(|e| e.into_inner());
            }
        }
    }
}

impl<W> Drop for EngineCache<W> {
    fn drop(&mut self) {
        lock(&self.inner.activity).shutdown = true;
        self.inner.changed.notify_one();
    }
}

impl<W> Drop for EngineLease<W> {
    fn drop(&mut self) {
        let mut activity = lock(&self.0.inner.activity);
        activity.active -= 1;
        activity.reset_after_panic |= thread::panicking();
        if activity.active == 0 {
            if std::mem::take(&mut activity.reset_after_panic) {
                self.0.inner.clear_models();
            }
            activity.idle_since = Some(Instant::now());
            self.0.inner.changed.notify_one();
        }
    }
}

impl<W> EngineLease<W> {
    fn whisper_with(
        &self,
        key: &'static str,
        path: &Path,
        load: impl FnOnce() -> Result<W>,
    ) -> Result<Arc<W>> {
        let mut models = lock(&self.0.inner.whisper);
        let model_key = (key, path.to_path_buf());
        match models.entry(model_key) {
            std::collections::hash_map::Entry::Occupied(model) => Ok(model.get().clone()),
            std::collections::hash_map::Entry::Vacant(model) => {
                Ok(model.insert(Arc::new(load()?)).clone())
            }
        }
    }

    pub(crate) fn onnx(&self, load: impl FnOnce() -> Result<Onnx>) -> Result<Arc<Onnx>> {
        let mut cached = lock(&self.0.inner.onnx);
        match cached.as_mut() {
            Some(onnx) => Ok(onnx.clone()),
            None => Ok(cached.insert(Arc::new(load()?)).clone()),
        }
    }
}

impl EngineLease {
    pub(crate) fn whisper(&self, key: &'static str, path: &Path) -> Result<Arc<WhisperEngine>> {
        self.whisper_with(key, path, || {
            Ok(WhisperEngine::load(path, key, config::default_threads())?)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn concurrent_leases_load_a_matching_whisper_model_once() {
        let cache = Arc::new(EngineCache::new(Duration::from_secs(60)));
        let first = cache.acquire();
        let second = cache.acquire();
        let path = Path::new("whisper.bin");
        let barrier = std::sync::Barrier::new(2);
        let (a, b) = thread::scope(|scope| {
            let a = scope.spawn(|| {
                barrier.wait();
                first.whisper_with("base", path, || Ok(1)).unwrap()
            });
            let b = scope.spawn(|| {
                barrier.wait();
                second.whisper_with("base", path, || Ok(2)).unwrap()
            });
            (a.join().unwrap(), b.join().unwrap())
        });
        assert!(Arc::ptr_eq(&a, &b));
        let different = second
            .whisper_with("base", Path::new("different.bin"), || Ok(3))
            .unwrap();
        assert!(!Arc::ptr_eq(&a, &different));
    }

    #[test]
    fn a_panicking_lease_resets_models_after_the_last_active_user_releases() {
        let cache = Arc::new(EngineCache::new(Duration::from_secs(60)));
        let other = cache.acquire();
        let path = Path::new("whisper.bin");
        let model = other.whisper_with("base", path, || Ok(1)).unwrap();
        let probe = Arc::downgrade(&model);
        drop(model);
        let result = std::panic::catch_unwind(|| {
            let _lease = cache.acquire();
            panic!("engine panic");
        });
        assert!(result.is_err());
        assert!(probe.upgrade().is_some());
        drop(other);
        assert!(probe.upgrade().is_none());
    }

    #[test]
    fn reacquiring_cancels_eviction_until_all_leases_end() {
        let timeout = Duration::from_millis(100);
        let cache = Arc::new(EngineCache::new(timeout));
        let path = Path::new("whisper.bin");
        let initial = cache.acquire();
        let model = initial.whisper_with("base", path, || Ok(1)).unwrap();
        let weak = Arc::downgrade(&model);
        drop(model);
        drop(initial);
        let active = cache.acquire();
        let overlapping = cache.acquire();
        drop(active);
        thread::sleep(timeout * 2);
        assert!(weak.upgrade().is_some());
        drop(overlapping);

        let deadline = Instant::now() + Duration::from_secs(5);
        while weak.strong_count() > 0 {
            assert!(
                Instant::now() < deadline,
                "idle timer did not evict Whisper"
            );
            thread::sleep(Duration::from_millis(5));
        }
        let next = cache.acquire();
        assert_eq!(*next.whisper_with("base", path, || Ok(2)).unwrap(), 2);
    }
}
