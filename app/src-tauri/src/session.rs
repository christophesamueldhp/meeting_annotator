use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::thread::JoinHandle;
use std::time::Instant;

use annotator_core::pipeline::CancelToken;
use anyhow::Result;

use crate::library::{Library, Meta, RecordingEnd};
use crate::recorder::{self, Recorder, Track};

pub trait Capture: Send {
    fn path(&self) -> &Path;
    fn device(&self) -> &str;
    fn stop(self: Box<Self>) -> Result<f64>;
}

impl Capture for Recorder {
    fn path(&self) -> &Path {
        Recorder::path(self)
    }

    fn device(&self) -> &str {
        &self.device
    }

    fn stop(self: Box<Self>) -> Result<f64> {
        Recorder::stop(*self)
    }
}

pub type Open<'a> = &'a dyn Fn(
    &str,
    Track,
    &Path,
    Instant,
    Option<Arc<AtomicBool>>,
    &CancelToken,
) -> Result<Box<dyn Capture>>;

pub struct Session {
    id: String,
    mic: Box<dyn Capture>,
    system: Option<Box<dyn Capture>>,
    live_cancel: CancelToken,
    live_workers: Vec<JoinHandle<()>>,
}

pub struct Stopped {
    pub meta: Option<Meta>,
    pub queue_error: Option<anyhow::Error>,
}

impl Session {
    pub fn start(
        lib: &Library,
        title: &str,
        online: bool,
        consent_confirmed: bool,
        open: Open,
    ) -> Result<(Self, Meta)> {
        let meta = lib.create_recording(title, online, consent_confirmed)?;
        let live_cancel = CancelToken::default();
        match Self::open_tracks(lib, &meta, open, &live_cancel) {
            Ok(session) => Ok((session, meta)),
            Err(e) => {
                live_cancel.cancel();
                let _ = lib.delete(&meta.id);
                Err(e)
            }
        }
    }

    fn open_tracks(
        lib: &Library,
        meta: &Meta,
        open: Open,
        live_cancel: &CancelToken,
    ) -> Result<Self> {
        let t0 = Instant::now();
        let system_path = lib.system_audio_path(meta);
        let system_sound = system_path
            .as_ref()
            .map(|_| Arc::new(AtomicBool::new(false)));
        let mic = open(
            &meta.id,
            Track::Mic,
            &lib.audio_path(meta),
            t0,
            system_sound.clone(),
            live_cancel,
        )?;
        let system = match system_path {
            Some(path) => match open(
                &meta.id,
                Track::System,
                &path,
                t0,
                system_sound,
                live_cancel,
            ) {
                Ok(capture) => Some(capture),
                Err(e) => {
                    live_cancel.cancel();
                    let _ = mic.stop();
                    return Err(e);
                }
            },
            None => None,
        };
        Ok(Self {
            id: meta.id.clone(),
            mic,
            system,
            live_cancel: live_cancel.clone(),
            live_workers: Vec::new(),
        })
    }

    pub fn id(&self) -> &str {
        &self.id
    }

    pub fn device(&self) -> &str {
        self.mic.device()
    }

    pub fn system_device(&self) -> Option<&str> {
        self.system.as_deref().map(Capture::device)
    }

    pub fn cancel_live(&self) {
        self.live_cancel.cancel();
    }

    pub fn start_live(&mut self, start: impl FnOnce(CancelToken) -> Vec<JoinHandle<()>>) {
        self.live_workers.extend(start(self.live_cancel.clone()));
    }

    fn stop_tracks(self) -> (Result<f64>, bool) {
        self.cancel_live();
        let system = self.system.map(|c| (c.path().to_path_buf(), c.stop()));
        let mic = self.mic.stop();
        for worker in self.live_workers {
            if worker.join().is_err() {
                crate::log::warn("live draft worker panicked");
            }
        }
        let system_kept =
            system.is_none_or(|(path, d)| d.is_ok_and(|d| d > 0.0) && recorder::has_sound(&path));
        (mic, system_kept)
    }

    pub fn stop(self, lib: &Library, queue: impl FnOnce(&str) -> Result<Meta>) -> Result<Stopped> {
        let id = self.id.clone();
        let mic_path: PathBuf = self.mic.path().to_path_buf();
        let had_system = self.system.is_some();
        let (mic, system_kept) = self.stop_tracks();
        if mic.is_ok() && nothing_recorded(&mic_path, had_system && system_kept) {
            lib.delete(&id)?;
            return Ok(Stopped {
                meta: None,
                queue_error: None,
            });
        }
        let duration_s = match mic {
            Ok(duration_s) => duration_s,
            Err(e) => {
                let failed =
                    RecordingEnd::Failed(format!("The recording could not be saved: {e:#}"));
                return Ok(Stopped {
                    meta: Some(lib.recording_ended(&id, system_kept, failed)?),
                    queue_error: None,
                });
            }
        };
        let queued = lib
            .recording_ended(&id, system_kept, RecordingEnd::Saved { duration_s })
            .and_then(|_| queue(&id));
        match queued {
            Ok(meta) => Ok(Stopped {
                meta: Some(meta),
                queue_error: None,
            }),
            Err(e) => {
                let recovered = RecordingEnd::Recovered { duration_s };
                match lib.recording_ended(&id, system_kept, recovered) {
                    Ok(meta) => Ok(Stopped {
                        meta: Some(meta),
                        queue_error: Some(e),
                    }),
                    Err(_) => Err(e),
                }
            }
        }
    }

    pub fn save_on_exit(self, lib: &Library) -> Result<()> {
        let id = self.id.clone();
        let (mic, system_kept) = self.stop_tracks();
        let duration_s = mic?;
        lib.recording_ended(&id, system_kept, RecordingEnd::Recovered { duration_s })?;
        Ok(())
    }
}

fn nothing_recorded(mic: &Path, system_heard: bool) -> bool {
    !system_heard && !recorder::has_sound(mic)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    use crate::library::Status;

    fn add_live_worker(session: &mut Session) -> Arc<AtomicBool> {
        let finished = Arc::new(AtomicBool::new(false));
        let worker_finished = finished.clone();
        session.start_live(|cancel| {
            vec![std::thread::spawn(move || {
                while !cancel.is_cancelled() {
                    std::thread::park_timeout(std::time::Duration::from_millis(10));
                }
                worker_finished.store(true, std::sync::atomic::Ordering::SeqCst);
            })]
        });
        finished
    }

    const SPEECH: &[i16] = &[0, 120, -80, 0];
    const ZEROS: &[i16] = &[0; 3_200];

    fn write_wav(path: &Path, samples: &[i16]) {
        let spec = hound::WavSpec {
            channels: 1,
            sample_rate: 16_000,
            bits_per_sample: 16,
            sample_format: hound::SampleFormat::Int,
        };
        let mut w = hound::WavWriter::create(path, spec).unwrap();
        for &s in samples {
            w.write_sample(s).unwrap();
        }
        w.finalize().unwrap();
    }

    struct FakeCapture {
        track: Track,
        path: PathBuf,
        fails: bool,
        log: Arc<Mutex<Vec<String>>>,
        live_cancel: CancelToken,
    }

    impl Capture for FakeCapture {
        fn path(&self) -> &Path {
            &self.path
        }
        fn device(&self) -> &str {
            match self.track {
                Track::Mic => "Fake mic",
                Track::System => "Fake speakers",
            }
        }
        fn stop(self: Box<Self>) -> Result<f64> {
            assert!(self.live_cancel.is_cancelled());
            self.log
                .lock()
                .unwrap()
                .push(format!("stop {:?}", self.track));
            if self.fails {
                anyhow::bail!("disk full");
            }
            Ok(2.0)
        }
    }

    struct Rig {
        mic: &'static [i16],
        system: &'static [i16],
        fail_start: Option<Track>,
        fail_stop: Option<Track>,
        log: Arc<Mutex<Vec<String>>>,
        opened: Mutex<Vec<(Instant, Option<Arc<AtomicBool>>)>>,
    }

    impl Rig {
        fn new() -> Self {
            Self {
                mic: SPEECH,
                system: SPEECH,
                fail_start: None,
                fail_stop: None,
                log: Arc::default(),
                opened: Mutex::default(),
            }
        }

        fn open(
            &self,
            track: Track,
            path: &Path,
            t0: Instant,
            sound: Option<Arc<AtomicBool>>,
            live_cancel: &CancelToken,
        ) -> Result<Box<dyn Capture>> {
            if self.fail_start == Some(track) {
                anyhow::bail!("no device");
            }
            self.log.lock().unwrap().push(format!("start {track:?}"));
            self.opened.lock().unwrap().push((t0, sound));
            write_wav(
                path,
                match track {
                    Track::Mic => self.mic,
                    Track::System => self.system,
                },
            );
            Ok(Box::new(FakeCapture {
                track,
                path: path.to_path_buf(),
                fails: self.fail_stop == Some(track),
                log: self.log.clone(),
                live_cancel: live_cancel.clone(),
            }))
        }

        fn start(&self, lib: &Library, online: bool) -> Result<(Session, Meta)> {
            Session::start(
                lib,
                "T",
                online,
                true,
                &|_id, track, path, t0, sound, cancel| self.open(track, path, t0, sound, cancel),
            )
        }

        fn log(&self) -> Vec<String> {
            self.log.lock().unwrap().clone()
        }
    }

    fn lib() -> (tempfile::TempDir, Library) {
        let dir = tempfile::tempdir().unwrap();
        let lib = Library::new(dir.path().join("meetings"));
        (dir, lib)
    }

    fn queue(lib: &Library) -> impl FnOnce(&str) -> Result<Meta> + '_ {
        |id| lib.queue_final_pass(id, Some(2))
    }

    #[test]
    fn an_in_person_recording_starts_only_the_microphone() {
        let (_d, lib) = lib();
        let rig = Rig::new();
        let (session, meta) = rig.start(&lib, false).unwrap();
        assert_eq!(rig.log(), ["start Mic"]);
        assert_eq!((meta.status, meta.online()), (Status::Recording, false));
        assert_eq!(session.id(), meta.id);
        assert_eq!(
            (session.device(), session.system_device()),
            ("Fake mic", None)
        );
    }

    #[test]
    fn an_online_recording_starts_both_tracks_from_one_instant() {
        let (_d, lib) = lib();
        let rig = Rig::new();
        let (session, meta) = rig.start(&lib, true).unwrap();
        assert_eq!(rig.log(), ["start Mic", "start System"]);
        assert!(meta.online());
        assert_eq!(session.system_device(), Some("Fake speakers"));
        let opened = rig.opened.lock().unwrap();
        assert_eq!(opened[0].0, opened[1].0);
        let (mic_flag, system_flag) =
            (opened[0].1.as_ref().unwrap(), opened[1].1.as_ref().unwrap());
        assert!(Arc::ptr_eq(mic_flag, system_flag));
    }

    #[test]
    fn a_track_that_cannot_start_leaves_no_meeting_and_no_running_track() {
        let (_d, lib) = lib();
        let rig = Rig {
            fail_start: Some(Track::System),
            ..Rig::new()
        };
        assert!(rig.start(&lib, true).is_err());
        assert_eq!(rig.log(), ["start Mic", "stop Mic"]);
        assert!(lib.list().unwrap().is_empty());

        let rig = Rig {
            fail_start: Some(Track::Mic),
            ..Rig::new()
        };
        assert!(rig.start(&lib, true).is_err());
        assert!(rig.log().is_empty());
        assert!(lib.list().unwrap().is_empty());
    }

    #[test]
    fn stopping_saves_the_recording_and_queues_the_final_pass() {
        let (_d, lib) = lib();
        let rig = Rig::new();
        let (mut session, meta) = rig.start(&lib, true).unwrap();
        let live_finished = add_live_worker(&mut session);
        let cancel = session.live_cancel.clone();
        assert!(!cancel.is_cancelled());
        let stopped = session.stop(&lib, queue(&lib)).unwrap();
        assert!(cancel.is_cancelled());
        assert!(live_finished.load(std::sync::atomic::Ordering::SeqCst));
        assert!(stopped.queue_error.is_none());
        let saved = stopped.meta.unwrap();
        assert_eq!(
            (saved.status, saved.duration_s, saved.num_speakers),
            (Status::Queued, 2.0, Some(2))
        );
        assert!(saved.online());
        assert_eq!(lib.load(&meta.id).unwrap(), saved);
        assert_eq!(rig.log()[2..], ["stop System", "stop Mic"]);
    }

    #[test]
    fn a_recording_that_holds_nothing_is_deleted_without_a_final_pass() {
        let (_d, lib) = lib();
        for (online, system) in [(false, SPEECH), (true, ZEROS)] {
            let rig = Rig {
                mic: ZEROS,
                system,
                ..Rig::new()
            };
            let (session, _) = rig.start(&lib, online).unwrap();
            let stopped = session
                .stop(&lib, |_| panic!("nothing to transcribe"))
                .unwrap();
            assert!(stopped.meta.is_none() && stopped.queue_error.is_none());
            assert!(lib.list().unwrap().is_empty());
        }
    }

    #[test]
    fn a_silent_microphone_is_kept_when_the_system_track_has_sound() {
        let (_d, lib) = lib();
        let rig = Rig {
            mic: ZEROS,
            ..Rig::new()
        };
        let (session, _) = rig.start(&lib, true).unwrap();
        let saved = session.stop(&lib, queue(&lib)).unwrap().meta.unwrap();
        assert_eq!(saved.status, Status::Queued);
        assert!(saved.online());
    }

    #[test]
    fn a_system_track_without_sound_or_that_cannot_be_saved_is_dropped() {
        let (_d, lib) = lib();
        let silent = Rig {
            system: ZEROS,
            ..Rig::new()
        };
        let broken = Rig {
            fail_stop: Some(Track::System),
            ..Rig::new()
        };
        for rig in [silent, broken] {
            let (session, _) = rig.start(&lib, true).unwrap();
            let saved = session.stop(&lib, queue(&lib)).unwrap().meta.unwrap();
            assert_eq!(saved.status, Status::Queued);
            assert!(!saved.online());
        }
    }

    #[test]
    fn a_recording_whose_final_pass_cannot_be_queued_is_left_recovered() {
        let (_d, lib) = lib();
        let rig = Rig::new();
        let (session, meta) = rig.start(&lib, false).unwrap();
        let stopped = session
            .stop(&lib, |_| anyhow::bail!("queue is down"))
            .unwrap();
        assert_eq!(stopped.queue_error.unwrap().to_string(), "queue is down");
        let left = stopped.meta.unwrap();
        assert_eq!((left.status, left.duration_s), (Status::Recovered, 2.0));
        assert_eq!(lib.load(&meta.id).unwrap(), left);
    }

    #[test]
    fn a_microphone_track_that_cannot_be_saved_fails_the_meeting() {
        let (_d, lib) = lib();
        let rig = Rig {
            fail_stop: Some(Track::Mic),
            ..Rig::new()
        };
        let (session, _) = rig.start(&lib, false).unwrap();
        let stopped = session
            .stop(&lib, |_| panic!("nothing to transcribe"))
            .unwrap();
        assert!(stopped.queue_error.is_none());
        let failed = stopped.meta.unwrap();
        assert_eq!(failed.status, Status::Failed);
        assert_eq!(
            failed.error.as_deref(),
            Some("The recording could not be saved: disk full")
        );
    }

    #[test]
    fn quitting_saves_the_recording_as_recovered() {
        let (_d, lib) = lib();
        let rig = Rig {
            system: ZEROS,
            ..Rig::new()
        };
        let (mut session, meta) = rig.start(&lib, true).unwrap();
        let live_finished = add_live_worker(&mut session);
        let cancel = session.live_cancel.clone();
        assert!(!cancel.is_cancelled());
        session.save_on_exit(&lib).unwrap();
        assert!(cancel.is_cancelled());
        assert!(live_finished.load(std::sync::atomic::Ordering::SeqCst));
        let left = lib.load(&meta.id).unwrap();
        assert_eq!((left.status, left.duration_s), (Status::Recovered, 2.0));
        assert!(!left.online());
    }

    #[test]
    fn a_recording_of_only_zeros_holds_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let zeros = dir.path().join("zeros.wav");
        let speech = dir.path().join("speech.wav");
        write_wav(&zeros, ZEROS);
        write_wav(&speech, SPEECH);
        assert!(nothing_recorded(&zeros, false));
        assert!(!nothing_recorded(&zeros, true));
        assert!(!nothing_recorded(&speech, false));
    }
}
