# Online meetings and live draft (sub-project 2b) implementation plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** The 2a app records online meetings as two aligned tracks (microphone "Saya" plus system audio), shows a live draft while recording, and runs the existing dual-track final pass on Stop.

**Architecture:** `recorder.rs` gains a `Track` (Mic or System, the latter via cpal's Core Audio process tap on the default output device), start-time alignment and a channel that forwards the 16 kHz audio. A new `live.rs` runs `annotator_core::live::LiveSession` per track on its own thread and reports draft lines. `library.rs` stores the optional system file, `jobs.rs` passes it to `pipeline::Inputs.system`, and `commands.rs` ties the tracks, the live threads and the events together. The React UI adds a mode choice, two level meters, the draft list and a system-audio permission pane.

**Tech Stack:** Rust 2024, Tauri 2, cpal 0.18 (loopback), hound, annotator-core; React 19, TypeScript, Vite. No new dependencies.

**Spec:** `docs/superpowers/specs/2026-09-27-online-meetings-design.md`

---

## Conventions for every task

- Shell setup: every command needs `export PATH="/opt/homebrew/opt/rustup/bin:$PATH"`; run cargo from the repo root `/Users/christophesamueldhp/Desktop/Project/meeting_annotator`.
- Never read, print or commit `.env`. Never log the OpenRouter key.
- Branch: `feat/online-meetings`. **Implementers stage only (`git add <paths>`); the controller commits** with the message given in the task, using a pathspec, and ends it with the session's attribution lines.
- Artifacts (code, comments, commit messages) are English.
- Minimal code: nothing beyond the task. Comments only where the reason isn't obvious. Match the surrounding style.
- Tests first; run them and see them fail before implementing.
- Never start a real audio capture from tests (it triggers macOS permission prompts). Real capture is checked in the Task 7 smoke test.
- The repository is on iCloud Desktop. If `cargo test` fails on files named `* 2.rs` (iCloud duplicates), stop and report; don't delete them yourself.

## File map

| Path | Change |
|---|---|
| `app/src-tauri/src/library.rs` | `Meta.system_audio_file`, `SYSTEM_AUDIO`, `system_audio_path`, validation, two-track crash recovery |
| `app/src-tauri/src/jobs.rs` | Pass the system file to `pipeline::Inputs.system` |
| `app/src-tauri/src/recorder.rs` | `Track`, `WavSink::aligned_to` / `with_live`, `Recorder::start(track, …)`, `SYSTEM_PERMISSION_DENIED` |
| `app/src-tauri/src/live.rs` (new) | Live-draft thread per track |
| `app/src-tauri/src/commands.rs` | `Mode`, `Session`, two-track start/stop/exit, `live-draft` events, system-audio settings command |
| `app/src-tauri/src/lib.rs` | `mod live`, register the new command |
| `app/src-tauri/Info.plist` | `NSAudioCaptureUsageDescription` |
| `app/src/api.ts`, `strings.ts`, `styles.css`, `App.tsx`, `components/Sidebar.tsx`, `components/RecordingPane.tsx`, `components/SpeakersSelect.tsx`, `components/StatusPane.tsx`, `components/TranscriptPane.tsx` | UI |
| `docs/superpowers/specs/2026-09-27-online-meetings-design.md` | Status and "As built" after the smoke test |

---

### Task 1: Library stores the system-audio track

**Files:**
- Modify: `app/src-tauri/src/library.rs`

- [ ] **Step 1: Write the failing tests**

Add to the `tests` module at the bottom of `library.rs`:

```rust
    const OLD_META: &str = r#"{"version":1,"id":"1","title":"T","created_at":0,"duration_s":0.0,"source":"recorded","original_name":null,"audio_file":"audio.wav","status":"ready","error":null,"num_speakers":null,"speaker_names":{}}"#;

    #[test]
    fn meta_without_system_audio_file_loads() {
        let (_d, lib) = lib();
        std::fs::create_dir_all(lib.root().join("1")).unwrap();
        std::fs::write(lib.root().join("1").join("meta.json"), OLD_META).unwrap();
        let m = lib.load("1").unwrap();
        assert_eq!(m.system_audio_file, None);
        assert_eq!(lib.system_audio_path(&m), None);
    }

    #[test]
    fn load_rejects_system_audio_file_outside_the_meeting_folder() {
        let (_d, lib) = lib();
        std::fs::create_dir_all(lib.root().join("1")).unwrap();
        let meta = OLD_META.replace(
            r#""audio_file":"audio.wav","#,
            r#""audio_file":"audio.wav","system_audio_file":"../x.wav","#,
        );
        std::fs::write(lib.root().join("1").join("meta.json"), meta).unwrap();
        assert!(lib.load("1").is_err());
    }

    #[test]
    fn crash_recovery_repairs_both_tracks_and_drops_a_broken_system_track() {
        let (_d, lib) = lib();
        let online = |title: &str| {
            let m = lib
                .create(title, Source::Recorded, "wav", None, Status::Recording)
                .unwrap();
            lib.update(&m.id, |m| m.system_audio_file = Some(SYSTEM_AUDIO.into()))
                .unwrap()
        };
        let good = online("G");
        let broken = online("B");
        assert_eq!(
            lib.system_audio_path(&good),
            Some(lib.root().join(&good.id).join("system.wav"))
        );
        let broken_system = lib.system_audio_path(&broken).unwrap();
        let repaired = Mutex::new(Vec::new());
        lib.recover_after_crash(|p| {
            repaired.lock().unwrap().push(p.to_path_buf());
            if p == broken_system {
                anyhow::bail!("torn")
            }
            Ok(3.0)
        })
        .unwrap();
        let good = lib.load(&good.id).unwrap();
        assert_eq!((good.status, good.duration_s), (Status::Recovered, 3.0));
        assert_eq!(good.system_audio_file.as_deref(), Some(SYSTEM_AUDIO));
        // A broken system track loses only the remote side; the microphone is kept.
        let broken = lib.load(&broken.id).unwrap();
        assert_eq!(broken.status, Status::Recovered);
        assert_eq!(broken.system_audio_file, None);
        assert_eq!(repaired.into_inner().unwrap().len(), 4);
    }
```

- [ ] **Step 2: Run the tests to see them fail**

Run: `cargo test -p annotator-app library::`
Expected: compile errors (`system_audio_file`, `system_audio_path`, `SYSTEM_AUDIO` don't exist).

- [ ] **Step 3: Implement**

In `library.rs`:

1. Below `const TRANSCRIPT: &str = "transcript.json";` add:

```rust
/// File name of the system-audio track of an online meeting.
pub const SYSTEM_AUDIO: &str = "system.wav";
```

2. In `Meta`, after `pub audio_file: String,` add:

```rust
    /// System-audio track of an online meeting; absent in meetings saved before 2b.
    #[serde(default)]
    pub system_audio_file: Option<String>,
```

3. In `Library::create`, after `audio_file: format!("audio.{audio_ext}"),` add `system_audio_file: None,`.

4. After `audio_path`, add:

```rust
    pub fn system_audio_path(&self, meta: &Meta) -> Option<PathBuf> {
        meta.system_audio_file
            .as_ref()
            .map(|f| self.root.join(&meta.id).join(f))
    }
```

5. In `load`, replace the `audio_file` check with one that covers both names:

```rust
        let names = std::iter::once(&meta.audio_file).chain(&meta.system_audio_file);
        for name in names {
            if Path::new(name).file_name() != Some(OsStr::new(name)) {
                bail!("invalid audio file {name:?} in {}", path.display());
            }
        }
```

6. In `recover_after_crash`, replace the `Status::Recording` arm with:

```rust
                Status::Recording => {
                    let repaired = repair_wav(&self.audio_path(&meta));
                    let system_ok = self
                        .system_audio_path(&meta)
                        .map(|p| repair_wav(&p).is_ok());
                    self.update(&meta.id, |m| {
                        // A broken system track loses only the remote side; keep the microphone.
                        if system_ok == Some(false) {
                            m.system_audio_file = None;
                        }
                        match repaired {
                            Ok(duration) => {
                                m.status = Status::Recovered;
                                m.duration_s = duration;
                            }
                            Err(e) => {
                                m.status = Status::Failed;
                                m.error = Some(format!("Recording could not be recovered: {e}"));
                            }
                        }
                    })
                }
```

- [ ] **Step 4: Run the tests**

Run: `cargo test -p annotator-app library::`
Expected: all library tests pass, including the existing `load_rejects_audio_file_outside_the_meeting_folder`.

- [ ] **Step 5: Stage**

```bash
git add app/src-tauri/src/library.rs
```
Commit message: `feat(app): store the system-audio track of online meetings`

---

### Task 2: The final pass uses the system track

**Files:**
- Modify: `app/src-tauri/src/jobs.rs:241-245`

- [ ] **Step 1: Write the failing test**

Add to the `tests` module in `jobs.rs`:

```rust
    #[test]
    fn online_meeting_labels_the_owner_track() {
        let s = setup(None, false, false);
        let m = meeting(&s.lib);
        let m = s
            .lib
            .update(&m.id, |m| {
                m.system_audio_file = Some(crate::library::SYSTEM_AUDIO.into())
            })
            .unwrap();
        std::fs::write(
            s.lib.system_audio_path(&m).unwrap(),
            annotator_core::audio::wav_bytes_16k(&vec![0.1f32; 16_000 * 2]),
        )
        .unwrap();
        s.jobs.enqueue(&m.id, None).unwrap();
        wait_for(&s.lib, &m.id, Status::Ready);
        let t = s.lib.load_transcript(&m.id).unwrap().unwrap();
        // Both tracks say the same two words; echo removal ignores mic segments under three words.
        let mut labels: Vec<&str> = t.segments.iter().map(|s| s.speaker.as_str()).collect();
        labels.sort();
        assert_eq!(labels, vec!["Saya", "spk0"]);
        assert_eq!(t.audio.inputs.len(), 2);
    }
```

- [ ] **Step 2: Run it to see it fail**

Run: `cargo test -p annotator-app online_meeting_labels_the_owner_track`
Expected: FAIL; the labels are only `["spk0"]` and there is one input.

- [ ] **Step 3: Implement**

In `Worker::transcribe`, replace `system: None,` with:

```rust
                system: self.library.system_audio_path(&meta),
```

- [ ] **Step 4: Run the jobs tests**

Run: `cargo test -p annotator-app jobs::`
Expected: all pass.

- [ ] **Step 5: Stage**

```bash
git add app/src-tauri/src/jobs.rs
```
Commit message: `feat(app): run the dual-track final pass for online meetings`

---

### Task 3: Recorder tracks, alignment and live forwarding

**Files:**
- Modify: `app/src-tauri/src/recorder.rs`
- Modify: `app/src-tauri/src/commands.rs` (one call, temporarily; Task 5 replaces it)

- [ ] **Step 1: Write the failing tests**

Add to the `tests` module in `recorder.rs` (it already has `sine` and `samples`):

```rust
    #[test]
    fn aligned_sink_pads_the_time_before_the_first_audio() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.wav");
        let t0 = Instant::now() - Duration::from_millis(600);
        let mut sink = WavSink::create(&path, 16_000).unwrap().aligned_to(t0);
        // A 0.1 s chunk arriving 0.6 s after t0 started 0.5 s after it.
        sink.write(&sine(16_000, 0.1, 1)).unwrap();
        sink.write(&sine(16_000, 0.1, 1)).unwrap();
        let duration = sink.finish().unwrap();
        // 0.5 s lead + 0.2 s audio, with slack for the test's own run time
        assert!((0.7..0.75).contains(&duration), "{duration}");
        let lead: Vec<i16> = hound::WavReader::open(&path)
            .unwrap()
            .samples::<i16>()
            .take(7_900)
            .map(Result::unwrap)
            .collect();
        assert!(lead.iter().all(|&s| s == 0));
    }

    #[test]
    fn sink_forwards_16k_audio_to_the_live_channel() {
        let dir = tempfile::tempdir().unwrap();
        let (tx, rx) = mpsc::channel();
        let mut sink = WavSink::create(&dir.path().join("a.wav"), 48_000)
            .unwrap()
            .with_live(tx);
        for chunk in sine(48_000, 1.0, 1).chunks(4_800) {
            sink.write(chunk).unwrap();
        }
        sink.finish().unwrap();
        let forwarded: usize = rx.try_iter().map(|c| c.len()).sum();
        // the resampler holds back a short tail that only `finish` writes
        assert!((14_000..=16_000).contains(&forwarded), "{forwarded}");

        // A live thread that has gone away must not stop the recording.
        let (tx, rx) = mpsc::channel();
        drop(rx);
        let mut sink = WavSink::create(&dir.path().join("b.wav"), 16_000)
            .unwrap()
            .with_live(tx);
        sink.write(&sine(16_000, 0.1, 1)).unwrap();
    }

    #[test]
    fn start_errors_name_the_track() {
        let denied = || cpal::Error::from(cpal::ErrorKind::PermissionDenied);
        assert_eq!(start_err(Track::Mic, denied()).to_string(), PERMISSION_DENIED);
        assert_eq!(
            start_err(Track::System, denied()).to_string(),
            SYSTEM_PERMISSION_DENIED
        );
        let mic = start_err(Track::Mic, cpal::ErrorKind::DeviceNotAvailable.into()).to_string();
        assert!(mic.starts_with("Microphone error"), "{mic}");
        let system =
            start_err(Track::System, cpal::ErrorKind::DeviceNotAvailable.into()).to_string();
        assert!(
            system.starts_with("System audio error") && system.contains("14.6"),
            "{system}"
        );
    }
```

- [ ] **Step 2: Run them to see them fail**

Run: `cargo test -p annotator-app recorder::`
Expected: compile errors (`aligned_to`, `with_live`, `start_err`, `Track`, `SYSTEM_PERMISSION_DENIED` don't exist).

- [ ] **Step 3: Implement**

1. Module doc and imports at the top of `recorder.rs`:

```rust
//! Microphone and system-audio recording to crash-safe 16 kHz mono WAVs.

use std::fs::{File, OpenOptions};
use std::io::{BufWriter, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use annotator_core::audio::{SAMPLE_RATE, StreamResampler};
use anyhow::{Context, Result, anyhow, bail};
use cpal::Sample;
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use hound::{SampleFormat, WavSpec, WavWriter};
use serde::Serialize;

/// The source a recorder captures.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Track {
    Mic,
    System,
}

impl Track {
    fn name(self) -> &'static str {
        match self {
            Track::Mic => "Microphone",
            Track::System => "System audio",
        }
    }
}
```

2. Replace `WavSink` (struct and `impl`, keep `finish` as it is) with:

```rust
pub struct WavSink {
    writer: WavWriter<BufWriter<File>>,
    resampler: StreamResampler,
    input_rate: u32,
    unflushed: usize,
    written: u64,
    /// Start of the recording; taken when the first audio arrives.
    t0: Option<Instant>,
    live: Option<Sender<Vec<f32>>>,
}

impl WavSink {
    pub fn create(path: &Path, input_rate: u32) -> Result<Self> {
        let spec = WavSpec {
            channels: 1,
            sample_rate: SAMPLE_RATE,
            bits_per_sample: 16,
            sample_format: SampleFormat::Int,
        };
        let mut writer = WavWriter::create(path, spec)?;
        writer.flush()?; // leaves a valid (empty) WAV header on disk right away
        Ok(Self {
            writer,
            resampler: StreamResampler::new(input_rate)?,
            input_rate,
            unflushed: 0,
            written: 0,
            t0: None,
            live: None,
        })
    }

    /// Pads the file with silence from `t0` to the first audio, so tracks started together line up.
    pub fn aligned_to(mut self, t0: Instant) -> Self {
        self.t0 = Some(t0);
        self
    }

    /// Also sends the 16 kHz audio to `live`; a receiver that has gone away is ignored.
    pub fn with_live(mut self, live: Sender<Vec<f32>>) -> Self {
        self.live = Some(live);
        self
    }

    /// Mono samples at the input rate.
    pub fn write(&mut self, mono: &[f32]) -> Result<()> {
        if let Some(t0) = self.t0.take() {
            // The chunk has just arrived, so its capture began one chunk length ago.
            let lead = t0.elapsed().as_secs_f64() - mono.len() as f64 / self.input_rate as f64;
            self.append(&vec![0.0; (lead.max(0.0) * SAMPLE_RATE as f64) as usize])?;
        }
        let pcm = self.resampler.push(mono)?;
        self.append(&pcm)?;
        if let Some(live) = &self.live {
            let _ = live.send(pcm);
        }
        Ok(())
    }

    fn append(&mut self, pcm: &[f32]) -> Result<()> {
        for &s in pcm {
            self.writer.write_sample(to_i16(s))?;
        }
        self.written += pcm.len() as u64;
        self.unflushed += pcm.len();
        // flush rewrites the header sizes so the file stays readable; recover() restores
        // anything written after the last flush
        if self.unflushed >= SAMPLE_RATE as usize {
            self.writer.flush()?;
            self.unflushed = 0;
        }
        Ok(())
    }
```

`finish` destructures with `..`, so it compiles unchanged.

3. Replace the `PERMISSION_DENIED` block with:

```rust
/// Error texts the UI recognizes to offer opening the macOS privacy settings.
pub const PERMISSION_DENIED: &str = "microphone-permission-denied";
pub const SYSTEM_PERMISSION_DENIED: &str = "system-audio-permission-denied";
```

4. Replace `Recorder::start` with:

```rust
    /// Starts capturing `track` into `path`. The file is padded to begin at `t0`, and `live`
    /// receives the 16 kHz audio as it is written.
    pub fn start(
        track: Track,
        path: &Path,
        t0: Instant,
        live: Option<Sender<Vec<f32>>>,
        on_level: impl Fn(f32) + Send + 'static,
        on_error: impl Fn(String) + Send + 'static,
    ) -> Result<Self> {
        let host = cpal::default_host();
        let device = match track {
            Track::Mic => host
                .default_input_device()
                .context("No microphone found. Connect one and try again.")?,
            // An input stream on an output device records it through a Core Audio process tap.
            Track::System => host
                .default_output_device()
                .context("No sound output device found, so system audio can't be recorded.")?,
        };
        let name = device
            .description()
            .map(|d| d.name().to_string())
            .unwrap_or_else(|_| track.name().into());
        let config = match track {
            Track::Mic => device.default_input_config(),
            Track::System => device.default_output_config(),
        }
        .map_err(|e| start_err(track, e))?;
        let channels = config.channels() as usize;
        let mut sink = WavSink::create(path, config.sample_rate())?.aligned_to(t0);
        if let Some(live) = live {
            sink = sink.with_live(live);
        }
        let (tx, rx) = mpsc::channel();
        let err_tx = tx.clone();
        let on_stream_error = move |e: cpal::Error| {
            if e.kind() == cpal::ErrorKind::Xrun {
                return; // CPU overload glitch; the recording should keep running
            }
            let _ = err_tx.send(Msg::Error(format!("{} error: {e}", track.name())));
        };
        let stream = match config.sample_format() {
            cpal::SampleFormat::F32 => device.build_input_stream(
                config.config(),
                move |data: &[f32], _: &cpal::InputCallbackInfo| {
                    let _ = tx.send(Msg::Audio(data.to_vec()));
                },
                on_stream_error,
                None,
            ),
            cpal::SampleFormat::I16 => device.build_input_stream(
                config.config(),
                move |data: &[i16], _: &cpal::InputCallbackInfo| {
                    let _ = tx.send(Msg::Audio(
                        data.iter().map(|s| s.to_sample::<f32>()).collect(),
                    ));
                },
                on_stream_error,
                None,
            ),
            other => bail!("Unsupported {} sample format {other:?}", track.name()),
        }
        .map_err(|e| start_err(track, e))?;
        stream.play().map_err(|e| start_err(track, e))?;
        // Spawned only after play() succeeds, so a failed play() doesn't leave an orphaned writer thread.
        let writer = thread::spawn(move || write_loop(rx, sink, channels, &on_level, &on_error));
        Ok(Self {
            stream,
            writer,
            path: path.to_path_buf(),
            device: name,
        })
    }
```

5. Replace `mic_err` with:

```rust
fn start_err(track: Track, e: cpal::Error) -> anyhow::Error {
    let denied = e.kind() == cpal::ErrorKind::PermissionDenied;
    match (track, denied) {
        (Track::Mic, true) => anyhow!(PERMISSION_DENIED),
        (Track::System, true) => anyhow!(SYSTEM_PERMISSION_DENIED),
        (Track::Mic, false) => anyhow!("Microphone error: {e}"),
        (Track::System, false) => {
            anyhow!("System audio error: {e}. Online meetings need macOS 14.6 or later.")
        }
    }
}
```

`write_loop` is unchanged.

- [ ] **Step 4: Run the recorder tests**

The crate only compiles once `commands.rs` uses the new signature. Update the single call in `commands.rs::start_recording` to

```rust
    let recorder = match Recorder::start(
        crate::recorder::Track::Mic,
        &lib.audio_path(&meta),
        std::time::Instant::now(),
        None,
```

(keeping the two closures as they are). Then run `cargo test -p annotator-app recorder::`.
Expected: all recorder tests pass. Task 5 replaces this call entirely.

- [ ] **Step 5: Stage**

```bash
git add app/src-tauri/src/recorder.rs app/src-tauri/src/commands.rs
```
Commit message: `feat(app): record system audio, align tracks and forward audio for the live draft`

---

### Task 4: Live-draft thread

**Files:**
- Create: `app/src-tauri/src/live.rs`
- Modify: `app/src-tauri/src/lib.rs:1-6` (add `pub mod live;`)

- [ ] **Step 1: Write the module with its failing test**

Create `app/src-tauri/src/live.rs` with the public items stubbed and the test:

```rust
//! Live draft: transcribes each finished utterance of one track while recording.

use std::path::PathBuf;
use std::sync::mpsc::Receiver;
use std::thread;

use annotator_core::asr::AsrOptions;
use annotator_core::asr::openrouter::{ALLOWED_MODELS, OpenRouterEngine};
use annotator_core::live::LiveSession;
use annotator_core::vad::SileroStream;
use serde::Serialize;

use crate::recorder::Track;

/// Same endpointing as the CLI's `live` command.
const MIN_SILENCE_S: f32 = 0.5;
const MAX_SPEECH_S: f32 = 10.0;

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct DraftLine {
    pub track: Track,
    pub start: f64,
    pub end: f64,
    pub text: String,
}

#[derive(Debug, Clone, PartialEq)]
pub enum LiveMsg {
    Line(DraftLine),
    /// Sent once when transcription starts failing; a later line means it recovered.
    Error(String),
}

/// Runs until the recorder closes the channel.
pub fn run(
    mut session: LiveSession,
    track: Track,
    audio: Receiver<Vec<f32>>,
    emit: &dyn Fn(LiveMsg),
) {
    todo!()
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;
    use std::sync::mpsc;

    use annotator_core::asr::AsrEngine;
    use annotator_core::vad::{StreamingVad, Utterance};

    use super::*;

    /// One utterance per pushed chunk, one second apart.
    struct PerChunk(f64);
    impl StreamingVad for PerChunk {
        fn push(&mut self, pcm: &[f32]) -> Vec<Utterance> {
            let start = self.0;
            self.0 += 1.0;
            vec![(start, pcm.to_vec())]
        }
        fn flush(&mut self) -> Vec<Utterance> {
            Vec::new()
        }
    }

    /// Replies with the scripted results in order; `None` is an error.
    struct Script(Mutex<Vec<Option<&'static str>>>);
    impl AsrEngine for Script {
        fn transcribe(&self, _clip: &[f32], _o: &AsrOptions) -> annotator_core::Result<String> {
            match self.0.lock().unwrap().remove(0) {
                Some(text) => Ok(text.into()),
                None => Err(annotator_core::Error::Asr("offline".into())),
            }
        }
        fn name(&self) -> String {
            "script".into()
        }
    }

    #[test]
    fn emits_labelled_lines_and_one_error_per_failure_streak() {
        let asr = Script(Mutex::new(vec![
            Some("rapat dimulai"),
            None,
            None,
            Some("lanjut ke agenda"),
            None,
        ]));
        let session = LiveSession::new(&asr, Box::new(PerChunk(0.0)), AsrOptions::default());
        let (tx, rx) = mpsc::channel();
        for _ in 0..5 {
            tx.send(vec![0.0f32; 16_000]).unwrap();
        }
        drop(tx);
        let got = Mutex::new(Vec::new());
        run(session, Track::System, rx, &|m| got.lock().unwrap().push(m));
        let got = got.into_inner().unwrap();
        let summary: Vec<String> = got
            .iter()
            .map(|m| match m {
                LiveMsg::Line(l) => format!("{:?} {}-{} {}", l.track, l.start, l.end, l.text),
                LiveMsg::Error(_) => "error".into(),
            })
            .collect();
        assert_eq!(
            summary,
            vec![
                "System 0-1 rapat dimulai",
                "error",
                "System 3-4 lanjut ke agenda",
                "error",
            ]
        );
    }
}
```

Add `pub mod live;` to `lib.rs` after `pub mod library;`.

- [ ] **Step 2: Run the test to see it fail**

Run: `cargo test -p annotator-app live::`
Expected: FAIL with the `todo!()` panic.

- [ ] **Step 3: Implement `run` and `spawn`**

Replace the `run` stub with:

```rust
/// Runs until the recorder closes the channel.
pub fn run(
    mut session: LiveSession,
    track: Track,
    audio: Receiver<Vec<f32>>,
    emit: &dyn Fn(LiveMsg),
) {
    let mut failing = false;
    for chunk in audio {
        for result in session.push(&chunk) {
            match result {
                Ok(e) => {
                    failing = false;
                    emit(LiveMsg::Line(DraftLine {
                        track,
                        start: e.start,
                        end: e.end,
                        text: e.text,
                    }));
                }
                Err(e) => {
                    if !failing {
                        emit(LiveMsg::Error(e.to_string()));
                    }
                    failing = true;
                }
            }
        }
    }
}

/// Starts the live draft for one track on its own thread. The unfinished last utterance is
/// dropped at Stop, because the draft is discarded anyway.
pub fn spawn(
    track: Track,
    api_key: String,
    vad_model: PathBuf,
    audio: Receiver<Vec<f32>>,
    emit: impl Fn(LiveMsg) + Send + 'static,
) {
    thread::spawn(move || {
        let engines = OpenRouterEngine::new(ALLOWED_MODELS[0], &api_key).and_then(|asr| {
            Ok((asr, SileroStream::new(&vad_model, MIN_SILENCE_S, MAX_SPEECH_S)?))
        });
        match engines {
            Ok((asr, vad)) => run(
                LiveSession::new(&asr, Box::new(vad), AsrOptions::default()),
                track,
                audio,
                &emit,
            ),
            Err(e) => emit(LiveMsg::Error(e.to_string())),
        }
    });
}
```

- [ ] **Step 4: Run the test**

Run: `cargo test -p annotator-app live::`
Expected: PASS. (`spawn` is unused until Task 5; a dead-code warning is fine here.)

- [ ] **Step 5: Stage**

```bash
git add app/src-tauri/src/live.rs app/src-tauri/src/lib.rs
```
Commit message: `feat(app): add the live-draft thread`

---

### Task 5: Commands for two-track recording and the live draft

**Files:**
- Modify: `app/src-tauri/src/commands.rs`
- Modify: `app/src-tauri/src/lib.rs` (register `open_system_audio_settings`)
- Modify: `app/src-tauri/Info.plist`

This task has no unit tests, because it is the Tauri layer (spec §6). Building, clippy, the full test suite and the Task 7 smoke test verify it.

- [ ] **Step 1: Imports, constants and state**

In `commands.rs`, change the imports to:

```rust
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::thread;
use std::time::Instant;

use annotator_core::models::ModelStore;
use annotator_core::transcript::Transcript;
use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter, Manager, State};

use crate::export::{self, Format};
use crate::jobs::Jobs;
use crate::library::{self, Library, Meta, Source, Speaker, Status};
use crate::live::{self, LiveMsg};
use crate::recorder::{Recorder, Track};
use crate::setup::{self, MissingModel};
```

After `pub const RECORDING_ERROR: &str = "recording-error";` add:

```rust
pub const LIVE_DRAFT: &str = "live-draft";
pub const LIVE_DRAFT_ERROR: &str = "live-draft-error";
```

Replace `pub recording: Mutex<Option<(String, Recorder)>>,` in `AppState` with `pub recording: Mutex<Option<Session>>,` and add below `AppState`:

```rust
pub struct Session {
    id: String,
    mic: Recorder,
    system: Option<Recorder>,
}

impl Session {
    /// Stops both tracks. Returns the microphone duration and whether the system
    /// track, if any, was saved.
    fn stop(self) -> (anyhow::Result<f64>, bool) {
        let system_kept = self.system.is_none_or(|r| r.stop().is_ok());
        (self.mic.stop(), system_kept)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Mode {
    InPerson,
    Online,
}

#[derive(Clone, Serialize)]
struct Level {
    track: Track,
    rms: f32,
}
```

Replace `RecordingStarted` with:

```rust
#[derive(Serialize)]
pub struct RecordingStarted {
    meta: Meta,
    device: String,
    system_device: Option<String>,
    live: bool,
}
```

In `is_recording`, replace `.is_some_and(|(rec_id, _)| rec_id == id)` with `.is_some_and(|s| s.id == id)`.

- [ ] **Step 2: Start**

Replace `start_recording` with:

```rust
/// The API key and VAD model for the live draft; `None` with the local engine.
fn live_config(state: &AppState) -> Option<(String, PathBuf)> {
    match &state.asr {
        setup::Asr::OpenRouter { api_key } => {
            Some((api_key.clone(), state.store.path("silero-vad").ok()?))
        }
        setup::Asr::Local => None,
    }
}

fn start_track(
    app: &AppHandle,
    track: Track,
    path: &Path,
    t0: Instant,
    live: Option<&(String, PathBuf)>,
) -> anyhow::Result<Recorder> {
    let sender = live.map(|(api_key, vad_model)| {
        let (tx, rx) = mpsc::channel();
        let app = app.clone();
        live::spawn(track, api_key.clone(), vad_model.clone(), rx, move |msg| {
            let _ = match msg {
                LiveMsg::Line(line) => app.emit(LIVE_DRAFT, line),
                LiveMsg::Error(e) => app.emit(LIVE_DRAFT_ERROR, e),
            };
        });
        tx
    });
    let (level_app, error_app) = (app.clone(), app.clone());
    Recorder::start(
        track,
        path,
        t0,
        sender,
        move |rms| {
            let _ = level_app.emit(RECORDING_LEVEL, Level { track, rms });
        },
        move |message| {
            let _ = error_app.emit(RECORDING_ERROR, message);
        },
    )
}

/// Starts the microphone and, for online meetings, the system track, both aligned to one start instant.
fn start_session(
    app: &AppHandle,
    lib: &Library,
    meta: &Meta,
    live: Option<&(String, PathBuf)>,
) -> anyhow::Result<Session> {
    let t0 = Instant::now();
    let mic = start_track(app, Track::Mic, &lib.audio_path(meta), t0, live)?;
    let system = match lib.system_audio_path(meta) {
        Some(path) => match start_track(app, Track::System, &path, t0, live) {
            Ok(r) => Some(r),
            Err(e) => {
                let _ = mic.stop();
                return Err(e);
            }
        },
        None => None,
    };
    Ok(Session {
        id: meta.id.clone(),
        mic,
        system,
    })
}

#[tauri::command]
pub fn start_recording(
    app: AppHandle,
    state: State<AppState>,
    title: String,
    mode: Mode,
) -> Res<RecordingStarted> {
    let mut recording = state.recording.lock().unwrap();
    if recording.is_some() {
        return Err("A recording is already running.".into());
    }
    let lib = &state.library;
    let meta = lib
        .create(&title, Source::Recorded, "wav", None, Status::Recording)
        .map_err(err)?;
    let live = live_config(&state);
    let started = match mode {
        Mode::InPerson => Ok(meta.clone()),
        Mode::Online => lib.update(&meta.id, |m| {
            m.system_audio_file = Some(library::SYSTEM_AUDIO.into())
        }),
    }
    .and_then(|meta| Ok((start_session(&app, lib, &meta, live.as_ref())?, meta)));
    let (session, meta) = match started {
        Ok(v) => v,
        Err(e) => {
            let _ = lib.delete(&meta.id);
            return Err(err(e));
        }
    };
    let result = RecordingStarted {
        device: session.mic.device.clone(),
        system_device: session.system.as_ref().map(|r| r.device.clone()),
        live: live.is_some(),
        meta: meta.clone(),
    };
    *recording = Some(session);
    set_title(&app, RECORDING_TITLE);
    let _ = app.emit(MEETING_UPDATED, &meta);
    Ok(result)
}
```

- [ ] **Step 3: Stop and exit**

In `stop`, replace the beginning up to `let meta = match recorder.stop() {` with:

```rust
    let Some(session) = state.recording.lock().unwrap().take() else {
        return Ok(None);
    };
    set_title(app, TITLE);
    let id = session.id.clone();
    let (mic, system_kept) = session.stop();
    let meta = match mic {
```

and inside the `Ok(duration)` arm replace `.update(&id, |m| m.duration_s = duration)` with:

```rust
                .update(&id, |m| {
                    m.duration_s = duration;
                    if !system_kept {
                        m.system_audio_file = None;
                    }
                })
```

Replace the body of `save_on_exit` with:

```rust
    let Some(session) = state.recording.lock().unwrap().take() else {
        return Ok(());
    };
    let id = session.id.clone();
    let (mic, system_kept) = session.stop();
    let duration = mic?;
    state.library.update(&id, |m| {
        m.status = Status::Recovered;
        m.duration_s = duration;
        if !system_kept {
            m.system_audio_file = None;
        }
    })?;
    Ok(())
```

- [ ] **Step 4: Settings command**

Replace `open_mic_settings` with:

```rust
fn open_privacy_settings(anchor: &str) -> Res<()> {
    let status = std::process::Command::new("open")
        .arg(format!(
            "x-apple.systempreferences:com.apple.preference.security?{anchor}"
        ))
        .status()
        .map_err(|e| e.to_string())?;
    if status.success() {
        Ok(())
    } else {
        Err(format!("open exited with {status}"))
    }
}

#[tauri::command]
pub fn open_mic_settings() -> Res<()> {
    open_privacy_settings("Privacy_Microphone")
}

/// System audio recording is granted in the "Screen & System Audio Recording" pane.
#[tauri::command]
pub fn open_system_audio_settings() -> Res<()> {
    open_privacy_settings("Privacy_ScreenCapture")
}
```

In `lib.rs`, add `commands::open_system_audio_settings,` after `commands::open_mic_settings,` in `generate_handler!`.

- [ ] **Step 5: Info.plist**

Add inside `<dict>` in `app/src-tauri/Info.plist`, after the microphone entry:

```xml
    <key>NSAudioCaptureUsageDescription</key>
    <string>Meeting Annotator records the other participants of an online meeting from your Mac's sound output to transcribe it.</string>
```

- [ ] **Step 6: Build and test**

Run:
```bash
cargo build -p annotator-app 2>&1 | tail -3
cargo clippy --workspace --all-targets -- -D warnings 2>&1 | tail -3
cargo fmt --all -- --check && echo fmt-ok
cargo test --workspace 2>&1 | grep -E '^test result|FAILED|panicked'
```
Expected: build and clippy clean, `fmt-ok`, all test results `ok` (app 51 = 43 + 3 library + 1 jobs + 3 recorder + 1 live; core 71; CLI 1).

- [ ] **Step 7: Stage**

```bash
git add app/src-tauri/src/commands.rs app/src-tauri/src/lib.rs app/src-tauri/Info.plist
```
Commit message: `feat(app): record online meetings with a live draft`

---

### Task 6: UI for mode choice, meters, live draft and system-audio permission

**Files:**
- Modify: `app/src/api.ts`, `app/src/strings.ts`, `app/src/styles.css`, `app/src/App.tsx`, `app/src/components/Sidebar.tsx`, `app/src/components/RecordingPane.tsx`, `app/src/components/SpeakersSelect.tsx`, `app/src/components/StatusPane.tsx`, `app/src/components/TranscriptPane.tsx`

No JS test runner exists (2a spec §6). Verify with `npm run typecheck` and `npm run build` in `app/`, and the Task 7 smoke test.

- [ ] **Step 1: `api.ts`**

In `Meta`, after `audio_file: string;` add `system_audio_file: string | null;`.

After the `ExportFormat` type add:

```ts
export type RecordingMode = "in-person" | "online";
export type Track = "mic" | "system";

export interface RecordingStarted {
  meta: Meta;
  device: string;
  system_device: string | null;
  /** Whether live-draft events will arrive (OpenRouter engine only). */
  live: boolean;
}

export interface Level {
  track: Track;
  rms: number;
}

export interface DraftLine {
  track: Track;
  start: number;
  end: number;
  text: string;
}
```

Below `PERMISSION_DENIED` add:

```ts
/** Error text when macOS blocks system-audio recording. */
export const SYSTEM_PERMISSION_DENIED = "system-audio-permission-denied";
```

In `api`, replace `startRecording` and add the settings call:

```ts
  startRecording: (title: string, mode: RecordingMode) =>
    invoke<RecordingStarted>("start_recording", { title, mode }),
```
```ts
  openSystemAudioSettings: () => invoke<void>("open_system_audio_settings"),
```

In `events`, replace `recordingLevel` and add the draft events:

```ts
  recordingLevel: (cb: Handler<Level>) => listen<Level>("recording-level", (e) => cb(e.payload)),
  liveDraft: (cb: Handler<DraftLine>) => listen<DraftLine>("live-draft", (e) => cb(e.payload)),
  liveDraftError: (cb: Handler<string>) => listen<string>("live-draft-error", (e) => cb(e.payload)),
```

- [ ] **Step 2: `strings.ts`**

After `openSettings: "Open System Settings",` add:

```ts
  recordingMode: "Recording mode",
  inPerson: "In person",
  online: "Online",
  otherParticipants: "Other participants",
  mic: "Mic",
  system: "System",
  owner: "Saya",
  others: "Others",
  draftCaption: "Draft — the final transcript is made after Stop.",
  draftUnavailable: "Live draft unavailable. The recording continues.",
  systemBlockedTitle: "System audio access is off",
  systemBlockedBody:
    "Allow Meeting Annotator to record system audio in System Settings, then press Record again. Or record only your microphone.",
  micOnly: "Continue with mic only",
```

- [ ] **Step 3: `SpeakersSelect.tsx`**

Replace the file with:

```tsx
import { S } from "../strings";

const COUNTS = [1, 2, 3, 4, 5, 6, 7, 8, 9, 10];

interface Props {
  value: number | null;
  onChange: (n: number | null) => void;
  /** Online meetings count only the remote participants, so one is a valid answer. */
  online?: boolean;
}

/** `null` means automatic speaker count. */
export function SpeakersSelect({ value, onChange, online = false }: Props) {
  const counts = online ? COUNTS : COUNTS.slice(1);
  return (
    <label className="speakers-select">
      {online ? S.otherParticipants : S.speakers}
      <select value={value ?? ""} onChange={(e) => onChange(e.target.value ? Number(e.target.value) : null)}>
        <option value="">{S.auto}</option>
        {counts.map((n) => (
          <option key={n} value={n}>
            {n}
          </option>
        ))}
      </select>
    </label>
  );
}
```

In `StatusPane.tsx` (line 25) and `TranscriptPane.tsx` (line 168), add `online={meta.system_audio_file !== null}` to `<SpeakersSelect … />`.

- [ ] **Step 4: `Sidebar.tsx`**

Change the imports and props:

```tsx
import type { JobProgress, Meta, RecordingMode } from "../api";
```
```tsx
interface Props {
  meetings: Meta[];
  selected: string | null;
  recording: boolean;
  mode: RecordingMode;
  progress: Record<string, JobProgress>;
  onSelect: (id: string) => void;
  onModeChange: (mode: RecordingMode) => void;
  onRecord: () => void;
  onImport: () => void;
}

const MODES: { mode: RecordingMode; label: string }[] = [
  { mode: "in-person", label: S.inPerson },
  { mode: "online", label: S.online },
];
```

Update the destructuring to include `mode` and `onModeChange`, and insert right after the Record button:

```tsx
      <div className="segmented" role="radiogroup" aria-label={S.recordingMode}>
        {MODES.map((m) => (
          <button
            key={m.mode}
            role="radio"
            aria-checked={mode === m.mode}
            className={mode === m.mode ? "on" : undefined}
            disabled={recording}
            onClick={() => onModeChange(m.mode)}
          >
            {m.label}
          </button>
        ))}
      </div>
```

- [ ] **Step 5: `RecordingPane.tsx`**

Replace the imports and `RecordingPane`, and add `SystemAudioBlocked` after `MicBlocked`:

```tsx
import { useEffect, useRef, useState } from "react";
import { events, type DraftLine, type Meta, type Track } from "../api";
import { formatClock } from "../format";
import { S } from "../strings";
import { useEvent } from "../useEvent";
import { PaneHeader } from "./PaneHeader";
import { SpeakersSelect } from "./SpeakersSelect";

interface Props {
  device: string;
  systemDevice: string | null;
  live: boolean;
  startedAt: number;
  speakers: number | null;
  onSpeakersChange: (n: number | null) => void;
  onStop: (numSpeakers: number | null) => void;
}

export function RecordingPane({ device, systemDevice, live, startedAt, speakers, onSpeakersChange, onStop }: Props) {
  const online = systemDevice !== null;
  const [now, setNow] = useState(Date.now());
  const [levels, setLevels] = useState<Record<Track, number>>({ mic: 0, system: 0 });
  const [lines, setLines] = useState<DraftLine[]>([]);
  const [draftFailing, setDraftFailing] = useState(false);
  const list = useRef<HTMLUListElement>(null);
  useEffect(() => {
    const timer = setInterval(() => setNow(Date.now()), 500);
    return () => clearInterval(timer);
  }, []);
  useEffect(() => {
    if (list.current) list.current.scrollTop = list.current.scrollHeight;
  }, [lines]);
  useEvent(events.recordingLevel, ({ track, rms }) => setLevels((l) => ({ ...l, [track]: rms })));
  useEvent(events.liveDraft, (line) => {
    setDraftFailing(false);
    setLines((all) => [...all, line]);
  });
  useEvent(events.liveDraftError, () => setDraftFailing(true));
  return (
    <div className="center-pane">
      <div className="timer">{formatClock((now - startedAt) / 1000)}</div>
      <Meter label={online ? S.mic : null} level={levels.mic} device={device} />
      {systemDevice !== null && <Meter label={S.system} level={levels.system} device={systemDevice} />}
      <SpeakersSelect value={speakers} onChange={onSpeakersChange} online={online} />
      <button className="record" onClick={() => onStop(speakers)}>
        {S.stop}
      </button>
      <p className="notice">{S.notice}</p>
      {live && (
        <section className="draft">
          <p className={draftFailing ? "error-text" : "muted"}>{draftFailing ? S.draftUnavailable : S.draftCaption}</p>
          <ul ref={list} aria-live="polite">
            {lines.map((line, i) => (
              <li key={i}>
                {online && <span className="draft-speaker">{line.track === "mic" ? S.owner : S.others}</span>}
                {line.text}
              </li>
            ))}
          </ul>
        </section>
      )}
    </div>
  );
}

function Meter({ label, level, device }: { label: string | null; level: number; device: string }) {
  return (
    <div className="meter-row">
      <div className="meter" aria-hidden="true">
        {/* speech RMS is usually below 0.25, so scale it up for the meter */}
        <div style={{ width: `${Math.min(1, level * 4) * 100}%` }} />
      </div>
      <p className="muted">{label ? `${label} · ${device}` : device}</p>
    </div>
  );
}
```

```tsx
export function SystemAudioBlocked({
  onOpen,
  onMicOnly,
  onDismiss,
}: {
  onOpen: () => void;
  onMicOnly: () => void;
  onDismiss: () => void;
}) {
  return (
    <div className="pane-body status">
      <h3>{S.systemBlockedTitle}</h3>
      <p className="muted">{S.systemBlockedBody}</p>
      <div className="row-actions">
        <button className="primary" onClick={onOpen}>
          {S.openSettings}
        </button>
        <button className="secondary" onClick={onMicOnly}>
          {S.micOnly}
        </button>
        <button className="secondary" onClick={onDismiss}>
          {S.dismiss}
        </button>
      </div>
    </div>
  );
}
```

- [ ] **Step 6: `App.tsx`**

1. Imports:

```tsx
import {
  api,
  errorText,
  events,
  PERMISSION_DENIED,
  SYSTEM_PERMISSION_DENIED,
  type JobProgress,
  type Meta,
  type MissingModel,
  type RecordingMode,
} from "./api";
import { MicBlocked, RecordingElsewhere, RecordingPane, SystemAudioBlocked } from "./components/RecordingPane";
```

2. Below `AUDIO_EXTENSIONS` add:

```tsx
const MODE_KEY = "recording-mode";

function loadMode(): RecordingMode {
  try {
    return localStorage.getItem(MODE_KEY) === "online" ? "online" : "in-person";
  } catch {
    return "in-person";
  }
}
```

3. `Recording` gains two fields:

```tsx
interface Recording {
  id: string;
  device: string;
  systemDevice: string | null;
  live: boolean;
  startedAt: number;
  speakers: number | null;
}
```

4. In `Main`, after the `micBlocked` state add:

```tsx
  const [systemBlocked, setSystemBlocked] = useState(false);
  const [mode, setMode] = useState<RecordingMode>(loadMode);
  function changeMode(next: RecordingMode) {
    setMode(next);
    try {
      localStorage.setItem(MODE_KEY, next);
    } catch {
      // storage unavailable; the choice lasts for this session only
    }
  }
  /** Shows the matching permission pane; false for other errors. */
  function blocked(message: string): boolean {
    if (message === PERMISSION_DENIED) setMicBlocked(true);
    else if (message === SYSTEM_PERMISSION_DENIED) setSystemBlocked(true);
    else return false;
    return true;
  }
```

5. Replace the `recordingError` handler and `startRecording`:

```tsx
  useEvent(events.recordingError, (message) => {
    if (!blocked(message)) setToast(message);
    void stopRecording(recording?.speakers ?? null);
  });

  async function startRecording(recordMode: RecordingMode) {
    setMicBlocked(false);
    setSystemBlocked(false);
    try {
      const started = await api.startRecording(meetingTitle(new Date()), recordMode);
      setRecording({
        id: started.meta.id,
        device: started.device,
        systemDevice: started.system_device,
        live: started.live,
        startedAt: Date.now(),
        speakers: null,
      });
      setSelected(started.meta.id);
    } catch (e) {
      if (!blocked(errorText(e))) fail(e);
    }
  }
```

6. In the pane chain, after the `micBlocked` branch add:

```tsx
  } else if (systemBlocked) {
    pane = (
      <SystemAudioBlocked
        onOpen={() => api.openSystemAudioSettings().catch(fail)}
        onMicOnly={() => startRecording("in-person")}
        onDismiss={() => setSystemBlocked(false)}
      />
    );
```

and pass the new props to `RecordingPane`:

```tsx
        systemDevice={recording.systemDevice}
        live={recording.live}
```

7. In `<Sidebar … />` add `mode={mode}` and `onModeChange={changeMode}`, and change `onRecord={startRecording}` to `onRecord={() => startRecording(mode)}`.

- [ ] **Step 7: `styles.css`**

After the `.speakers-select` rule add:

```css
.segmented { display: flex; border: 1px solid var(--line); border-radius: 6px; overflow: hidden; }
.segmented button { flex: 1; border: 0; border-radius: 0; background: var(--surface); }
.segmented button.on { background: var(--select); font-weight: 600; }
.meter-row { display: grid; justify-items: center; gap: 4px; }
.meter-row p { margin: 0; }
.draft { width: min(560px, 100%); text-align: left; display: grid; gap: 6px; }
.draft p { margin: 0; }
.draft ul { list-style: none; margin: 0; padding: 8px 10px; max-height: 32vh; overflow-y: auto; background: var(--sunken); border-radius: 6px; display: grid; gap: 4px; }
.draft-speaker { font-weight: 600; margin-right: 6px; }
```

- [ ] **Step 8: Verify**

Run:
```bash
cd app && npm run typecheck && npm run build 2>&1 | tail -3
```
Expected: no type errors; the build writes `dist/`.

- [ ] **Step 9: Stage**

```bash
git add app/src
```
Commit message: `feat(app): online mode, live draft and system-audio permission in the UI`

---

### Task 7: Smoke test, docs and memory

The smoke test needs a person at the Mac (audio, clicks, permission prompts). The controller asks the user to run it and report each step, and marks nothing done without that report.

- [ ] **Step 1: Build and launch from the repo** (so `.env` with the OpenRouter key is found)

```bash
cd app && npm run tauri dev
```

- [ ] **Step 2: User runs the checks** (spec §6)

1. Online, with headphones, while a video plays: the draft shows "Others" lines and "Saya" lines for your own speech; the final transcript has "Saya" and remote speakers.
2. Online without headphones: the draft may repeat remote speech under "Saya"; the final transcript drops that echo.
3. Deny system-audio permission in System Settings, under Privacy & Security, Screen & System Audio Recording. The blocked pane appears, or note that the system track is silent instead. "Continue with mic only" records.
4. Turn Wi-Fi off during a recording: "Live draft unavailable" appears and recording continues; after Wi-Fi returns, new lines appear.
5. Quit during an Online recording: after reopening, the meeting is Recovered and both `audio.wav` and `system.wav` are in its folder.
6. In person still works as in 2a (no draft labels, one meter).

- [ ] **Step 3: Update the spec**

In `docs/superpowers/specs/2026-09-27-online-meetings-design.md` set `**Status:** Implemented (sub-project 2b)` and add `## 8. As built` with the smoke-test results, in particular what macOS does when system-audio permission is denied (step 3).

- [ ] **Step 4: Stage**

```bash
git add docs/superpowers/specs/2026-09-27-online-meetings-design.md
```
Commit message: `docs: mark online meetings (2b) spec as implemented`
