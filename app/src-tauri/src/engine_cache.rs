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

type WhisperKey = (&'static str, PathBuf);
type LoadWaiter<T> = Arc<(Mutex<LoadState<T>>, Condvar)>;

enum LoadState<T> {
    Pending,
    Ready(Arc<T>),
    Failed,
}

enum Slot<T> {
    Loading(LoadWaiter<T>),
    Ready(Arc<T>),
}

struct Inner<W> {
    activity: Mutex<Activity>,
    changed: Condvar,
    whisper: Mutex<HashMap<WhisperKey, Slot<W>>>,
    onnx: Mutex<Option<Slot<Onnx>>>,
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
        let whisper: Vec<_> = lock(&self.whisper).drain().collect();
        let onnx = lock(&self.onnx).take();
        drop((whisper, onnx));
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

fn wait_for_load<T>(waiter: &LoadWaiter<T>) -> Option<Arc<T>> {
    let mut state = lock(&waiter.0);
    loop {
        match &*state {
            LoadState::Pending => {
                state = waiter.1.wait(state).unwrap_or_else(|e| e.into_inner());
            }
            LoadState::Ready(model) => return Some(Arc::clone(model)),
            LoadState::Failed => return None,
        }
    }
}

fn finish_waiter<T>(waiter: &LoadWaiter<T>, outcome: LoadState<T>) {
    *lock(&waiter.0) = outcome;
    waiter.1.notify_all();
}

fn evict_unreferenced_whisper<W>(
    models: &mut HashMap<WhisperKey, Slot<W>>,
    keep: &WhisperKey,
) -> Vec<Arc<W>> {
    let mut evicted = Vec::new();
    models.retain(|key, slot| {
        if key == keep {
            return true;
        }
        if let Slot::Ready(model) = slot
            && Arc::strong_count(model) == 1
        {
            evicted.push(Arc::clone(model));
            return false;
        }
        true
    });
    evicted
}

struct WhisperLoadGuard<'a, W> {
    inner: &'a Inner<W>,
    key: WhisperKey,
    waiter: LoadWaiter<W>,
    active: bool,
}

impl<W> Drop for WhisperLoadGuard<'_, W> {
    fn drop(&mut self) {
        if !self.active {
            return;
        }
        let mut models = lock(&self.inner.whisper);
        if matches!(models.get(&self.key), Some(Slot::Loading(w)) if Arc::ptr_eq(w, &self.waiter)) {
            models.remove(&self.key);
        }
        drop(models);
        finish_waiter(&self.waiter, LoadState::Failed);
    }
}

struct OnnxLoadGuard<'a, W> {
    inner: &'a Inner<W>,
    waiter: LoadWaiter<Onnx>,
    active: bool,
}

impl<W> Drop for OnnxLoadGuard<'_, W> {
    fn drop(&mut self) {
        if !self.active {
            return;
        }
        let mut cached = lock(&self.inner.onnx);
        if matches!(&*cached, Some(Slot::Loading(w)) if Arc::ptr_eq(w, &self.waiter)) {
            cached.take();
        }
        drop(cached);
        finish_waiter(&self.waiter, LoadState::Failed);
    }
}

impl<W> EngineLease<W> {
    fn whisper_with(
        &self,
        key: &'static str,
        path: &Path,
        load: impl FnOnce() -> Result<W>,
    ) -> Result<Arc<W>> {
        let model_key = (key, path.to_path_buf());
        let mut load = Some(load);
        loop {
            let waiter = {
                let mut models = lock(&self.0.inner.whisper);
                match models.get(&model_key) {
                    Some(Slot::Ready(model)) => {
                        let model = Arc::clone(model);
                        let evicted = if models.len() > 1 {
                            evict_unreferenced_whisper(&mut models, &model_key)
                        } else {
                            Vec::new()
                        };
                        drop(models);
                        drop(evicted);
                        return Ok(model);
                    }
                    Some(Slot::Loading(waiter)) => Arc::clone(waiter),
                    None => {
                        let evicted = evict_unreferenced_whisper(&mut models, &model_key);
                        let waiter = Arc::new((Mutex::new(LoadState::Pending), Condvar::new()));
                        models.insert(model_key.clone(), Slot::Loading(Arc::clone(&waiter)));
                        drop(models);
                        drop(evicted);
                        let mut guard = WhisperLoadGuard {
                            inner: &self.0.inner,
                            key: model_key.clone(),
                            waiter: Arc::clone(&waiter),
                            active: true,
                        };
                        let loaded = Arc::new(load.take().expect("load called once")()?);
                        let post_evicted = {
                            let mut models = lock(&self.0.inner.whisper);
                            let post_evicted = evict_unreferenced_whisper(&mut models, &model_key);
                            if matches!(models.get(&model_key), Some(Slot::Loading(w)) if Arc::ptr_eq(w, &waiter))
                            {
                                models.insert(model_key.clone(), Slot::Ready(Arc::clone(&loaded)));
                            }
                            post_evicted
                        };
                        drop(post_evicted);
                        guard.active = false;
                        finish_waiter(&waiter, LoadState::Ready(Arc::clone(&loaded)));
                        return Ok(loaded);
                    }
                }
            };
            if let Some(model) = wait_for_load(&waiter) {
                return Ok(model);
            }
        }
    }

    pub(crate) fn onnx(&self, load: impl FnOnce() -> Result<Onnx>) -> Result<Arc<Onnx>> {
        let mut load = Some(load);
        loop {
            let waiter = {
                let mut cached = lock(&self.0.inner.onnx);
                match &*cached {
                    Some(Slot::Ready(onnx)) => return Ok(Arc::clone(onnx)),
                    Some(Slot::Loading(waiter)) => Arc::clone(waiter),
                    None => {
                        let waiter = Arc::new((Mutex::new(LoadState::Pending), Condvar::new()));
                        *cached = Some(Slot::Loading(Arc::clone(&waiter)));
                        drop(cached);
                        let mut guard = OnnxLoadGuard {
                            inner: &self.0.inner,
                            waiter: Arc::clone(&waiter),
                            active: true,
                        };
                        let loaded = Arc::new(load.take().expect("load called once")()?);
                        {
                            let mut cached = lock(&self.0.inner.onnx);
                            if matches!(&*cached, Some(Slot::Loading(w)) if Arc::ptr_eq(w, &waiter))
                            {
                                *cached = Some(Slot::Ready(Arc::clone(&loaded)));
                            }
                        }
                        guard.active = false;
                        finish_waiter(&waiter, LoadState::Ready(Arc::clone(&loaded)));
                        return Ok(loaded);
                    }
                }
            };
            if let Some(onnx) = wait_for_load(&waiter) {
                return Ok(onnx);
            }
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

    #[test]
    fn loading_a_second_whisper_key_evicts_an_unreferenced_first_key_before_loading() {
        let cache = Arc::new(EngineCache::new(Duration::from_secs(60)));
        let lease = cache.acquire();
        let first = lease
            .whisper_with("turbo", Path::new("turbo.bin"), || Ok(1))
            .unwrap();
        let first_weak = Arc::downgrade(&first);
        drop(first);
        assert!(first_weak.upgrade().is_some());

        let second = lease
            .whisper_with("large", Path::new("large.bin"), || {
                assert!(
                    first_weak.upgrade().is_none(),
                    "unreferenced previous model must be evicted before loading the next"
                );
                Ok(2)
            })
            .unwrap();
        assert_eq!(*second, 2);
        assert!(first_weak.upgrade().is_none());
    }

    #[test]
    fn loading_a_second_whisper_key_keeps_a_currently_leased_first_key() {
        let cache = Arc::new(EngineCache::new(Duration::from_secs(60)));
        let first_lease = cache.acquire();
        let second_lease = cache.acquire();
        let first = first_lease
            .whisper_with("turbo", Path::new("turbo.bin"), || Ok(1))
            .unwrap();
        let first_weak = Arc::downgrade(&first);

        let second = second_lease
            .whisper_with("large", Path::new("large.bin"), || Ok(2))
            .unwrap();
        assert_eq!(*second, 2);
        assert!(first_weak.upgrade().is_some());
        let first_hit = first_lease
            .whisper_with("turbo", Path::new("turbo.bin"), || Ok(99))
            .unwrap();
        assert!(Arc::ptr_eq(&first, &first_hit));
        drop(first_hit);
        drop(first);

        let second_hit = second_lease
            .whisper_with("large", Path::new("large.bin"), || Ok(99))
            .unwrap();
        assert!(Arc::ptr_eq(&second, &second_hit));
        assert!(first_weak.upgrade().is_none());
    }

    #[test]
    fn distinct_whisper_keys_load_without_holding_the_cache_mutex() {
        let cache = Arc::new(EngineCache::new(Duration::from_secs(60)));
        let a_lease = cache.acquire();
        let b_lease = cache.acquire();
        let barrier = std::sync::Barrier::new(2);
        let (a, b) = thread::scope(|scope| {
            let a = scope.spawn(|| {
                a_lease
                    .whisper_with("turbo", Path::new("turbo.bin"), || {
                        barrier.wait();
                        Ok(1)
                    })
                    .unwrap()
            });
            let b = scope.spawn(|| {
                b_lease
                    .whisper_with("large", Path::new("large.bin"), || {
                        barrier.wait();
                        Ok(2)
                    })
                    .unwrap()
            });
            (a.join().unwrap(), b.join().unwrap())
        });
        assert_eq!((*a, *b), (1, 2));
    }
}
