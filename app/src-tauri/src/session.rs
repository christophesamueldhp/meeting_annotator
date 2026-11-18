//! A recording session: the tracks being captured for one meeting, from Record to Stop.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::time::Instant;

use anyhow::Result;

use crate::library::{Library, Meta, RecordingEnd};
use crate::recorder::{self, Recorder, Track};

/// One track being captured into a file.
pub trait Capture: Send {
    fn path(&self) -> &Path;
    fn device(&self) -> &str;
    /// Stops capture and returns the duration in seconds.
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

/// Starts capturing a track of the meeting `id` into a file that begins at the given instant.
/// The flag is shared by the two tracks of an online recording: the system track sets it once
/// it carries sound.
pub type Open<'a> =
    &'a dyn Fn(&str, Track, &Path, Instant, Option<Arc<AtomicBool>>) -> Result<Box<dyn Capture>>;

pub struct Session {
    id: String,
    mic: Box<dyn Capture>,
    system: Option<Box<dyn Capture>>,
}

/// What stopping a session left behind.
pub struct Stopped {
    /// The meeting as it was left; `None` when it held nothing and was deleted.
    pub meta: Option<Meta>,
    /// Why no final pass was queued although the recording was saved.
    pub queue_error: Option<anyhow::Error>,
}

impl Session {
    /// Creates the meeting and starts the microphone and, for online meetings, the system
    /// track, both aligned to one start instant. The meeting is removed again when a track
    /// cannot start.
    pub fn start(
        lib: &Library,
        title: &str,
        online: bool,
        consent_confirmed_at: u64,
        open: Open,
    ) -> Result<(Self, Meta)> {
        let meta = lib.create_recording(title, online, consent_confirmed_at)?;
        match Self::open_tracks(lib, &meta, open) {
            Ok(session) => Ok((session, meta)),
            Err(e) => {
                let _ = lib.delete(&meta.id);
                Err(e)
            }
        }
    }

    fn open_tracks(lib: &Library, meta: &Meta, open: Open) -> Result<Self> {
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
        )?;
        let system = match system_path {
            Some(path) => match open(&meta.id, Track::System, &path, t0, system_sound) {
                Ok(capture) => Some(capture),
                Err(e) => {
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

    /// Stops both tracks. Returns the microphone duration and whether the system track, if
    /// any, was saved with sound in it.
    fn stop_tracks(self) -> (Result<f64>, bool) {
        let system = self.system.map(|c| (c.path().to_path_buf(), c.stop()));
        let mic = self.mic.stop();
        // Scanned only after both tracks stopped: a silent track is read to the end.
        let system_kept =
            system.is_none_or(|(path, d)| d.is_ok_and(|d| d > 0.0) && recorder::has_sound(&path));
        (mic, system_kept)
    }

    /// Stops the recording and saves it, then queues the final pass through `queue`. A
    /// recording that holds nothing (see `nothing_recorded`) is deleted instead.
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
                // Best-effort: don't leave the meeting stuck showing REC.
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

    /// On quit: saves the recording as `recovered` (the job queue dies with the process, so
    /// nothing is queued). If saving fails, startup crash recovery repairs the file instead.
    pub fn save_on_exit(self, lib: &Library) -> Result<()> {
        let id = self.id.clone();
        let (mic, system_kept) = self.stop_tracks();
        let duration_s = mic?;
        lib.recording_ended(&id, system_kept, RecordingEnd::Recovered { duration_s })?;
        Ok(())
    }
}

/// True when the mic caught not one non-zero sample (a blocked microphone records only zeros)
/// and no system audio was kept either.
fn nothing_recorded(mic: &Path, system_heard: bool) -> bool {
    !system_heard && !recorder::has_sound(mic)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    use crate::library::Status;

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

    /// Fake devices: what each track records, and which track fails to start or to stop.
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
            }))
        }

        fn start(&self, lib: &Library, online: bool) -> Result<(Session, Meta)> {
            Session::start(lib, "T", online, 42, &|_id, track, path, t0, sound| {
                self.open(track, path, t0, sound)
            })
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
        assert_eq!(
            (meta.status, meta.online(), meta.consent_confirmed_at),
            (Status::Recording, false, Some(42))
        );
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
        let (session, meta) = rig.start(&lib, true).unwrap();
        let stopped = session.stop(&lib, queue(&lib)).unwrap();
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
        let (session, meta) = rig.start(&lib, true).unwrap();
        session.save_on_exit(&lib).unwrap();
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
