//! Final-pass queue: one worker thread; engines are loaded on first use and kept.

use std::collections::HashSet;
use std::sync::mpsc::{self, Sender};
use std::sync::{Arc, Mutex};
use std::thread;

use annotator_core::asr::AsrEngine;
use annotator_core::diarize::Diarizer;
use annotator_core::pipeline::{self, CancelToken, Engines, Event, Inputs, Options};
use annotator_core::vad::VoiceDetector;
use anyhow::{Result, bail};
use serde::Serialize;

use crate::library::{Library, Meta, Status};

pub struct LoadedEngines {
    pub asr: Box<dyn AsrEngine>,
    pub diarizer: Box<dyn Diarizer>,
    pub vad: Box<dyn VoiceDetector>,
}

pub type Loader = Box<dyn Fn() -> Result<LoadedEngines> + Send>;
pub type Notify = Arc<dyn Fn(JobEvent) + Send + Sync>;

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum JobEvent {
    Updated { meta: Meta },
    Progress { id: String, stage: String, done: usize, total: usize },
}

#[derive(Default)]
struct Shared {
    /// Queued and not started; removing an id here cancels it.
    pending: HashSet<String>,
    running: Option<(String, CancelToken)>,
}

pub struct Jobs {
    tx: Sender<String>,
    shared: Arc<Mutex<Shared>>,
    library: Library,
    notify: Notify,
}

impl Jobs {
    pub fn start(library: Library, loader: Loader, notify: Notify) -> Self {
        let (tx, rx) = mpsc::channel::<String>();
        let shared = Arc::new(Mutex::new(Shared::default()));
        let mut worker = Worker {
            library: library.clone(),
            loader,
            engines: None,
            shared: shared.clone(),
            notify: notify.clone(),
        };
        thread::spawn(move || {
            for id in rx {
                worker.run(&id);
            }
        });
        Self { tx, shared, library, notify }
    }

    /// Marks the meeting queued and adds it to the queue.
    pub fn enqueue(&self, id: &str, num_speakers: Option<usize>) -> Result<Meta> {
        {
            let mut shared = self.shared.lock().unwrap();
            if shared.pending.contains(id) || is_running(&shared, id) {
                bail!("This meeting is already being transcribed.");
            }
            shared.pending.insert(id.to_string());
        }
        let updated = self.library.update(id, |m| {
            m.status = Status::Queued;
            m.error = None;
            m.num_speakers = num_speakers;
        });
        let meta = match updated {
            Ok(meta) => meta,
            Err(e) => {
                self.shared.lock().unwrap().pending.remove(id);
                return Err(e);
            }
        };
        (self.notify)(JobEvent::Updated { meta: meta.clone() });
        self.tx.send(id.to_string())?;
        Ok(meta)
    }

    /// Stops the running job at its next checkpoint, or drops a queued one right away.
    pub fn cancel(&self, id: &str) -> Result<()> {
        let mut shared = self.shared.lock().unwrap();
        if let Some((running, token)) = &shared.running
            && running == id
        {
            token.cancel();
        } else if shared.pending.remove(id) {
            let meta = self.library.update(id, |m| m.status = Status::Cancelled)?;
            (self.notify)(JobEvent::Updated { meta });
        }
        Ok(())
    }

    /// Queued or running.
    pub fn is_busy(&self, id: &str) -> bool {
        let shared = self.shared.lock().unwrap();
        shared.pending.contains(id) || is_running(&shared, id)
    }
}

fn is_running(shared: &Shared, id: &str) -> bool {
    shared.running.as_ref().is_some_and(|(running, _)| running == id)
}

struct Worker {
    library: Library,
    loader: Loader,
    engines: Option<LoadedEngines>,
    shared: Arc<Mutex<Shared>>,
    notify: Notify,
}

impl Worker {
    fn run(&mut self, id: &str) {
        let token = CancelToken::default();
        {
            let mut shared = self.shared.lock().unwrap();
            if !shared.pending.remove(id) {
                return; // cancelled while queued, or a duplicate after re-queueing
            }
            shared.running = Some((id.to_string(), token.clone()));
        }
        let result = self.transcribe(id, &token);
        self.shared.lock().unwrap().running = None;
        let cancelled = token.is_cancelled();
        let updated = self.library.update(id, |m| match &result {
            _ if cancelled => m.status = Status::Cancelled,
            Ok(duration) => {
                m.status = Status::Ready;
                m.duration_s = *duration;
            }
            Err(e) => {
                m.status = Status::Failed;
                m.error = Some(format!("{e:#}"));
            }
        });
        if let Ok(meta) = updated {
            (self.notify)(JobEvent::Updated { meta });
        }
    }

    fn transcribe(&mut self, id: &str, token: &CancelToken) -> Result<f64> {
        let meta = self.library.update(id, |m| m.status = Status::Transcribing)?;
        (self.notify)(JobEvent::Updated { meta: meta.clone() });
        let progress = |stage: &str, done: usize, total: usize| {
            (self.notify)(JobEvent::Progress { id: id.to_string(), stage: stage.to_string(), done, total })
        };
        if self.engines.is_none() {
            progress("load", 0, 0);
            self.engines = Some((self.loader)()?);
        }
        let engines = self.engines.as_ref().expect("loaded above");
        let on_event = |event: Event| match event {
            Event::Stage(stage) => progress(stage, 0, 0),
            Event::Clips { done, total } => progress("transcribe", done, total),
            Event::Warning(w) => eprintln!("meeting {id}: {w}"),
        };
        let transcript = pipeline::run(
            &Inputs { main: self.library.audio_path(&meta), system: None },
            &Engines {
                asr: engines.asr.as_ref(),
                diarizer: engines.diarizer.as_ref(),
                vad: engines.vad.as_ref(),
            },
            &Options { num_speakers: meta.num_speakers, ..Options::default() },
            token,
            &on_event,
        )?;
        self.library.save_transcript(id, &transcript)?;
        Ok(transcript.audio.duration_s)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::time::{Duration, Instant};

    use annotator_core::diarize::Turn;
    use annotator_core::asr::AsrOptions;
    use annotator_core::vad::Speech;

    use crate::library::Source;

    struct FakeVad;
    impl VoiceDetector for FakeVad {
        fn regions(&self, _pcm: &[f32]) -> annotator_core::Result<Vec<Speech>> {
            Ok(vec![Speech { start: 0.0, end: 2.0 }])
        }
    }

    /// Blocks in `diarize` until the test sends on the gate (when one is set).
    struct FakeDiarizer {
        gate: Option<Mutex<mpsc::Receiver<()>>>,
        fail: bool,
    }
    impl Diarizer for FakeDiarizer {
        fn diarize(&self, _pcm: &[f32], _n: Option<usize>) -> annotator_core::Result<Vec<Turn>> {
            if let Some(gate) = &self.gate {
                gate.lock().unwrap().recv().unwrap();
            }
            if self.fail {
                return Err(annotator_core::Error::Diarization("boom".into()));
            }
            Ok(vec![Turn { speaker: 0, start: 0.0, end: 2.0 }])
        }
        fn name(&self) -> String {
            "fake".into()
        }
    }

    struct FakeAsr(Arc<AtomicUsize>);
    impl AsrEngine for FakeAsr {
        fn transcribe(&self, _clip: &[f32], _o: &AsrOptions) -> annotator_core::Result<String> {
            self.0.fetch_add(1, Ordering::SeqCst);
            Ok("rapat dimulai".into())
        }
        fn name(&self) -> String {
            "fake".into()
        }
    }

    struct Setup {
        _dir: tempfile::TempDir,
        lib: Library,
        jobs: Jobs,
        events: Arc<Mutex<Vec<JobEvent>>>,
        asr_calls: Arc<AtomicUsize>,
    }

    /// `gate`: diarize waits for a message per job; `fail`: diarize errors; `load_fails`: first load errors.
    fn setup(gate: Option<mpsc::Receiver<()>>, fail: bool, load_fails: bool) -> Setup {
        let dir = tempfile::tempdir().unwrap();
        let lib = Library::new(dir.path().join("meetings"));
        let events = Arc::new(Mutex::new(Vec::new()));
        let asr_calls = Arc::new(AtomicUsize::new(0));
        let gate = Mutex::new(gate);
        let loads = AtomicUsize::new(0);
        let calls = asr_calls.clone();
        let loader: Loader = Box::new(move || {
            if load_fails && loads.fetch_add(1, Ordering::SeqCst) == 0 {
                anyhow::bail!("models missing");
            }
            Ok(LoadedEngines {
                asr: Box::new(FakeAsr(calls.clone())),
                diarizer: Box::new(FakeDiarizer { gate: gate.lock().unwrap().take().map(Mutex::new), fail }),
                vad: Box::new(FakeVad),
            })
        });
        let sink = events.clone();
        let jobs = Jobs::start(lib.clone(), loader, Arc::new(move |e| sink.lock().unwrap().push(e)));
        Setup { _dir: dir, lib, jobs, events, asr_calls }
    }

    fn meeting(lib: &Library) -> Meta {
        let m = lib.create("T", Source::Recorded, "wav", None, Status::Recording).unwrap();
        let pcm = vec![0.1f32; 16_000 * 2];
        std::fs::write(lib.audio_path(&m), annotator_core::audio::wav_bytes_16k(&pcm)).unwrap();
        m
    }

    fn wait_for(lib: &Library, id: &str, status: Status) -> Meta {
        let start = Instant::now();
        loop {
            let m = lib.load(id).unwrap();
            if m.status == status {
                return m;
            }
            assert!(start.elapsed() < Duration::from_secs(10), "stuck in {:?}", m.status);
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    #[test]
    fn runs_job_to_ready_and_saves_transcript() {
        let s = setup(None, false, false);
        let m = meeting(&s.lib);
        let queued = s.jobs.enqueue(&m.id, Some(2)).unwrap();
        assert_eq!((queued.status, queued.num_speakers), (Status::Queued, Some(2)));
        let done = wait_for(&s.lib, &m.id, Status::Ready);
        assert!((done.duration_s - 2.0).abs() < 0.01);
        let t = s.lib.load_transcript(&m.id).unwrap().unwrap();
        assert_eq!(t.segments[0].text, "rapat dimulai");
        let events = s.events.lock().unwrap();
        let statuses: Vec<Status> = events
            .iter()
            .filter_map(|e| match e {
                JobEvent::Updated { meta } => Some(meta.status),
                _ => None,
            })
            .collect();
        assert_eq!(statuses, vec![Status::Queued, Status::Transcribing, Status::Ready]);
        let clips: Vec<(usize, usize)> = events
            .iter()
            .filter_map(|e| match e {
                JobEvent::Progress { stage, done, total, .. } if stage == "transcribe" && *total > 0 => Some((*done, *total)),
                _ => None,
            })
            .collect();
        assert_eq!(clips, vec![(1, 1)]);
    }

    #[test]
    fn rejects_a_meeting_that_is_already_queued() {
        let (tx, rx) = mpsc::channel();
        let s = setup(Some(rx), false, false);
        let m = meeting(&s.lib);
        s.jobs.enqueue(&m.id, None).unwrap();
        assert!(s.jobs.enqueue(&m.id, None).is_err());
        assert!(s.jobs.is_busy(&m.id));
        tx.send(()).unwrap();
        wait_for(&s.lib, &m.id, Status::Ready);
        std::thread::sleep(Duration::from_millis(50));
        assert!(!s.jobs.is_busy(&m.id));
    }

    #[test]
    fn cancel_running_job() {
        let (tx, rx) = mpsc::channel();
        let s = setup(Some(rx), false, false);
        let m = meeting(&s.lib);
        s.jobs.enqueue(&m.id, None).unwrap();
        wait_for(&s.lib, &m.id, Status::Transcribing);
        s.jobs.cancel(&m.id).unwrap();
        tx.send(()).unwrap();
        wait_for(&s.lib, &m.id, Status::Cancelled);
        assert_eq!(s.asr_calls.load(Ordering::SeqCst), 0);
        assert!(s.lib.load_transcript(&m.id).unwrap().is_none());
    }

    #[test]
    fn cancel_queued_job_skips_it() {
        let (tx, rx) = mpsc::channel();
        let s = setup(Some(rx), false, false);
        let first = meeting(&s.lib);
        let second = meeting(&s.lib);
        s.jobs.enqueue(&first.id, None).unwrap();
        s.jobs.enqueue(&second.id, None).unwrap();
        wait_for(&s.lib, &first.id, Status::Transcribing);
        s.jobs.cancel(&second.id).unwrap();
        assert_eq!(s.lib.load(&second.id).unwrap().status, Status::Cancelled);
        tx.send(()).unwrap();
        wait_for(&s.lib, &first.id, Status::Ready);
        std::thread::sleep(Duration::from_millis(100));
        assert_eq!(s.lib.load(&second.id).unwrap().status, Status::Cancelled);
        assert_eq!(s.asr_calls.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn engine_error_fails_the_job_with_its_message() {
        let s = setup(None, true, false);
        let m = meeting(&s.lib);
        s.jobs.enqueue(&m.id, None).unwrap();
        let failed = wait_for(&s.lib, &m.id, Status::Failed);
        assert!(failed.error.unwrap().contains("boom"));
    }

    #[test]
    fn failed_engine_load_is_retried_on_the_next_job() {
        let s = setup(None, false, true);
        let m = meeting(&s.lib);
        s.jobs.enqueue(&m.id, None).unwrap();
        let failed = wait_for(&s.lib, &m.id, Status::Failed);
        assert!(failed.error.unwrap().contains("models missing"));
        s.jobs.enqueue(&m.id, None).unwrap();
        wait_for(&s.lib, &m.id, Status::Ready);
    }
}
