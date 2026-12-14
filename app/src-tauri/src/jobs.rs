use std::any::Any;
use std::collections::{HashMap, HashSet};
use std::panic::{self, AssertUnwindSafe};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Sender};
use std::sync::{Arc, Mutex};
use std::thread;

use annotator_core::asr::AsrEngine;
use annotator_core::diarize::Diarizer;
use annotator_core::pipeline::{self, CancelToken, Engines, Event, Inputs, Options};
use annotator_core::vad::VoiceDetector;
use anyhow::{Result, anyhow, bail};
use serde::Serialize;

use crate::library::{Library, Meta, PLAYBACK, PassEnd, StoredNotes};
use crate::settings::Settings;

pub struct LoadedEngines {
    pub asr: Box<dyn AsrEngine>,
    pub concurrency: usize,
    pub diarizer: Box<dyn Diarizer>,
    pub vad: Box<dyn VoiceDetector>,
}

pub type Loader = Box<dyn Fn() -> Result<LoadedEngines> + Send>;
pub type Notify = Arc<dyn Fn(JobEvent) + Send + Sync>;

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum JobEvent {
    Updated {
        meta: Box<Meta>,
    },
    Progress {
        id: String,
        stage: String,
        done: usize,
        total: usize,
    },
}

#[derive(Default)]
struct Shared {
    pending: HashSet<String>,
    running: Option<(String, CancelToken)>,
    notes: HashMap<String, CancelToken>,
    transcript_edits: HashSet<String>,
}

pub struct TranscriptEditClaim {
    shared: Arc<Mutex<Shared>>,
    id: String,
}

impl Drop for TranscriptEditClaim {
    fn drop(&mut self) {
        crate::lock(&self.shared).transcript_edits.remove(&self.id);
    }
}

pub struct NotesClaim {
    shared: Arc<Mutex<Shared>>,
    id: String,
    cancel: CancelToken,
}

impl NotesClaim {
    pub fn cancel_token(&self) -> &CancelToken {
        &self.cancel
    }

    pub fn save(&self, library: &Library, notes: &StoredNotes) -> Result<()> {
        let _shared = crate::lock(&self.shared);
        if self.cancel.is_cancelled() {
            return Err(annotator_core::Error::Cancelled.into());
        }
        library.save_notes(&self.id, notes)
    }
}

impl Drop for NotesClaim {
    fn drop(&mut self) {
        crate::lock(&self.shared).notes.remove(&self.id);
    }
}

pub struct Jobs {
    tx: Sender<String>,
    shared: Arc<Mutex<Shared>>,
    library: Library,
    notify: Notify,
    reload: Arc<AtomicBool>,
}

impl Jobs {
    pub fn start(library: Library, settings_path: PathBuf, loader: Loader, notify: Notify) -> Self {
        let (tx, rx) = mpsc::channel::<String>();
        let shared = Arc::new(Mutex::new(Shared::default()));
        let reload = Arc::new(AtomicBool::new(false));
        let mut worker = Worker {
            library: library.clone(),
            settings_path,
            loader,
            engines: None,
            shared: shared.clone(),
            notify: notify.clone(),
            reload: reload.clone(),
        };
        thread::spawn(move || {
            for id in rx {
                worker.run(&id);
            }
        });
        Self {
            tx,
            shared,
            library,
            notify,
            reload,
        }
    }

    pub fn reload_engines(&self) {
        self.reload.store(true, Ordering::Release);
    }

    pub fn enqueue(&self, id: &str, num_speakers: Option<usize>) -> Result<Meta> {
        let meta = {
            let mut shared = crate::lock(&self.shared);
            if shared.pending.contains(id) || is_running(&shared, id) {
                bail!("This meeting is already being transcribed.");
            }
            if shared.transcript_edits.contains(id) {
                bail!("A transcript edit is in progress.");
            }
            if shared.notes.contains_key(id) {
                bail!("Notes for this meeting are being generated. Wait for them to finish.");
            }
            let meta = self.library.queue_final_pass(id, num_speakers)?;
            shared.pending.insert(id.to_string());
            if let Err(e) = self.tx.send(id.to_string()) {
                shared.pending.remove(id);
                return Err(e.into());
            }
            meta
        };
        (self.notify)(JobEvent::Updated {
            meta: Box::new(meta.clone()),
        });
        Ok(meta)
    }

    pub fn cancel(&self, id: &str) -> Result<()> {
        let meta = {
            let mut shared = crate::lock(&self.shared);
            if let Some((running, token)) = &shared.running
                && running == id
            {
                token.cancel();
                return Ok(());
            }
            if !shared.pending.remove(id) {
                return Ok(());
            }
            self.library.final_pass_ended(id, PassEnd::Cancelled)?
        };
        (self.notify)(JobEvent::Updated {
            meta: Box::new(meta),
        });
        Ok(())
    }

    pub fn is_busy(&self, id: &str) -> bool {
        let shared = crate::lock(&self.shared);
        shared.pending.contains(id)
            || is_running(&shared, id)
            || shared.transcript_edits.contains(id)
    }

    pub fn begin_transcript_edit(&self, id: &str) -> Result<TranscriptEditClaim> {
        let mut shared = crate::lock(&self.shared);
        if shared.pending.contains(id) || is_running(&shared, id) {
            bail!("This meeting is being transcribed. Wait for it to finish.");
        }
        if shared.notes.contains_key(id) {
            bail!("Notes for this meeting are being generated. Wait for them to finish.");
        }
        if !shared.transcript_edits.insert(id.to_owned()) {
            bail!("A transcript edit is in progress.");
        }
        Ok(TranscriptEditClaim {
            shared: self.shared.clone(),
            id: id.to_owned(),
        })
    }

    pub fn begin_notes(&self, id: &str) -> Result<NotesClaim> {
        let mut shared = crate::lock(&self.shared);
        if shared.pending.contains(id) || is_running(&shared, id) {
            bail!("This meeting is being transcribed. Wait for it to finish.");
        }
        if shared.transcript_edits.contains(id) {
            bail!("A transcript edit is in progress.");
        }
        if shared.notes.contains_key(id) {
            bail!("Notes for this meeting are already being generated.");
        }
        let cancel = CancelToken::default();
        shared.notes.insert(id.to_string(), cancel.clone());
        Ok(NotesClaim {
            shared: self.shared.clone(),
            id: id.to_string(),
            cancel,
        })
    }

    pub fn cancel_notes(&self, id: &str) {
        if let Some(cancel) = crate::lock(&self.shared).notes.get(id) {
            cancel.cancel();
        }
    }

    pub fn notes_busy(&self, id: &str) -> bool {
        crate::lock(&self.shared).notes.contains_key(id)
    }
}

fn is_running(shared: &Shared, id: &str) -> bool {
    shared
        .running
        .as_ref()
        .is_some_and(|(running, _)| running == id)
}

fn panic_message(payload: &(dyn Any + Send)) -> &str {
    payload
        .downcast_ref::<&str>()
        .copied()
        .or_else(|| payload.downcast_ref::<String>().map(String::as_str))
        .unwrap_or("unknown panic")
}

struct Worker {
    library: Library,
    settings_path: PathBuf,
    loader: Loader,
    engines: Option<LoadedEngines>,
    shared: Arc<Mutex<Shared>>,
    notify: Notify,
    reload: Arc<AtomicBool>,
}

impl Worker {
    fn run(&mut self, id: &str) {
        let token = CancelToken::default();
        {
            let mut shared = crate::lock(&self.shared);
            if !shared.pending.remove(id) {
                return;
            }
            shared.running = Some((id.to_string(), token.clone()));
        }
        let result = match panic::catch_unwind(AssertUnwindSafe(|| self.transcribe(id, &token))) {
            Ok(result) => result,
            Err(payload) => {
                self.engines = None;
                Err(anyhow!(
                    "internal error: {}",
                    panic_message(payload.as_ref())
                ))
            }
        };
        let updated = {
            let mut shared = crate::lock(&self.shared);
            let end = match &result {
                Ok(duration_s) => PassEnd::Done {
                    duration_s: *duration_s,
                },
                Err(_) if token.is_cancelled() => PassEnd::Cancelled,
                Err(e) => PassEnd::Failed(format!("{e:#}")),
            };
            let updated = self.library.final_pass_ended(id, end);
            shared.running = None;
            updated
        };
        match updated {
            Ok(meta) => (self.notify)(JobEvent::Updated {
                meta: Box::new(meta),
            }),
            Err(_) => crate::log::warn(&format!("meeting {id}: failed to save the final status")),
        }
    }

    fn transcribe(&mut self, id: &str, token: &CancelToken) -> Result<f64> {
        let meta = self.library.final_pass_started(id)?;
        (self.notify)(JobEvent::Updated {
            meta: Box::new(meta.clone()),
        });
        let progress = |stage: &str, done: usize, total: usize| {
            (self.notify)(JobEvent::Progress {
                id: id.to_string(),
                stage: stage.to_string(),
                done,
                total,
            })
        };
        if self.reload.swap(false, Ordering::AcqRel) {
            self.engines = None;
        }
        if self.engines.is_none() {
            progress("load", 0, 0);
            self.engines = Some((self.loader)()?);
        }
        let engines = self.engines.as_ref().expect("loaded above");
        let on_event = |event: Event| match event {
            Event::Stage(stage) => progress(stage, 0, 0),
            Event::Clips { done, total } => progress("transcribe", done, total),
            Event::Warning(w) => crate::log::warn(&format!("meeting {id}: {w}")),
        };
        let transcript = pipeline::run(
            &Inputs {
                main: self.library.audio_path(&meta),
                system: self.library.system_audio_path(&meta),
            },
            &Engines {
                asr: engines.asr.as_ref(),
                diarizer: engines.diarizer.as_ref(),
                vad: engines.vad.as_ref(),
            },
            &Options {
                num_speakers: meta.num_speakers,
                concurrency: engines.concurrency,
                asr: Settings::load(&self.settings_path).asr_options(),
                ..Options::default()
            },
            token,
            &on_event,
        )?;
        self.library.save_transcript(id, &transcript)?;
        if let Some(system) = self.library.system_audio_path(&meta) {
            let main = self.library.audio_path(&meta);
            let playback = main.with_file_name(PLAYBACK);
            if crate::recorder::mix(&main, &system, &playback).is_err() {
                crate::log::warn(&format!("meeting {id}: playback mix failed"));
            }
        }
        Ok(transcript.audio.duration_s)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::time::{Duration, Instant};

    use annotator_core::asr::AsrOptions;
    use annotator_core::diarize::Turn;
    use annotator_core::vad::Speech;

    use crate::library::{Source, Status};

    struct FakeVad;
    impl VoiceDetector for FakeVad {
        fn regions(&self, _pcm: &[f32]) -> annotator_core::Result<Vec<Speech>> {
            Ok(vec![Speech {
                start: 0.0,
                end: 2.0,
            }])
        }
    }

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
            Ok(vec![Turn {
                speaker: 0,
                start: 0.0,
                end: 2.0,
            }])
        }
        fn name(&self) -> String {
            "fake".into()
        }
    }

    struct FakeAsr(Arc<AtomicUsize>);
    impl AsrEngine for FakeAsr {
        fn transcribe(
            &self,
            _clip: &[f32],
            _o: &AsrOptions,
            _cancel: &annotator_core::pipeline::CancelToken,
        ) -> annotator_core::Result<String> {
            self.0.fetch_add(1, Ordering::SeqCst);
            Ok("rapat dimulai".into())
        }
        fn name(&self) -> String {
            "fake".into()
        }
    }

    struct PanicAsr;
    impl AsrEngine for PanicAsr {
        fn transcribe(
            &self,
            _clip: &[f32],
            _o: &AsrOptions,
            _cancel: &annotator_core::pipeline::CancelToken,
        ) -> annotator_core::Result<String> {
            panic!("asr exploded");
        }
        fn name(&self) -> String {
            "panic".into()
        }
    }

    struct Setup {
        _dir: tempfile::TempDir,
        lib: Library,
        jobs: Jobs,
        events: Arc<Mutex<Vec<JobEvent>>>,
        asr_calls: Arc<AtomicUsize>,
    }

    fn start(loader: Loader, asr_calls: Arc<AtomicUsize>) -> Setup {
        let dir = tempfile::tempdir().unwrap();
        let lib = Library::new(dir.path().join("meetings"));
        let events = Arc::new(Mutex::new(Vec::new()));
        let sink = events.clone();
        let jobs = Jobs::start(
            lib.clone(),
            dir.path().join("settings.json"),
            loader,
            Arc::new(move |e| sink.lock().unwrap().push(e)),
        );
        Setup {
            _dir: dir,
            lib,
            jobs,
            events,
            asr_calls,
        }
    }

    fn setup(gate: Option<mpsc::Receiver<()>>, fail: bool, load_fails: bool) -> Setup {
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
                concurrency: 1,
                diarizer: Box::new(FakeDiarizer {
                    gate: gate.lock().unwrap().take().map(Mutex::new),
                    fail,
                }),
                vad: Box::new(FakeVad),
            })
        });
        start(loader, asr_calls)
    }

    fn meeting(lib: &Library) -> Meta {
        let m = lib
            .create("T", Source::Recorded, "wav", None, Status::Recording)
            .unwrap();
        let pcm = vec![0.1f32; 16_000 * 2];
        std::fs::write(
            lib.audio_path(&m),
            annotator_core::audio::wav_bytes_16k(&pcm),
        )
        .unwrap();
        m
    }

    fn wait_for(lib: &Library, id: &str, status: Status) -> Meta {
        let start = Instant::now();
        loop {
            let m = lib.load(id).unwrap();
            if m.status == status {
                return m;
            }
            assert!(
                start.elapsed() < Duration::from_secs(10),
                "stuck in {:?}",
                m.status
            );
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    #[test]
    fn final_pass_uses_the_saved_transcription_language_and_glossary() {
        struct ReadOptions(mpsc::Sender<AsrOptions>);

        impl AsrEngine for ReadOptions {
            fn transcribe(
                &self,
                _: &[f32],
                options: &AsrOptions,
                _: &CancelToken,
            ) -> annotator_core::Result<String> {
                self.0.send(options.clone()).unwrap();
                Ok("test".into())
            }

            fn name(&self) -> String {
                "read-options".into()
            }
        }

        let (tx, rx) = mpsc::channel();
        let s = start(
            Box::new(move || {
                Ok(LoadedEngines {
                    asr: Box::new(ReadOptions(tx.clone())),
                    concurrency: 1,
                    diarizer: Box::new(FakeDiarizer {
                        gate: None,
                        fail: false,
                    }),
                    vad: Box::new(FakeVad),
                })
            }),
            Arc::new(AtomicUsize::new(0)),
        );
        Settings {
            asr_lang: "auto".into(),
            glossary: vec!["Budi".into(), "Ceiba".into()],
            ..Settings::default()
        }
        .save_preferences(&s.lib.root().with_file_name("settings.json"))
        .unwrap();
        let m = meeting(&s.lib);
        s.jobs.enqueue(&m.id, None).unwrap();
        let ready = wait_for(&s.lib, &m.id, Status::Ready);
        let options = rx.try_recv().unwrap();
        assert_eq!(options.lang, annotator_core::asr::Lang::Auto);
        assert_eq!(options.glossary, ["Budi", "Ceiba"]);
        assert_eq!(
            ready.speaker_strip.unwrap().len(),
            crate::library::STRIP_BUCKETS
        );
    }

    #[test]
    fn runs_job_to_ready_and_saves_transcript() {
        let s = setup(None, false, false);
        let m = meeting(&s.lib);
        let queued = s.jobs.enqueue(&m.id, Some(2)).unwrap();
        assert_eq!(
            (queued.status, queued.num_speakers),
            (Status::Queued, Some(2))
        );
        let done = wait_for(&s.lib, &m.id, Status::Ready);
        assert!((done.duration_s - 2.0).abs() < 0.01);
        let t = s.lib.load_transcript(&m.id).unwrap().unwrap();
        assert_eq!(t.segments[0].text, "rapat dimulai");
        let start = Instant::now();
        let events = loop {
            let events = s.events.lock().unwrap();
            if events
                .iter()
                .any(|e| matches!(e, JobEvent::Updated { meta } if meta.status == Status::Ready))
            {
                break events;
            }
            drop(events);
            assert!(start.elapsed() < Duration::from_secs(10), "no ready event");
            std::thread::sleep(Duration::from_millis(10));
        };
        let statuses: Vec<Status> = events
            .iter()
            .filter_map(|e| match e {
                JobEvent::Updated { meta } => Some(meta.status),
                _ => None,
            })
            .collect();
        assert_eq!(
            statuses,
            vec![Status::Queued, Status::Transcribing, Status::Ready]
        );
        let clips: Vec<(usize, usize)> = events
            .iter()
            .filter_map(|e| match e {
                JobEvent::Progress {
                    stage, done, total, ..
                } if stage == "transcribe" && *total > 0 => Some((*done, *total)),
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
        let start = Instant::now();
        while s.jobs.is_busy(&m.id) {
            assert!(start.elapsed() < Duration::from_secs(10), "still busy");
            std::thread::yield_now();
        }
        assert_eq!(s.lib.load(&m.id).unwrap().status, Status::Ready);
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
        let third = meeting(&s.lib);
        s.jobs.enqueue(&first.id, None).unwrap();
        s.jobs.enqueue(&second.id, None).unwrap();
        s.jobs.enqueue(&third.id, None).unwrap();
        wait_for(&s.lib, &first.id, Status::Transcribing);
        s.jobs.cancel(&second.id).unwrap();
        assert_eq!(s.lib.load(&second.id).unwrap().status, Status::Cancelled);
        tx.send(()).unwrap();
        tx.send(()).unwrap();
        wait_for(&s.lib, &third.id, Status::Ready);
        assert_eq!(s.lib.load(&first.id).unwrap().status, Status::Ready);
        assert_eq!(s.lib.load(&second.id).unwrap().status, Status::Cancelled);
        assert_eq!(s.asr_calls.load(Ordering::SeqCst), 2);
    }

    #[test]
    fn requeue_after_cancel_runs_once() {
        let (tx, rx) = mpsc::channel();
        let s = setup(Some(rx), false, false);
        let first = meeting(&s.lib);
        let second = meeting(&s.lib);
        let third = meeting(&s.lib);
        s.jobs.enqueue(&first.id, None).unwrap();
        wait_for(&s.lib, &first.id, Status::Transcribing);
        s.jobs.enqueue(&second.id, None).unwrap();
        s.jobs.cancel(&second.id).unwrap();
        s.jobs.enqueue(&second.id, None).unwrap();
        s.jobs.enqueue(&third.id, None).unwrap();
        for _ in 0..3 {
            tx.send(()).unwrap();
        }
        wait_for(&s.lib, &third.id, Status::Ready);
        assert_eq!(s.lib.load(&second.id).unwrap().status, Status::Ready);
        assert_eq!(s.asr_calls.load(Ordering::SeqCst), 3);
        let second_ready = s
            .events
            .lock()
            .unwrap()
            .iter()
            .filter(|e| matches!(e, JobEvent::Updated { meta } if meta.id == second.id && meta.status == Status::Ready))
            .count();
        assert_eq!(second_ready, 1);
    }

    #[test]
    fn panic_fails_the_job_and_the_next_job_reloads_engines() {
        let asr_calls = Arc::new(AtomicUsize::new(0));
        let calls = asr_calls.clone();
        let loads = AtomicUsize::new(0);
        let loader: Loader = Box::new(move || {
            let asr: Box<dyn AsrEngine> = if loads.fetch_add(1, Ordering::SeqCst) == 0 {
                Box::new(PanicAsr)
            } else {
                Box::new(FakeAsr(calls.clone()))
            };
            Ok(LoadedEngines {
                asr,
                concurrency: 1,
                diarizer: Box::new(FakeDiarizer {
                    gate: None,
                    fail: false,
                }),
                vad: Box::new(FakeVad),
            })
        });
        let s = start(loader, asr_calls);
        let a = meeting(&s.lib);
        let b = meeting(&s.lib);
        s.jobs.enqueue(&a.id, None).unwrap();
        let failed = wait_for(&s.lib, &a.id, Status::Failed);
        assert!(failed.error.unwrap().starts_with("internal error: "));
        s.jobs.enqueue(&b.id, None).unwrap();
        wait_for(&s.lib, &b.id, Status::Ready);
        assert_eq!(s.asr_calls.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn engine_reload_keeps_an_in_flight_job_and_updates_the_already_queued_job() {
        let old_calls = Arc::new(AtomicUsize::new(0));
        let new_calls = Arc::new(AtomicUsize::new(0));
        let current = Arc::new(Mutex::new(old_calls.clone()));
        let (entered, loading) = mpsc::channel();
        let (loaded, resume) = mpsc::channel();
        let loader: Loader = Box::new({
            let current = current.clone();
            move || {
                let calls = crate::lock(&current).clone();
                if Arc::ptr_eq(&calls, &old_calls) {
                    entered.send(()).unwrap();
                    resume.recv_timeout(Duration::from_secs(10)).unwrap();
                }
                Ok(LoadedEngines {
                    asr: Box::new(FakeAsr(calls)),
                    concurrency: 1,
                    diarizer: Box::new(FakeDiarizer {
                        gate: None,
                        fail: false,
                    }),
                    vad: Box::new(FakeVad),
                })
            }
        });
        let old_calls = crate::lock(&current).clone();
        let s = start(loader, new_calls.clone());
        let a = meeting(&s.lib);
        let b = meeting(&s.lib);
        s.jobs.enqueue(&a.id, None).unwrap();
        loading.recv_timeout(Duration::from_secs(10)).unwrap();
        s.jobs.enqueue(&b.id, None).unwrap();
        *crate::lock(&current) = new_calls.clone();
        s.jobs.reload_engines();
        loaded.send(()).unwrap();
        wait_for(&s.lib, &a.id, Status::Ready);
        wait_for(&s.lib, &b.id, Status::Ready);
        assert_eq!(old_calls.load(Ordering::SeqCst), 1);
        assert_eq!(new_calls.load(Ordering::SeqCst), 1);
    }

    struct TwoUtterances;
    impl VoiceDetector for TwoUtterances {
        fn regions(&self, _pcm: &[f32]) -> annotator_core::Result<Vec<Speech>> {
            Ok(vec![
                Speech {
                    start: 0.0,
                    end: 0.6,
                },
                Speech {
                    start: 1.0,
                    end: 2.0,
                },
            ])
        }
    }
    impl Diarizer for TwoUtterances {
        fn diarize(&self, pcm: &[f32], _n: Option<usize>) -> annotator_core::Result<Vec<Turn>> {
            Ok(self
                .regions(pcm)?
                .iter()
                .enumerate()
                .map(|(i, s)| Turn {
                    speaker: i,
                    start: s.start,
                    end: s.end,
                })
                .collect())
        }
        fn name(&self) -> String {
            "two".into()
        }
    }

    struct FailsShortClips;
    impl AsrEngine for FailsShortClips {
        fn transcribe(
            &self,
            clip: &[f32],
            _o: &AsrOptions,
            _cancel: &CancelToken,
        ) -> annotator_core::Result<String> {
            if clip.len() < 16_000 {
                return Err(annotator_core::Error::Asr("boom".into()));
            }
            Ok("rapat dimulai".into())
        }
        fn name(&self) -> String {
            "short-fails".into()
        }
    }

    #[test]
    fn a_clip_that_fails_is_marked_on_a_ready_meeting() {
        let loader: Loader = Box::new(|| {
            Ok(LoadedEngines {
                asr: Box::new(FailsShortClips),
                concurrency: 1,
                diarizer: Box::new(TwoUtterances),
                vad: Box::new(TwoUtterances),
            })
        });
        let s = start(loader, Arc::new(AtomicUsize::new(0)));
        let m = meeting(&s.lib);
        s.jobs.enqueue(&m.id, None).unwrap();
        let done = wait_for(&s.lib, &m.id, Status::Ready);
        assert_eq!(done.error, None);
        let t = s.lib.load_transcript(&m.id).unwrap().unwrap();
        let texts: Vec<(&str, bool)> = t
            .segments
            .iter()
            .map(|s| (s.text.as_str(), s.failed))
            .collect();
        assert_eq!(
            texts,
            vec![("[not transcribed]", true), ("rapat dimulai", false)]
        );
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
    fn failed_rerun_keeps_the_existing_transcript() {
        let s = setup(None, true, false);
        let m = meeting(&s.lib);
        s.lib
            .save_transcript(&m.id, &crate::library::tests::transcript(&["spk0"]))
            .unwrap();
        s.jobs.enqueue(&m.id, None).unwrap();
        let done = wait_for(&s.lib, &m.id, Status::Ready);
        assert!(
            done.error.as_deref().is_some_and(|e| e.contains("boom")),
            "{:?}",
            done.error
        );
    }

    #[test]
    fn cancelled_rerun_keeps_the_existing_transcript() {
        let (tx, rx) = mpsc::channel();
        let s = setup(Some(rx), false, false);
        let m = meeting(&s.lib);
        s.jobs.enqueue(&m.id, None).unwrap();
        wait_for(&s.lib, &m.id, Status::Transcribing);
        tx.send(()).unwrap();
        wait_for(&s.lib, &m.id, Status::Ready);
        s.lib.rename_speaker(&m.id, "spk0", "Budi").unwrap();
        let original = s.lib.load_transcript(&m.id).unwrap().unwrap();

        s.jobs.enqueue(&m.id, None).unwrap();
        wait_for(&s.lib, &m.id, Status::Transcribing);
        s.jobs.cancel(&m.id).unwrap();
        tx.send(()).unwrap();
        let done = wait_for(&s.lib, &m.id, Status::Ready);
        assert_eq!(
            done.error.as_deref(),
            Some("Transcription cancelled; showing the previous transcript.")
        );
        assert_eq!(
            done.speaker_names.get("spk0").map(String::as_str),
            Some("Budi")
        );
        assert_eq!(s.lib.load_transcript(&m.id).unwrap().unwrap(), original);
    }

    struct HangsAfterFirst(Arc<AtomicUsize>);
    impl AsrEngine for HangsAfterFirst {
        fn transcribe(
            &self,
            _clip: &[f32],
            _o: &AsrOptions,
            cancel: &CancelToken,
        ) -> annotator_core::Result<String> {
            if self.0.fetch_add(1, Ordering::SeqCst) == 0 {
                return Ok("rapat dimulai".into());
            }
            while !cancel.is_cancelled() {
                std::thread::sleep(Duration::from_millis(10));
            }
            Err(annotator_core::Error::Cancelled)
        }
        fn name(&self) -> String {
            "hangs".into()
        }
    }

    #[test]
    fn cancel_during_a_hanging_request_promptly_restores_the_previous_transcript() {
        let asr_calls = Arc::new(AtomicUsize::new(0));
        let calls = asr_calls.clone();
        let loader: Loader = Box::new(move || {
            Ok(LoadedEngines {
                asr: Box::new(HangsAfterFirst(calls.clone())),
                concurrency: 1,
                diarizer: Box::new(FakeDiarizer {
                    gate: None,
                    fail: false,
                }),
                vad: Box::new(FakeVad),
            })
        });
        let s = start(loader, asr_calls);
        let m = meeting(&s.lib);
        s.jobs.enqueue(&m.id, None).unwrap();
        wait_for(&s.lib, &m.id, Status::Ready);
        let original = s.lib.load_transcript(&m.id).unwrap().unwrap();

        s.jobs.enqueue(&m.id, None).unwrap();
        let start = Instant::now();
        while s.asr_calls.load(Ordering::SeqCst) < 2 {
            assert!(
                start.elapsed() < Duration::from_secs(10),
                "no second request"
            );
            std::thread::sleep(Duration::from_millis(10));
        }
        let cancelled_at = Instant::now();
        s.jobs.cancel(&m.id).unwrap();
        let done = wait_for(&s.lib, &m.id, Status::Ready);
        assert!(cancelled_at.elapsed() < Duration::from_secs(2));
        assert_eq!(
            done.error.as_deref(),
            Some("Transcription cancelled; showing the previous transcript.")
        );
        assert_eq!(s.lib.load_transcript(&m.id).unwrap().unwrap(), original);
    }

    #[test]
    fn cancel_queued_rerun_keeps_the_existing_transcript() {
        let (tx, rx) = mpsc::channel();
        let s = setup(Some(rx), false, false);
        let busy = meeting(&s.lib);
        let m = meeting(&s.lib);
        s.jobs.enqueue(&m.id, None).unwrap();
        wait_for(&s.lib, &m.id, Status::Transcribing);
        tx.send(()).unwrap();
        wait_for(&s.lib, &m.id, Status::Ready);

        s.jobs.enqueue(&busy.id, None).unwrap();
        wait_for(&s.lib, &busy.id, Status::Transcribing);
        s.jobs.enqueue(&m.id, None).unwrap();
        s.jobs.cancel(&m.id).unwrap();
        let done = s.lib.load(&m.id).unwrap();
        assert_eq!(done.status, Status::Ready);
        assert_eq!(
            done.error.as_deref(),
            Some("Transcription cancelled; showing the previous transcript.")
        );
        tx.send(()).unwrap();
        wait_for(&s.lib, &busy.id, Status::Ready);
    }

    #[test]
    fn a_successful_rerun_clears_custom_speaker_names() {
        let s = setup(None, false, false);
        let m = meeting(&s.lib);
        s.jobs.enqueue(&m.id, None).unwrap();
        wait_for(&s.lib, &m.id, Status::Ready);
        s.lib.rename_speaker(&m.id, "spk0", "Budi").unwrap();
        assert!(!s.lib.load(&m.id).unwrap().speaker_names.is_empty());

        s.jobs.enqueue(&m.id, None).unwrap();
        let done = wait_for(&s.lib, &m.id, Status::Ready);
        assert!(done.speaker_names.is_empty());
        assert!(done.error.is_none());
    }

    fn save_current_notes(lib: &Library, id: &str) {
        lib.save_notes(
            id,
            &crate::library::StoredNotes {
                notes: crate::library::tests::sample_notes(),
                model: "m".into(),
                created_at: 7,
                edited: false,
                outdated: false,
                redacted_items: 0,
                focus: None,
            },
        )
        .unwrap();
    }

    #[test]
    fn a_successful_rerun_marks_existing_notes_outdated() {
        let s = setup(None, false, false);
        let m = meeting(&s.lib);
        s.jobs.enqueue(&m.id, None).unwrap();
        wait_for(&s.lib, &m.id, Status::Ready);
        save_current_notes(&s.lib, &m.id);

        s.jobs.enqueue(&m.id, None).unwrap();
        wait_for(&s.lib, &m.id, Status::Ready);
        assert!(s.lib.load_notes(&m.id).unwrap().unwrap().outdated);
    }

    #[test]
    fn a_rerun_replaces_an_unreadable_transcript() {
        let s = setup(None, false, false);
        let m = meeting(&s.lib);
        std::fs::write(s.lib.audio_path(&m).with_file_name("transcript.json"), "{").unwrap();
        assert!(s.lib.load_transcript(&m.id).is_err());

        s.jobs.enqueue(&m.id, None).unwrap();
        let done = wait_for(&s.lib, &m.id, Status::Ready);
        assert!(done.error.is_none());
        assert!(s.lib.load_transcript(&m.id).unwrap().is_some());
    }

    #[test]
    fn a_failed_rerun_keeps_notes_current() {
        let s = setup(None, true, false);
        let m = meeting(&s.lib);
        s.lib
            .save_transcript(&m.id, &crate::library::tests::transcript(&["spk0"]))
            .unwrap();
        save_current_notes(&s.lib, &m.id);

        s.jobs.enqueue(&m.id, None).unwrap();
        wait_for(&s.lib, &m.id, Status::Ready);
        assert!(!s.lib.load_notes(&m.id).unwrap().unwrap().outdated);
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

    #[test]
    fn online_meeting_labels_the_owner_track() {
        let s = setup(None, false, false);
        let m = s.lib.create_recording("T", true, false).unwrap();
        for path in [s.lib.audio_path(&m), s.lib.system_audio_path(&m).unwrap()] {
            std::fs::write(
                path,
                annotator_core::audio::wav_bytes_16k(&vec![0.1f32; 16_000 * 2]),
            )
            .unwrap();
        }
        s.jobs.enqueue(&m.id, None).unwrap();
        wait_for(&s.lib, &m.id, Status::Ready);
        let t = s.lib.load_transcript(&m.id).unwrap().unwrap();
        let mut labels: Vec<&str> = t.segments.iter().map(|s| s.speaker.as_str()).collect();
        labels.sort();
        assert_eq!(labels, vec!["Saya", "spk0"]);
        assert_eq!(t.audio.inputs.len(), 2);
        let m = s.lib.load(&m.id).unwrap();
        let playback = s.lib.playback_path(&m);
        assert!(playback.ends_with("playback.wav"));
        assert!(playback.exists());
    }

    #[test]
    fn a_meeting_without_audio_is_not_transcribed_again() {
        let s = setup(None, false, false);
        let m = meeting(&s.lib);
        s.jobs.enqueue(&m.id, None).unwrap();
        wait_for(&s.lib, &m.id, Status::Ready);
        let deleted = s.lib.delete_audio(&m.id).unwrap();

        assert!(s.jobs.enqueue(&m.id, Some(3)).is_err());
        assert!(!s.jobs.is_busy(&m.id));
        assert_eq!(s.lib.load(&m.id).unwrap(), deleted);
    }

    #[test]
    fn clip_edit_claim_excludes_final_passes_and_notes_until_released() {
        let (release, gate) = mpsc::channel();
        let s = setup(Some(gate), false, false);
        let m = meeting(&s.lib);
        let claim = s.jobs.begin_transcript_edit(&m.id).unwrap();
        assert!(s.jobs.is_busy(&m.id));
        assert!(s.jobs.enqueue(&m.id, None).is_err());
        assert!(s.jobs.begin_notes(&m.id).is_err());
        assert!(s.jobs.begin_transcript_edit(&m.id).is_err());

        drop(claim);
        assert!(!s.jobs.is_busy(&m.id));
        let notes = s.jobs.begin_notes(&m.id).unwrap();
        assert!(s.jobs.begin_transcript_edit(&m.id).is_err());
        drop(notes);
        assert!(s.jobs.enqueue(&m.id, None).is_ok());
        assert!(s.jobs.begin_transcript_edit(&m.id).is_err());
        release.send(()).unwrap();
        wait_for(&s.lib, &m.id, Status::Ready);
    }

    #[test]
    fn a_final_pass_is_refused_while_notes_are_being_generated() {
        let s = setup(None, false, false);
        let m = meeting(&s.lib);
        s.jobs.enqueue(&m.id, None).unwrap();
        let ready = wait_for(&s.lib, &m.id, Status::Ready);

        let claim = s.jobs.begin_notes(&m.id).unwrap();
        assert!(s.jobs.notes_busy(&m.id));
        let e = s.jobs.enqueue(&m.id, None).unwrap_err();
        assert!(e.to_string().contains("Notes"), "{e}");
        assert_eq!(s.lib.load(&m.id).unwrap(), ready);
        assert!(!s.jobs.is_busy(&m.id));

        drop(claim);
        assert!(!s.jobs.notes_busy(&m.id));
        s.jobs.enqueue(&m.id, None).unwrap();
        wait_for(&s.lib, &m.id, Status::Ready);
    }

    #[test]
    fn cancelling_notes_blocks_the_commit_and_releases_when_the_worker_ends() {
        let s = setup(None, false, false);
        let m = meeting(&s.lib);
        let claim = s.jobs.begin_notes(&m.id).unwrap();
        s.jobs.cancel_notes(&m.id);
        assert!(claim.cancel_token().is_cancelled());
        assert!(s.jobs.begin_notes(&m.id).is_err());
        let notes = StoredNotes {
            notes: crate::library::tests::sample_notes(),
            model: "test".into(),
            created_at: 1,
            edited: false,
            outdated: false,
            redacted_items: 0,
            focus: None,
        };
        assert!(claim.save(&s.lib, &notes).is_err());
        assert!(s.lib.load_notes(&m.id).unwrap().is_none());
        drop(claim);
        assert!(
            !s.jobs
                .begin_notes(&m.id)
                .unwrap()
                .cancel_token()
                .is_cancelled()
        );
    }

    #[test]
    fn notes_are_refused_while_a_final_pass_is_queued_or_running() {
        let (tx, rx) = mpsc::channel();
        let s = setup(Some(rx), false, false);
        let running = meeting(&s.lib);
        let queued = meeting(&s.lib);
        s.jobs.enqueue(&running.id, None).unwrap();
        s.jobs.enqueue(&queued.id, None).unwrap();
        wait_for(&s.lib, &running.id, Status::Transcribing);

        for m in [&running, &queued] {
            let e = s.jobs.begin_notes(&m.id).err().expect("refused");
            assert!(e.to_string().contains("transcribed"), "{e}");
            assert!(!s.jobs.notes_busy(&m.id));
        }

        tx.send(()).unwrap();
        tx.send(()).unwrap();
        wait_for(&s.lib, &queued.id, Status::Ready);
        s.jobs.begin_notes(&running.id).unwrap();
    }

    #[test]
    fn a_second_notes_request_is_refused_until_the_first_ends() {
        let s = setup(None, false, false);
        let m = meeting(&s.lib);
        let other = meeting(&s.lib);
        let first = s.jobs.begin_notes(&m.id).unwrap();
        assert!(s.jobs.begin_notes(&m.id).is_err());
        s.jobs.begin_notes(&other.id).unwrap();
        drop(first);
        s.jobs.begin_notes(&m.id).unwrap();
    }
}
