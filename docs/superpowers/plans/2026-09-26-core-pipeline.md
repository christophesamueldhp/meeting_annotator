# Core pipeline (Rust library + CLI) implementation plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Build `core/`, which holds a Rust library (`annotator-core`) that turns meeting audio into a speaker-attributed transcript (final pass plus a live draft API), and a CLI (`annotator`) that exercises it with local Whisper or OpenRouter (open-weight models only).

**Architecture:**
- The final pass decodes the audio, runs Silero VAD, runs sherpa-onnx diarization, builds per-speaker clips (≤ 30 s), transcribes each clip with a pluggable `AsrEngine`, filters hallucinations, then exports.
- For dual-track recordings, the pipeline labels the mic track "Saya", diarizes only the system track, and removes echoed mic speech.
- Every engine is a trait (`AsrEngine`, `Diarizer`, `VoiceDetector`, `StreamingVad`), so the pipeline is unit-tested with fakes and the models stay swappable.

**Tech stack:**
- Rust 1.98 (edition 2024)
- whisper-rs 0.16 (whisper.cpp 1.8.3; Metal on macOS)
- sherpa-onnx 1.13.8 (static onnxruntime)
- symphonia 0.6, rubato 5
- reqwest 0.13 (blocking + rustls)
- clap 4
- httpmock 0.8 (tests)
- The Python harness in `eval/`, used for fixtures, the OpenRouter benchmark and the parity check.

**Spec:** `docs/superpowers/specs/2026-09-26-core-pipeline-design.md`

**Conventions for every task:**
- Before any cargo command, run `export PATH="/opt/homebrew/opt/rustup/bin:$PATH"`. Homebrew's rustup is keg-only.
- Cargo commands run from `core/`; Python commands run from `eval/`, via `uv` only.
- Every commit message ends with a blank line followed by:
  ```
  Co-Authored-By: Claude Opus 5.5 (1M context) <noreply@anthropic.com>
  Claude-Session: https://claude.ai/code/session_01N9GjmYHwrqGzBNhdUDYorY
  ```
- The first build compiles whisper.cpp through cmake and downloads sherpa-onnx's static libraries (21 MB) into `target/`. It takes about 1.5 min.
- Facts verified in a spike (2026-09-26); rely on them:
  - `SileroVadModelConfig::default()` is all zeros, so set every field.
  - sherpa-onnx `create()`/`process()` return `Option`.
  - Diarization speaker ids are not contiguous, so remap them.
  - whisper-rs timestamps are centiseconds, and `carry_initial_prompt` is not exposed. It isn't needed. Clips are ≤ 30 s, which fits in one Whisper window, so the initial prompt covers the whole clip.
  - reqwest 0.13's TLS feature is named `rustls`.
  - symphonia 0.6 uses `TrackType::Audio`, `codec_params.audio()` and `make_audio_decoder`.
  - In rubato 5, `Fft::<f32>::new(from, to, 1024, 1, FixedSync::Input)` is followed by `process_all(&InterleavedSlice, len, None)`.
  - httpmock 0.8 has `mock.assert()` (exactly once) and `mock.assert_calls(n)`.

---

## File structure

```
core/
  Cargo.toml                          # workspace
  annotator-core/
    Cargo.toml
    src/lib.rs                        # module list, re-exports Error/Result
    src/error.rs                      # Error enum, Result alias
    src/config.rs                     # default models, threads, diarization constants
    src/transcript.rs                 # Segment/Transcript, JSON + Markdown
    src/filters.rs                    # normalize_words, is_hallucination, word_containment
    src/audio.rs                      # decode (symphonia), resample (rubato), load_16k, slice, wav bytes
    src/models.rs                     # pinned registry, ModelStore (download/resume/verify)
    src/vad.rs                        # Speech, VoiceDetector/StreamingVad traits, Silero impls
    src/diarize.rs                    # Turn, Diarizer trait, remap/merge, SherpaDiarizer
    src/turns.rs                      # Clip, ClipConfig, build_clips
    src/dual.rs                       # remove_echo, merge
    src/asr/mod.rs                    # Lang, AsrOptions, AsrEngine trait
    src/asr/whisper.rs                # WhisperEngine
    src/asr/openrouter.rs             # OpenRouterEngine (allowlist, retries)
    src/pipeline.rs                   # run(): single + dual track, parallel transcription, cancel, events
    src/live.rs                       # LiveSession
    tests/fixtures/                   # FLEURS-derived test audio (CC-BY-4.0) + fixtures.json + ATTRIBUTION.txt
    tests/real_models.rs              # #[ignore] integration tests with small real models
  annotator-cli/
    Cargo.toml
    src/main.rs                       # `transcribe`, `live`, `models`
eval/meeting_eval/
  fixtures.py                         # writes core test fixtures (new)
  engines.py                          # + OpenRouterEngine (modify)
  candidates.py                       # + cloud candidates (modify)
  run.py                              # + dotenv, openrouter engine factory, skip without key (modify)
  report.py                           # exclude cloud from tier decisions (modify)
  parity.py                           # Rust CLI vs harness comparison (new)
```

---

### Task 1: Workspace scaffold, errors, config

**Files:**
- Create: `core/Cargo.toml`, `core/annotator-core/Cargo.toml`, `core/annotator-core/src/lib.rs`, `core/annotator-core/src/error.rs`, `core/annotator-core/src/config.rs`
- Modify: `.gitignore`

- [ ] **Step 1: Create the workspace files**

`core/Cargo.toml`:
```toml
[workspace]
members = ["annotator-core"]
resolver = "3"

[workspace.package]
version = "0.1.0"
edition = "2024"
```

`core/annotator-core/Cargo.toml`:
```toml
[package]
name = "annotator-core"
version.workspace = true
edition.workspace = true

[dependencies]
sherpa-onnx = "1.13"
symphonia = { version = "0.6", default-features = false, features = ["wav", "pcm", "mp3", "aac", "isomp4", "flac", "ogg", "vorbis", "alac"] }
rubato = "5"
reqwest = { version = "0.13", default-features = false, features = ["blocking", "json", "rustls"] }
serde = { version = "1", features = ["derive"] }
serde_json = "1"
base64 = "0.22"
sha2 = "0.10"
thiserror = "2"
dirs = "6"

[target.'cfg(target_os = "macos")'.dependencies]
whisper-rs = { version = "0.16", features = ["metal"] }

[target.'cfg(not(target_os = "macos"))'.dependencies]
whisper-rs = "0.16"

[dev-dependencies]
httpmock = "0.8"
tempfile = "3"
```

`core/annotator-core/src/lib.rs`:
```rust
pub mod config;
pub mod error;

pub use error::{Error, Result};
```

`core/annotator-core/src/error.rs`:
```rust
#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("audio: {0}")]
    Audio(String),
    #[error("model: {0}")]
    Model(String),
    #[error("asr: {0}")]
    Asr(String),
    #[error("vad: {0}")]
    Vad(String),
    #[error("diarization: {0}")]
    Diarization(String),
    #[error("openrouter: {0}")]
    OpenRouter(String),
    #[error("cancelled")]
    Cancelled,
    #[error(transparent)]
    Io(#[from] std::io::Error),
}

pub type Result<T> = std::result::Result<T, Error>;
```

Append to the repo-root `.gitignore`:
```
core/target/
```

- [ ] **Step 2: Write the failing test for config**

`core/annotator-core/src/config.rs`:
```rust
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn threads_are_positive_and_final_model_matches_platform() {
        assert!(default_threads() >= 1);
        let expected = if is_apple_silicon() { FINAL_MODEL_APPLE_SILICON } else { FINAL_MODEL_OTHER };
        assert_eq!(default_final_model(), expected);
    }
}
```

- [ ] **Step 3: Run it to verify it fails**

Run: `cd core && cargo test -p annotator-core config`
Expected: compile error, `cannot find function default_threads` (and the constants).

- [ ] **Step 4: Implement config**

Prepend to `core/annotator-core/src/config.rs` (above the test module):
```rust
//! Provisional defaults from `eval/results/REPORT.md`; every value is overridable by callers.

pub const FINAL_MODEL_APPLE_SILICON: &str = "whisper-large-v3-q5_0";
pub const FINAL_MODEL_OTHER: &str = "whisper-large-v3-turbo-q5_0";
pub const LIVE_MODEL: &str = "whisper-large-v3-turbo-q8_0";
/// sherpa-onnx FastClustering threshold used when the speaker count is unknown (higher = fewer speakers).
pub const DIAR_THRESHOLD: f32 = 0.9;
/// Speakers with less total speech than this are merged into a neighbouring speaker.
pub const MIN_CLUSTER_SECONDS: f64 = 5.0;

pub fn is_apple_silicon() -> bool {
    cfg!(all(target_os = "macos", target_arch = "aarch64"))
}

pub fn default_final_model() -> &'static str {
    if is_apple_silicon() { FINAL_MODEL_APPLE_SILICON } else { FINAL_MODEL_OTHER }
}

/// Performance cores on Apple Silicon (efficiency cores slow inference down), else half the logical cores.
pub fn default_threads() -> usize {
    if is_apple_silicon() {
        if let Ok(out) = std::process::Command::new("sysctl").args(["-n", "hw.perflevel0.physicalcpu"]).output() {
            if let Ok(n) = String::from_utf8_lossy(&out.stdout).trim().parse::<usize>() {
                if n > 0 {
                    return n;
                }
            }
        }
    }
    let logical = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(2);
    (logical / 2).max(1)
}
```

- [ ] **Step 5: Run it to verify it passes**

Run: `cd core && cargo test -p annotator-core config`
Expected: `test config::tests::threads_are_positive_and_final_model_matches_platform ... ok`. The first run takes about 1.5 min.

- [ ] **Step 6: Commit**

```bash
git add .gitignore core/Cargo.toml core/Cargo.lock core/annotator-core
git commit -m "feat(core): scaffold Rust workspace with errors and config"
```

---

### Task 2: Transcript model and export

**Files:**
- Create: `core/annotator-core/src/transcript.rs`
- Modify: `core/annotator-core/src/lib.rs` (add `pub mod transcript;`)

- [ ] **Step 1: Write the failing tests**

`core/annotator-core/src/transcript.rs`:
```rust
#[cfg(test)]
mod tests {
    use super::*;

    fn seg(speaker: &str, start: f64, end: f64, text: &str) -> Segment {
        Segment { speaker: speaker.into(), start, end, text: text.into() }
    }

    fn transcript(segments: Vec<Segment>) -> Transcript {
        Transcript {
            version: SCHEMA_VERSION,
            audio: AudioInfo { inputs: vec!["m.wav".into()], duration_s: 10.0 },
            engine: EngineInfo { asr: "local:x".into(), diarizer: "sherpa:y".into() },
            segments,
        }
    }

    #[test]
    fn timestamps() {
        assert_eq!(format_timestamp(0.0), "00:00");
        assert_eq!(format_timestamp(61.9), "01:01");
        assert_eq!(format_timestamp(3725.0), "1:02:05");
    }

    #[test]
    fn markdown_groups_consecutive_speakers() {
        let t = transcript(vec![
            seg("Saya", 0.0, 1.0, "Halo."),
            seg("Saya", 1.0, 2.0, " Apa kabar?"),
            seg("spk0", 2.5, 4.0, "Baik."),
        ]);
        assert_eq!(t.to_markdown(), "**Saya** [00:00]\n\nHalo. Apa kabar?\n\n**spk0** [00:02]\n\nBaik.\n");
    }

    #[test]
    fn json_has_schema_fields_and_roundtrips() {
        let t = transcript(vec![seg("spk0", 1.2, 5.8, "halo")]);
        let v: serde_json::Value = serde_json::from_str(&t.to_json()).unwrap();
        assert_eq!(v["version"], 1);
        assert_eq!(v["segments"][0]["speaker"], "spk0");
        assert_eq!(v["engine"]["asr"], "local:x");
        let back: Transcript = serde_json::from_str(&t.to_json()).unwrap();
        assert_eq!(back, t);
    }
}
```
Add `pub mod transcript;` to `lib.rs`.

- [ ] **Step 2: Run to verify failure**

Run: `cd core && cargo test -p annotator-core transcript`
Expected: compile errors, e.g. `cannot find type Segment`.

- [ ] **Step 3: Implement**

Prepend to `core/annotator-core/src/transcript.rs`:
```rust
use serde::{Deserialize, Serialize};

pub const SCHEMA_VERSION: u32 = 1;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Segment {
    pub speaker: String,
    pub start: f64,
    pub end: f64,
    pub text: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AudioInfo {
    pub inputs: Vec<String>,
    pub duration_s: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct EngineInfo {
    pub asr: String,
    pub diarizer: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Transcript {
    pub version: u32,
    pub audio: AudioInfo,
    pub engine: EngineInfo,
    pub segments: Vec<Segment>,
}

impl Transcript {
    pub fn to_json(&self) -> String {
        serde_json::to_string_pretty(self).expect("transcript is always serializable")
    }

    /// Consecutive segments of the same speaker are grouped under one heading.
    pub fn to_markdown(&self) -> String {
        let mut out = String::new();
        let mut current: Option<&str> = None;
        for seg in &self.segments {
            if current != Some(seg.speaker.as_str()) {
                if current.is_some() {
                    out.push_str("\n\n");
                }
                out.push_str(&format!("**{}** [{}]\n\n", seg.speaker, format_timestamp(seg.start)));
                current = Some(seg.speaker.as_str());
            } else {
                out.push(' ');
            }
            out.push_str(seg.text.trim());
        }
        if !out.is_empty() {
            out.push('\n');
        }
        out
    }
}

pub fn format_timestamp(seconds: f64) -> String {
    let total = seconds.max(0.0) as u64;
    let (h, m, s) = (total / 3600, (total % 3600) / 60, total % 60);
    if h > 0 { format!("{h}:{m:02}:{s:02}") } else { format!("{m:02}:{s:02}") }
}
```

- [ ] **Step 4: Run to verify pass**

Run: `cd core && cargo test -p annotator-core transcript`
Expected: 3 passed.

- [ ] **Step 5: Commit**

```bash
git add core/annotator-core/src
git commit -m "feat(core): add transcript model with JSON and Markdown export"
```

---

### Task 3: Text filters

**Files:**
- Create: `core/annotator-core/src/filters.rs`
- Modify: `core/annotator-core/src/lib.rs` (add `pub mod filters;`)

- [ ] **Step 1: Write the failing tests**

`core/annotator-core/src/filters.rs`:
```rust
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalize_keeps_reduplication_and_drops_apostrophes() {
        assert_eq!(normalize_words("Anak-anak, don't STOP!"), vec!["anak-anak", "dont", "stop"]);
        assert_eq!(normalize_words("a - b"), vec!["a", "b"]);
    }

    #[test]
    fn hallucinations_are_detected_only_as_whole_segments() {
        assert!(is_hallucination("Terima kasih telah menonton!"));
        assert!(is_hallucination("Subtitle by: XYZ"));
        assert!(is_hallucination("   ...  "));
        assert!(is_hallucination(""));
        assert!(!is_hallucination("Terima kasih."));
        assert!(!is_hallucination("thanks for watching the demo today"));
    }

    #[test]
    fn containment_counts_repeated_words_once_per_match() {
        assert_eq!(word_containment("halo apa kabar", "apa kabar halo semua"), 1.0);
        assert_eq!(word_containment("halo halo", "halo"), 0.5);
        assert_eq!(word_containment("", "x"), 0.0);
    }
}
```
Add `pub mod filters;` to `lib.rs`.

- [ ] **Step 2: Run to verify failure**

Run: `cd core && cargo test -p annotator-core filters`
Expected: compile errors (functions missing).

- [ ] **Step 3: Implement**

Prepend to `core/annotator-core/src/filters.rs`:
```rust
use std::collections::HashMap;

/// Lowercase and split into words; punctuation becomes a separator, apostrophes are deleted
/// ("don't" = "dont"), and word-internal hyphens are kept (Indonesian reduplication).
pub fn normalize_words(text: &str) -> Vec<String> {
    let mut cleaned = String::with_capacity(text.len());
    for c in text.to_lowercase().chars() {
        if c.is_alphanumeric() || c == '-' {
            cleaned.push(c);
        } else if !matches!(c, '\'' | '’' | 'ʼ' | '`') {
            cleaned.push(' ');
        }
    }
    cleaned
        .split_whitespace()
        .map(|w| w.trim_matches('-'))
        .filter(|w| !w.is_empty())
        .map(str::to_owned)
        .collect()
}

const HALLUCINATIONS: &[&str] = &[
    "terima kasih telah menonton",
    "terima kasih sudah menonton",
    "terima kasih telah menyaksikan",
    "jangan lupa like dan subscribe",
    "sampai jumpa di video berikutnya",
    "thanks for watching",
    "thank you for watching",
    "please subscribe",
    "subscribe to my channel",
];
const HALLUCINATION_PREFIXES: &[&str] = &["subtitle by", "subtitles by", "subtitle oleh", "transcribed by", "captions by"];

/// True for empty output or a segment that consists only of a known Whisper hallucination.
pub fn is_hallucination(text: &str) -> bool {
    let joined = normalize_words(text).join(" ");
    joined.is_empty()
        || HALLUCINATIONS.contains(&joined.as_str())
        || HALLUCINATION_PREFIXES.iter().any(|p| joined.starts_with(p))
}

/// Share of `a`'s words that also occur in `b` (multiset containment); 0.0 when `a` is empty.
pub fn word_containment(a: &str, b: &str) -> f64 {
    let a = normalize_words(a);
    if a.is_empty() {
        return 0.0;
    }
    let mut pool: HashMap<String, usize> = HashMap::new();
    for w in normalize_words(b) {
        *pool.entry(w).or_default() += 1;
    }
    let mut hits = 0usize;
    for w in &a {
        if let Some(n) = pool.get_mut(w) {
            if *n > 0 {
                *n -= 1;
                hits += 1;
            }
        }
    }
    hits as f64 / a.len() as f64
}
```

- [ ] **Step 4: Run to verify pass**

Run: `cd core && cargo test -p annotator-core filters`
Expected: 3 passed.

- [ ] **Step 5: Commit**

```bash
git add core/annotator-core/src
git commit -m "feat(core): add text normalization, hallucination filter and word containment"
```

---

### Task 4: Audio decode, resample, slicing, WAV bytes

**Files:**
- Create: `core/annotator-core/src/audio.rs`
- Modify: `core/annotator-core/src/lib.rs` (add `pub mod audio;`)

- [ ] **Step 1: Write the failing tests**

`core/annotator-core/src/audio.rs`:
```rust
#[cfg(test)]
mod tests {
    use super::*;

    fn sine(rate: u32, seconds: f64) -> Vec<f32> {
        let n = (rate as f64 * seconds) as usize;
        (0..n).map(|i| (0.5 * (2.0 * std::f64::consts::PI * 220.0 * i as f64 / rate as f64).sin()) as f32).collect()
    }

    #[test]
    fn wav_bytes_roundtrip_through_decoder() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.wav");
        let pcm = sine(SAMPLE_RATE, 1.0);
        std::fs::write(&path, wav_bytes(&pcm, SAMPLE_RATE)).unwrap();
        let (decoded, rate) = decode_mono(&path).unwrap();
        assert_eq!(rate, SAMPLE_RATE);
        assert_eq!(decoded.len(), pcm.len());
        assert!((decoded[100] - pcm[100]).abs() < 1e-3);
    }

    #[test]
    fn load_16k_resamples_other_rates() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("b.wav");
        std::fs::write(&path, wav_bytes(&sine(44_100, 1.0), 44_100)).unwrap();
        let pcm = load_16k(&path).unwrap();
        assert!((pcm.len() as i64 - 16_000).abs() <= 1, "len {}", pcm.len());
    }

    #[test]
    fn missing_file_is_an_audio_error_naming_the_path() {
        let err = load_16k(std::path::Path::new("/nope/missing.wav")).unwrap_err();
        assert!(matches!(err, Error::Audio(ref m) if m.contains("missing.wav")), "{err}");
    }

    #[test]
    fn slice_clamps_to_bounds() {
        let pcm = vec![0.0f32; 32_000];
        assert_eq!(slice(&pcm, 0.5, 1.0).len(), 8_000);
        assert_eq!(slice(&pcm, -1.0, 5.0).len(), 32_000);
        assert_eq!(slice(&pcm, 3.0, 4.0).len(), 0);
        assert_eq!(seconds(8_000), 0.5);
    }

    #[test]
    fn wav_header_is_44_bytes() {
        let bytes = wav_bytes_16k(&[0.0; 10]);
        assert_eq!(bytes.len(), 44 + 20);
        assert_eq!(&bytes[0..4], b"RIFF");
        assert_eq!(&bytes[8..12], b"WAVE");
    }
}
```
Add `pub mod audio;` to `lib.rs`.

- [ ] **Step 2: Run to verify failure**

Run: `cd core && cargo test -p annotator-core audio`
Expected: compile errors (functions missing).

- [ ] **Step 3: Implement**

Prepend to `core/annotator-core/src/audio.rs`:
```rust
use std::fs::File;
use std::path::Path;

use rubato::audioadapter_buffers::direct::InterleavedSlice;
use rubato::{Fft, FixedSync, Resampler};
use symphonia::core::codecs::audio::AudioDecoderOptions;
use symphonia::core::errors::Error as SymError;
use symphonia::core::formats::probe::Hint;
use symphonia::core::formats::{FormatOptions, TrackType};
use symphonia::core::io::MediaSourceStream;
use symphonia::core::meta::MetadataOptions;

use crate::{Error, Result};

pub const SAMPLE_RATE: u32 = 16_000;

fn audio_err(path: &Path, e: impl std::fmt::Display) -> Error {
    Error::Audio(format!("{}: {e}", path.display()))
}

/// Decode WAV/MP3/M4A/FLAC/OGG to mono f32 at the file's native sample rate.
pub fn decode_mono(path: &Path) -> Result<(Vec<f32>, u32)> {
    let file = File::open(path).map_err(|e| audio_err(path, e))?;
    let mss = MediaSourceStream::new(Box::new(file), Default::default());
    let mut hint = Hint::new();
    if let Some(ext) = path.extension().and_then(|e| e.to_str()) {
        hint.with_extension(ext);
    }
    let mut format = symphonia::default::get_probe()
        .probe(&hint, mss, FormatOptions::default(), MetadataOptions::default())
        .map_err(|e| audio_err(path, e))?;
    let track = format.default_track(TrackType::Audio).ok_or_else(|| audio_err(path, "no audio track"))?;
    let track_id = track.id;
    let params = track
        .codec_params
        .as_ref()
        .ok_or_else(|| audio_err(path, "no codec parameters"))?
        .audio()
        .ok_or_else(|| audio_err(path, "not an audio track"))?;
    let mut decoder = symphonia::default::get_codecs()
        .make_audio_decoder(params, &AudioDecoderOptions::default())
        .map_err(|e| audio_err(path, e))?;

    let mut mono = Vec::new();
    let mut rate = 0u32;
    let mut interleaved: Vec<f32> = Vec::new();
    while let Some(packet) = format.next_packet().map_err(|e| audio_err(path, e))? {
        if packet.track_id != track_id {
            continue;
        }
        let buf = match decoder.decode(&packet) {
            Ok(b) => b,
            Err(SymError::DecodeError(_)) => continue, // skip a corrupt packet
            Err(e) => return Err(audio_err(path, e)),
        };
        rate = buf.spec().rate();
        let channels = buf.spec().channels().count();
        buf.copy_to_vec_interleaved(&mut interleaved); // resizes and overwrites
        mono.extend(interleaved.chunks_exact(channels).map(|f| f.iter().sum::<f32>() / channels as f32));
    }
    if rate == 0 {
        return Err(audio_err(path, "no audio decoded"));
    }
    Ok((mono, rate))
}

pub fn resample(input: &[f32], from: u32, to: u32) -> Result<Vec<f32>> {
    if from == to {
        return Ok(input.to_vec());
    }
    let err = |e: &dyn std::fmt::Display| Error::Audio(format!("resample {from}->{to} Hz: {e}"));
    let mut resampler = Fft::<f32>::new(from as usize, to as usize, 1024, 1, FixedSync::Input).map_err(|e| err(&e))?;
    let adapter = InterleavedSlice::new(input, 1, input.len()).map_err(|e| err(&e))?;
    let out = resampler.process_all(&adapter, input.len(), None).map_err(|e| err(&e))?;
    Ok(out.take_data())
}

/// Decode and resample to 16 kHz mono.
pub fn load_16k(path: &Path) -> Result<Vec<f32>> {
    let (pcm, rate) = decode_mono(path)?;
    resample(&pcm, rate, SAMPLE_RATE)
}

pub fn seconds(samples: usize) -> f64 {
    samples as f64 / SAMPLE_RATE as f64
}

/// Samples between `start` and `end` seconds, clamped to the buffer.
pub fn slice(pcm: &[f32], start: f64, end: f64) -> &[f32] {
    let b = ((end.max(0.0) * SAMPLE_RATE as f64) as usize).min(pcm.len());
    let a = ((start.max(0.0) * SAMPLE_RATE as f64) as usize).min(b);
    &pcm[a..b]
}

/// 16-bit PCM mono WAV bytes.
pub fn wav_bytes(pcm: &[f32], rate: u32) -> Vec<u8> {
    let data_len = (pcm.len() * 2) as u32;
    let mut out = Vec::with_capacity(44 + data_len as usize);
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&(36 + data_len).to_le_bytes());
    out.extend_from_slice(b"WAVEfmt ");
    out.extend_from_slice(&16u32.to_le_bytes()); // fmt chunk size
    out.extend_from_slice(&1u16.to_le_bytes()); // PCM
    out.extend_from_slice(&1u16.to_le_bytes()); // mono
    out.extend_from_slice(&rate.to_le_bytes());
    out.extend_from_slice(&(rate * 2).to_le_bytes()); // byte rate
    out.extend_from_slice(&2u16.to_le_bytes()); // block align
    out.extend_from_slice(&16u16.to_le_bytes()); // bits per sample
    out.extend_from_slice(b"data");
    out.extend_from_slice(&data_len.to_le_bytes());
    for s in pcm {
        out.extend_from_slice(&((s.clamp(-1.0, 1.0) * 32767.0) as i16).to_le_bytes());
    }
    out
}

pub fn wav_bytes_16k(pcm: &[f32]) -> Vec<u8> {
    wav_bytes(pcm, SAMPLE_RATE)
}
```

- [ ] **Step 4: Run to verify pass**

Run: `cd core && cargo test -p annotator-core audio`
Expected: 5 passed.

- [ ] **Step 5: Commit**

```bash
git add core/annotator-core/src
git commit -m "feat(core): add audio decoding, resampling and WAV encoding"
```

---

### Task 5: Model registry and verified downloads

**Files:**
- Create: `core/annotator-core/src/models.rs`
- Modify: `core/annotator-core/src/lib.rs` (add `pub mod models;`)

- [ ] **Step 1: Write the failing tests**

`core/annotator-core/src/models.rs`:
```rust
#[cfg(test)]
mod tests {
    use super::*;
    use httpmock::prelude::*;

    fn leak(s: String) -> &'static str {
        Box::leak(s.into_boxed_str())
    }

    fn sha(bytes: &[u8]) -> String {
        format!("{:x}", Sha256::digest(bytes))
    }

    fn file(server: &MockServer, sha256: String) -> ModelFile {
        ModelFile { key: "test", file: "m.bin", url: leak(server.url("/m.bin")), sha256: leak(sha256) }
    }

    #[test]
    fn downloads_verifies_and_skips_second_download() {
        let server = MockServer::start();
        let m = server.mock(|when, then| {
            when.method(GET).path("/m.bin");
            then.status(200).body("hello world");
        });
        let dir = tempfile::tempdir().unwrap();
        let store = ModelStore::new(dir.path()).unwrap().with_attempts(1);
        let mf = file(&server, sha(b"hello world"));
        let p = store.ensure(&mf).unwrap();
        assert_eq!(std::fs::read(&p).unwrap(), b"hello world");
        store.ensure(&mf).unwrap();
        m.assert(); // exactly one request
    }

    #[test]
    fn checksum_mismatch_fails_and_removes_file() {
        let server = MockServer::start();
        server.mock(|when, then| {
            when.method(GET).path("/m.bin");
            then.status(200).body("tampered");
        });
        let dir = tempfile::tempdir().unwrap();
        let store = ModelStore::new(dir.path()).unwrap().with_attempts(1);
        let err = store.ensure(&file(&server, "0".repeat(64))).unwrap_err();
        assert!(matches!(err, Error::Model(ref m) if m.contains("does not match")), "{err}");
        assert!(!dir.path().join("m.bin").exists());
    }

    #[test]
    fn resumes_partial_download_with_range_request() {
        let server = MockServer::start();
        let m = server.mock(|when, then| {
            when.method(GET).path("/m.bin").header("range", "bytes=3-");
            then.status(206).body("lo world");
        });
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("m.bin.part"), b"hel").unwrap();
        let store = ModelStore::new(dir.path()).unwrap().with_attempts(1);
        let p = store.ensure(&file(&server, sha(b"hello world"))).unwrap();
        assert_eq!(std::fs::read(p).unwrap(), b"hello world");
        m.assert();
    }

    #[test]
    fn unknown_key_is_an_error_and_registry_is_consistent() {
        assert!(matches!(ModelStore::find("nope"), Err(Error::Model(_))));
        for m in MODELS {
            assert_eq!(m.sha256.len(), 64, "{}", m.key);
            assert!(ModelStore::find(m.key).is_ok());
        }
    }
}
```
Add `pub mod models;` to `lib.rs`.

- [ ] **Step 2: Run to verify failure**

Run: `cd core && cargo test -p annotator-core models`
Expected: compile errors (`ModelStore` missing).

- [ ] **Step 3: Implement**

Prepend to `core/annotator-core/src/models.rs`:
```rust
use std::fs::{self, File, OpenOptions};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::time::Duration;

use reqwest::StatusCode;
use sha2::{Digest, Sha256};

use crate::{Error, Result};

pub struct ModelFile {
    pub key: &'static str,
    pub file: &'static str,
    pub url: &'static str,
    pub sha256: &'static str,
}

/// Pinned model files (URLs at fixed revisions; sha256 from eval/models.lock.json or the Hugging Face API).
pub const MODELS: &[ModelFile] = &[
    ModelFile {
        key: "whisper-large-v3-q5_0",
        file: "ggml-large-v3-q5_0.bin",
        url: "https://huggingface.co/ggerganov/whisper.cpp/resolve/5359861c739e955e79d9a303bcbc70fb988958b1/ggml-large-v3-q5_0.bin",
        sha256: "d75795ecff3f83b5faa89d1900604ad8c780abd5739fae406de19f23ecd98ad1",
    },
    ModelFile {
        key: "whisper-large-v3-turbo-q5_0",
        file: "ggml-large-v3-turbo-q5_0.bin",
        url: "https://huggingface.co/ggerganov/whisper.cpp/resolve/5359861c739e955e79d9a303bcbc70fb988958b1/ggml-large-v3-turbo-q5_0.bin",
        sha256: "394221709cd5ad1f40c46e6031ca61bce88931e6e088c188294c6d5a55ffa7e2",
    },
    ModelFile {
        key: "whisper-large-v3-turbo-q8_0",
        file: "ggml-large-v3-turbo-q8_0.bin",
        url: "https://huggingface.co/ggerganov/whisper.cpp/resolve/5359861c739e955e79d9a303bcbc70fb988958b1/ggml-large-v3-turbo-q8_0.bin",
        sha256: "317eb69c11673c9de1e1f0d459b253999804ec71ac4c23c17ecf5fbe24e259a1",
    },
    ModelFile {
        key: "whisper-tiny-q5_1",
        file: "ggml-tiny-q5_1.bin",
        url: "https://huggingface.co/ggerganov/whisper.cpp/resolve/5359861c739e955e79d9a303bcbc70fb988958b1/ggml-tiny-q5_1.bin",
        sha256: "818710568da3ca15689e31a743197b520007872ff9576237bda97bd1b469c3d7",
    },
    ModelFile {
        key: "silero-vad",
        file: "silero_vad.onnx",
        url: "https://github.com/k2-fsa/sherpa-onnx/releases/download/asr-models/silero_vad.onnx",
        sha256: "9e2449e1087496d8d4caba907f23e0bd3f78d91fa552479bb9c23ac09cbb1fd6",
    },
    ModelFile {
        key: "pyannote-seg-3.0",
        file: "pyannote-segmentation-3.0.onnx",
        url: "https://huggingface.co/csukuangfj/sherpa-onnx-pyannote-segmentation-3-0/resolve/9403a6902bb58e3d5ae8c7e77c3422de279db2e0/model.onnx",
        sha256: "220ad67ca923bef2fa91f2390c786097bf305bceb5e261d4af67b38e938e1079",
    },
    ModelFile {
        key: "campplus-zh-en",
        file: "3dspeaker_speech_campplus_sv_zh_en_16k-common_advanced.onnx",
        url: "https://github.com/k2-fsa/sherpa-onnx/releases/download/speaker-recongition-models/3dspeaker_speech_campplus_sv_zh_en_16k-common_advanced.onnx",
        sha256: "aa3cfc16963a10586a9393f5035d6d6b57e98d358b347f80c2a30bf4f00ceba2",
    },
];

pub struct ModelStore {
    dir: PathBuf,
    client: reqwest::blocking::Client,
    attempts: u32,
}

impl ModelStore {
    pub fn new(dir: impl Into<PathBuf>) -> Result<Self> {
        let client = reqwest::blocking::Client::builder()
            .connect_timeout(Duration::from_secs(30))
            .timeout(None::<Duration>) // model files are large; failures are retried and resumed
            .build()
            .map_err(|e| Error::Model(e.to_string()))?;
        Ok(Self { dir: dir.into(), client, attempts: 5 })
    }

    pub fn with_attempts(mut self, attempts: u32) -> Self {
        self.attempts = attempts.max(1);
        self
    }

    /// `ANNOTATOR_MODELS_DIR`, else `<user data dir>/meeting-annotator/models`.
    pub fn default_dir() -> PathBuf {
        std::env::var_os("ANNOTATOR_MODELS_DIR").map(PathBuf::from).unwrap_or_else(|| {
            dirs::data_dir().unwrap_or_else(std::env::temp_dir).join("meeting-annotator").join("models")
        })
    }

    pub fn find(key: &str) -> Result<&'static ModelFile> {
        MODELS.iter().find(|m| m.key == key).ok_or_else(|| {
            let known: Vec<&str> = MODELS.iter().map(|m| m.key).collect();
            Error::Model(format!("unknown model '{key}' (known: {})", known.join(", ")))
        })
    }

    /// Path to a verified model file, downloading it first if needed.
    pub fn path(&self, key: &str) -> Result<PathBuf> {
        self.ensure(Self::find(key)?)
    }

    pub fn ensure(&self, m: &ModelFile) -> Result<PathBuf> {
        let dest = self.dir.join(m.file);
        let marker = self.dir.join(format!("{}.verified", m.file));
        if dest.exists() && fs::read_to_string(&marker).ok().as_deref() == Some(m.sha256) {
            return Ok(dest);
        }
        fs::create_dir_all(&self.dir)?;
        if !dest.exists() {
            eprintln!("downloading {} ...", m.file);
            self.download(m.url, &dest)?;
        }
        let digest = sha256_file(&dest)?;
        if digest != m.sha256 {
            fs::remove_file(&dest)?;
            return Err(Error::Model(format!("{}: sha256 {digest} does not match pinned {}", m.file, m.sha256)));
        }
        fs::write(&marker, m.sha256)?;
        Ok(dest)
    }

    fn download(&self, url: &str, dest: &Path) -> Result<()> {
        let part = dest.with_file_name(format!("{}.part", dest.file_name().and_then(|n| n.to_str()).unwrap_or("model")));
        let mut last = String::new();
        for attempt in 1..=self.attempts {
            match self.download_once(url, &part) {
                Ok(()) => {
                    fs::rename(&part, dest)?;
                    return Ok(());
                }
                Err(e) => {
                    last = e.to_string();
                    eprintln!("download attempt {attempt}/{} failed: {last}", self.attempts);
                }
            }
        }
        Err(Error::Model(format!("download failed after {} attempts: {url}: {last}", self.attempts)))
    }

    /// Resumes from an existing `.part` file with an HTTP Range request.
    fn download_once(&self, url: &str, part: &Path) -> Result<()> {
        let have = fs::metadata(part).map(|m| m.len()).unwrap_or(0);
        let mut request = self.client.get(url);
        if have > 0 {
            request = request.header(reqwest::header::RANGE, format!("bytes={have}-"));
        }
        let mut response = request.send().map_err(|e| Error::Model(e.to_string()))?;
        let status = response.status();
        if status == StatusCode::RANGE_NOT_SATISFIABLE {
            return Ok(()); // the .part file is already complete; the checksum decides
        }
        if !status.is_success() {
            return Err(Error::Model(format!("HTTP {status}")));
        }
        let mut file = if status == StatusCode::PARTIAL_CONTENT {
            OpenOptions::new().append(true).open(part)?
        } else {
            File::create(part)?
        };
        std::io::copy(&mut response, &mut file)?;
        file.flush()?;
        Ok(())
    }
}

pub fn sha256_file(path: &Path) -> Result<String> {
    let mut file = File::open(path)?;
    let mut hasher = Sha256::new();
    let mut buf = vec![0u8; 1 << 20];
    loop {
        let n = file.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Ok(format!("{:x}", hasher.finalize()))
}
```

- [ ] **Step 4: Run to verify pass**

Run: `cd core && cargo test -p annotator-core models`
Expected: 4 passed.

- [ ] **Step 5: Commit**

```bash
git add core/annotator-core/src
git commit -m "feat(core): add pinned model registry with resumable verified downloads"
```

---

### Task 6: Test fixtures from FLEURS

**Files:**
- Create: `eval/meeting_eval/fixtures.py`, `core/annotator-core/tests/fixtures/ATTRIBUTION.txt`
- Generated: `core/annotator-core/tests/fixtures/{two_speakers.wav,dual_mic.wav,dual_system.wav,fixtures.json}`

- [ ] **Step 1: Write the fixture script**

`eval/meeting_eval/fixtures.py`:
```python
"""Writes small speech fixtures for the Rust core's integration tests (FLEURS id_id test, CC-BY-4.0)."""
import json
from pathlib import Path

import numpy as np

from meeting_eval.audio import SR, load_audio, write_wav16k
from meeting_eval.datasets import _hf_fleurs, load_set
from meeting_eval.paths import DATA_DIR, EVAL_ROOT

OUT = EVAL_ROOT.parent / "core" / "annotator-core" / "tests" / "fixtures"


def genders() -> dict[str, str]:
    """FLEURS TSV columns: id, file, raw, normalized, chars, num_samples, gender."""
    out = {}
    for line in Path(_hf_fleurs("data/id_id/test.tsv")).read_text(encoding="utf-8").splitlines():
        cols = line.split("\t")
        if len(cols) >= 7:
            out[Path(cols[1]).stem] = cols[6].strip().upper()
    return out


def main() -> None:
    gender = genders()
    recs = load_set("fleurs-id", DATA_DIR).recordings

    def pick(g: str):
        return next(r for r in recs if gender.get(r.id) == g and 6.0 < r.segments[0].end < 12.0)

    a_rec, b_rec = pick("MALE"), pick("FEMALE")
    a, b = load_audio(a_rec.audio), load_audio(b_rec.audio)
    gap = np.zeros(SR, dtype=np.float32)
    OUT.mkdir(parents=True, exist_ok=True)
    write_wav16k(OUT / "two_speakers.wav", np.concatenate([gap, a, gap, b, gap]))
    # online meeting: the owner (A) talks on the mic, then the remote participant (B) on the system track
    write_wav16k(OUT / "dual_mic.wav", np.concatenate([gap, a, gap, np.zeros_like(b), gap]))
    write_wav16k(OUT / "dual_system.wav", np.concatenate([gap, np.zeros_like(a), gap, b, gap]))
    meta = {
        "source": "FLEURS id_id test split (CC-BY-4.0)",
        "speaker_a": {"id": a_rec.id, "start": 1.0, "end": 1.0 + len(a) / SR, "text": a_rec.reference_text()},
        "speaker_b": {"id": b_rec.id, "start": 2.0 + len(a) / SR, "end": 2.0 + (len(a) + len(b)) / SR,
                      "text": b_rec.reference_text()},
    }
    (OUT / "fixtures.json").write_text(json.dumps(meta, ensure_ascii=False, indent=1), encoding="utf-8")
    print(OUT)


if __name__ == "__main__":
    main()
```

- [ ] **Step 2: Generate the fixtures**

Run: `cd eval && uv run python -m meeting_eval.fixtures`
Expected: prints the fixtures path, which then contains 3 WAV files of about 20 to 25 s each and `fixtures.json`. Check with `cat ../core/annotator-core/tests/fixtures/fixtures.json`. If `StopIteration` is raised, print `set(genders().values())` to see the actual gender labels, then adjust `pick`'s labels to match.

- [ ] **Step 3: Add attribution**

`core/annotator-core/tests/fixtures/ATTRIBUTION.txt`:
```
The audio in this directory is derived from the FLEURS dataset (Google), id_id test split,
licensed under CC-BY-4.0: https://huggingface.co/datasets/google/fleurs
Generated by `eval/meeting_eval/fixtures.py`; see fixtures.json for the source utterance ids.
```

- [ ] **Step 4: Commit**

```bash
git add eval/meeting_eval/fixtures.py core/annotator-core/tests/fixtures
git commit -m "test(core): add FLEURS-derived speech fixtures"
```

---

### Task 7: Voice activity detection

**Files:**
- Create: `core/annotator-core/src/vad.rs`, `core/annotator-core/tests/real_models.rs`
- Modify: `core/annotator-core/src/lib.rs` (add `pub mod vad;`)

- [ ] **Step 1: Write the integration test (needs the Silero model; ignored by default)**

`core/annotator-core/tests/real_models.rs`:
```rust
//! Integration tests with small real models. Run with:
//! `cargo test --release -p annotator-core --test real_models -- --ignored`
//! Models download into `ModelStore::default_dir()` on first use (about 70 MB).

use std::path::PathBuf;

use annotator_core::audio;
use annotator_core::models::ModelStore;
use annotator_core::vad::{SileroVad, VoiceDetector};

fn fixture(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures").join(name)
}

fn store() -> ModelStore {
    ModelStore::new(ModelStore::default_dir()).unwrap()
}

#[test]
#[ignore]
fn vad_finds_both_utterances() {
    let pcm = audio::load_16k(&fixture("two_speakers.wav")).unwrap();
    let vad = SileroVad::new(&store().path("silero-vad").unwrap()).unwrap();
    let regions = vad.regions(&pcm).unwrap();
    let speech: f64 = regions.iter().map(|r| r.end - r.start).sum();
    assert!(speech > 8.0, "only {speech:.1} s of speech in {regions:?}");
    assert!(regions[0].start > 0.5 && regions[0].start < 2.0, "{regions:?}");
}
```

- [ ] **Step 2: Run to verify failure**

Run: `cd core && cargo test --release -p annotator-core --test real_models -- --ignored vad`
Expected: compile error (`vad` module missing).

- [ ] **Step 3: Implement**

`core/annotator-core/src/vad.rs`:
```rust
use std::path::{Path, PathBuf};

use sherpa_onnx::{SileroVadModelConfig, VadModelConfig, VoiceActivityDetector};

use crate::audio::SAMPLE_RATE;
use crate::{Error, Result};

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Speech {
    pub start: f64,
    pub end: f64,
}

/// A finished utterance from a streaming VAD: start time (s) and its samples.
pub type Utterance = (f64, Vec<f32>);

/// Speech regions of a whole recording.
pub trait VoiceDetector: Send + Sync {
    fn regions(&self, pcm: &[f32]) -> Result<Vec<Speech>>;
}

/// Utterance endpointing for live audio.
pub trait StreamingVad: Send {
    fn push(&mut self, pcm: &[f32]) -> Vec<Utterance>;
    fn flush(&mut self) -> Vec<Utterance>;
}

const WINDOW: usize = 512;

pub struct SileroStream {
    vad: VoiceActivityDetector,
    pending: Vec<f32>,
}

impl SileroStream {
    pub fn new(model: &Path, min_silence_s: f32, max_speech_s: f32) -> Result<Self> {
        let cfg = VadModelConfig {
            // SileroVadModelConfig::default() is all zeros, so every field is set explicitly.
            silero_vad: SileroVadModelConfig {
                model: Some(model.to_string_lossy().into_owned()),
                threshold: 0.5,
                min_silence_duration: min_silence_s,
                min_speech_duration: 0.25,
                window_size: WINDOW as _,
                max_speech_duration: max_speech_s,
            },
            sample_rate: SAMPLE_RATE as _,
            num_threads: 1,
            provider: Some("cpu".into()),
            debug: false,
            ..Default::default()
        };
        let vad = VoiceActivityDetector::create(&cfg, max_speech_s + 30.0)
            .ok_or_else(|| Error::Vad(format!("cannot load {}", model.display())))?;
        Ok(Self { vad, pending: Vec::new() })
    }

    fn drain(&mut self) -> Vec<Utterance> {
        let mut out = Vec::new();
        while let Some(seg) = self.vad.front() {
            out.push((seg.start() as f64 / SAMPLE_RATE as f64, seg.samples().to_vec()));
            self.vad.pop();
        }
        out
    }
}

impl StreamingVad for SileroStream {
    fn push(&mut self, pcm: &[f32]) -> Vec<Utterance> {
        self.pending.extend_from_slice(pcm);
        let full = self.pending.len() / WINDOW * WINDOW;
        for window in self.pending[..full].chunks(WINDOW) {
            self.vad.accept_waveform(window);
        }
        self.pending.drain(..full);
        self.drain()
    }

    fn flush(&mut self) -> Vec<Utterance> {
        if !self.pending.is_empty() {
            let rest = std::mem::take(&mut self.pending);
            self.vad.accept_waveform(&rest);
        }
        self.vad.flush();
        self.drain()
    }
}

/// Offline speech detection for a whole recording.
pub struct SileroVad {
    model: PathBuf,
}

impl SileroVad {
    pub fn new(model: &Path) -> Result<Self> {
        if !model.exists() {
            return Err(Error::Vad(format!("model not found: {}", model.display())));
        }
        Ok(Self { model: model.to_path_buf() })
    }
}

impl VoiceDetector for SileroVad {
    fn regions(&self, pcm: &[f32]) -> Result<Vec<Speech>> {
        let mut stream = SileroStream::new(&self.model, 0.25, 30.0)?;
        let mut utterances = Vec::new();
        for chunk in pcm.chunks(SAMPLE_RATE as usize * 10) {
            utterances.extend(stream.push(chunk));
        }
        utterances.extend(stream.flush());
        Ok(utterances
            .into_iter()
            .map(|(start, s)| Speech { start, end: start + s.len() as f64 / SAMPLE_RATE as f64 })
            .collect())
    }
}
```
Add `pub mod vad;` to `lib.rs`.

- [ ] **Step 4: Run to verify pass**

Run: `cd core && cargo test --release -p annotator-core --test real_models -- --ignored vad`
Expected: `vad_finds_both_utterances ... ok`. The first run downloads silero_vad.onnx.

- [ ] **Step 5: Commit**

```bash
git add core/annotator-core/src core/annotator-core/tests/real_models.rs
git commit -m "feat(core): add Silero VAD for offline regions and streaming endpointing"
```

---

### Task 8: Diarization

**Files:**
- Create: `core/annotator-core/src/diarize.rs`
- Modify: `core/annotator-core/src/lib.rs` (add `pub mod diarize;`), `core/annotator-core/tests/real_models.rs` (append test)

- [ ] **Step 1: Write the failing unit tests**

`core/annotator-core/src/diarize.rs`:
```rust
#[cfg(test)]
mod tests {
    use super::*;

    fn t(speaker: usize, start: f64, end: f64) -> Turn {
        Turn { speaker, start, end }
    }

    #[test]
    fn remap_orders_speakers_by_first_appearance() {
        let turns = remap_speakers(&[(24, 5.0, 6.0), (23, 0.0, 1.0), (24, 2.0, 3.0)]);
        assert_eq!(turns, vec![t(0, 0.0, 1.0), t(1, 2.0, 3.0), t(1, 5.0, 6.0)]);
    }

    #[test]
    fn small_speakers_merge_into_nearest_large_speaker() {
        let turns = vec![t(0, 0.0, 10.0), t(1, 10.5, 11.0), t(2, 20.0, 30.0)];
        assert_eq!(merge_small_speakers(&turns, 5.0), vec![t(0, 0.0, 10.0), t(0, 10.5, 11.0), t(1, 20.0, 30.0)]);
    }

    #[test]
    fn merge_is_a_no_op_without_large_speakers() {
        let turns = vec![t(0, 0.0, 1.0), t(1, 2.0, 3.0)];
        assert_eq!(merge_small_speakers(&turns, 5.0), turns);
    }
}
```
Add `pub mod diarize;` to `lib.rs`.

- [ ] **Step 2: Run to verify failure**

Run: `cd core && cargo test -p annotator-core diarize`
Expected: compile errors.

- [ ] **Step 3: Implement**

Prepend to `core/annotator-core/src/diarize.rs`:
```rust
use std::collections::HashMap;
use std::path::{Path, PathBuf};

use sherpa_onnx::{
    FastClusteringConfig, OfflineSpeakerDiarization, OfflineSpeakerDiarizationConfig,
    OfflineSpeakerSegmentationModelConfig, OfflineSpeakerSegmentationPyannoteModelConfig,
    SpeakerEmbeddingExtractorConfig,
};

use crate::{Error, Result};

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Turn {
    pub speaker: usize,
    pub start: f64,
    pub end: f64,
}

pub trait Diarizer: Send + Sync {
    /// Speaker turns in time order; `num_speakers` fixes the count when known.
    fn diarize(&self, pcm: &[f32], num_speakers: Option<usize>) -> Result<Vec<Turn>>;
    fn name(&self) -> String;
}

/// Renumber raw speaker ids to 0..n in order of first appearance.
pub fn remap_speakers(raw: &[(i32, f64, f64)]) -> Vec<Turn> {
    let mut sorted = raw.to_vec();
    sorted.sort_by(|a, b| a.1.total_cmp(&b.1));
    let mut ids: HashMap<i32, usize> = HashMap::new();
    sorted
        .iter()
        .map(|&(raw_id, start, end)| {
            let next = ids.len();
            Turn { speaker: *ids.entry(raw_id).or_insert(next), start, end }
        })
        .collect()
}

/// Give turns of speakers with less than `min_total_s` of speech to the speaker of the temporally
/// nearest turn of a large speaker, then renumber. Returned unchanged if no speaker is large.
pub fn merge_small_speakers(turns: &[Turn], min_total_s: f64) -> Vec<Turn> {
    let mut total: HashMap<usize, f64> = HashMap::new();
    for t in turns {
        *total.entry(t.speaker).or_default() += t.end - t.start;
    }
    let is_large = |t: &Turn| total[&t.speaker] >= min_total_s;
    let large: Vec<&Turn> = turns.iter().filter(|t| is_large(t)).collect();
    if large.is_empty() {
        return turns.to_vec();
    }
    let gap = |a: &Turn, b: &Turn| (a.start - b.end).max(b.start - a.end).max(0.0);
    let reassigned: Vec<(i32, f64, f64)> = turns
        .iter()
        .map(|t| {
            let speaker = if is_large(t) {
                t.speaker
            } else {
                large.iter().min_by(|a, b| gap(t, a).total_cmp(&gap(t, b))).map(|l| l.speaker).unwrap_or(t.speaker)
            };
            (speaker as i32, t.start, t.end)
        })
        .collect();
    remap_speakers(&reassigned)
}

/// pyannote segmentation-3.0 + speaker embeddings + FastClustering (sherpa-onnx).
pub struct SherpaDiarizer {
    segmentation: PathBuf,
    embedding: PathBuf,
    threads: i32,
    threshold: f32,
    min_cluster_s: f64,
}

impl SherpaDiarizer {
    pub fn new(segmentation: &Path, embedding: &Path, threads: usize, threshold: f32, min_cluster_s: f64) -> Self {
        Self {
            segmentation: segmentation.to_path_buf(),
            embedding: embedding.to_path_buf(),
            threads: threads as i32,
            threshold,
            min_cluster_s,
        }
    }

    fn build(&self, num_clusters: i32) -> Result<OfflineSpeakerDiarization> {
        let cfg = OfflineSpeakerDiarizationConfig {
            segmentation: OfflineSpeakerSegmentationModelConfig {
                pyannote: OfflineSpeakerSegmentationPyannoteModelConfig {
                    model: Some(self.segmentation.to_string_lossy().into_owned()),
                    ..Default::default()
                },
                num_threads: self.threads,
                ..Default::default()
            },
            embedding: SpeakerEmbeddingExtractorConfig {
                model: Some(self.embedding.to_string_lossy().into_owned()),
                num_threads: self.threads,
                ..Default::default()
            },
            clustering: FastClusteringConfig { num_clusters, threshold: self.threshold, ..Default::default() },
            min_duration_on: 0.3,
            min_duration_off: 0.5,
        };
        OfflineSpeakerDiarization::create(&cfg).ok_or_else(|| {
            Error::Diarization(format!(
                "cannot create diarizer (models: {}, {})",
                self.segmentation.display(),
                self.embedding.display()
            ))
        })
    }
}

impl Diarizer for SherpaDiarizer {
    fn diarize(&self, pcm: &[f32], num_speakers: Option<usize>) -> Result<Vec<Turn>> {
        let clusters = num_speakers.map(|n| n as i32).unwrap_or(-1);
        let result = self
            .build(clusters)?
            .process(pcm)
            .ok_or_else(|| Error::Diarization("processing failed".into()))?;
        let raw: Vec<(i32, f64, f64)> = result
            .sort_by_start_time()
            .into_iter()
            .map(|s| (s.speaker, s.start as f64, s.end as f64))
            .collect();
        let turns = remap_speakers(&raw);
        Ok(if num_speakers.is_some() { turns } else { merge_small_speakers(&turns, self.min_cluster_s) })
    }

    fn name(&self) -> String {
        format!("sherpa:pyannote-seg-3.0+campplus(threshold={})", self.threshold)
    }
}
```

- [ ] **Step 4: Run unit tests**

Run: `cd core && cargo test -p annotator-core diarize`
Expected: 3 passed.

- [ ] **Step 5: Add the real-model test**

Append to `core/annotator-core/tests/real_models.rs`:
```rust
use annotator_core::diarize::{Diarizer, SherpaDiarizer};

fn diarizer() -> SherpaDiarizer {
    let s = store();
    SherpaDiarizer::new(&s.path("pyannote-seg-3.0").unwrap(), &s.path("campplus-zh-en").unwrap(), 4, 0.9, 5.0)
}

#[test]
#[ignore]
fn diarizer_separates_two_speakers_when_count_is_given() {
    let pcm = audio::load_16k(&fixture("two_speakers.wav")).unwrap();
    let turns = diarizer().diarize(&pcm, Some(2)).unwrap();
    let speakers: std::collections::HashSet<usize> = turns.iter().map(|t| t.speaker).collect();
    assert_eq!(speakers.len(), 2, "{turns:?}");
    assert_eq!(turns[0].speaker, 0);
}
```
Run: `cd core && cargo test --release -p annotator-core --test real_models -- --ignored diarizer`
Expected: passes (downloads the segmentation and embedding models first).

- [ ] **Step 6: Commit**

```bash
git add core/annotator-core/src core/annotator-core/tests/real_models.rs
git commit -m "feat(core): add sherpa-onnx diarizer with speaker remapping and small-cluster merge"
```

---

### Task 9: Clip building

**Files:**
- Create: `core/annotator-core/src/turns.rs`
- Modify: `core/annotator-core/src/lib.rs` (add `pub mod turns;`)

- [ ] **Step 1: Write the failing tests**

`core/annotator-core/src/turns.rs`:
```rust
#[cfg(test)]
mod tests {
    use super::*;

    fn t(speaker: usize, start: f64, end: f64) -> Turn {
        Turn { speaker, start, end }
    }
    fn s(start: f64, end: f64) -> Speech {
        Speech { start, end }
    }
    fn no_pad() -> ClipConfig {
        ClipConfig { pad_s: 0.0, ..ClipConfig::default() }
    }
    fn spans(clips: &[Clip]) -> Vec<(usize, f64, f64)> {
        clips.iter().map(|c| (c.speaker, c.start, c.end)).collect()
    }

    #[test]
    fn merges_same_speaker_across_short_gaps_only() {
        let speech = [s(0.0, 10.0)];
        let clips = build_clips(&[t(0, 0.0, 2.0), t(0, 2.5, 4.0), t(1, 4.2, 6.0)], &speech, 10.0, &no_pad());
        assert_eq!(spans(&clips), vec![(0, 0.0, 4.0), (1, 4.2, 6.0)]);
        let clips = build_clips(&[t(0, 0.0, 2.0), t(1, 2.2, 3.0), t(0, 3.2, 5.0)], &speech, 10.0, &no_pad());
        assert_eq!(clips.len(), 3);
    }

    #[test]
    fn long_clips_split_at_the_longest_silence() {
        let speech = [s(0.0, 20.0), s(22.0, 45.0), s(45.5, 70.0)];
        let clips = build_clips(&[t(0, 0.0, 70.0)], &speech, 70.0, &no_pad());
        assert_eq!(spans(&clips), vec![(0, 0.0, 21.0), (0, 21.0, 45.25), (0, 45.25, 70.0)]);
    }

    #[test]
    fn long_clips_without_silence_split_at_max_length() {
        let clips = build_clips(&[t(0, 0.0, 65.0)], &[s(0.0, 65.0)], 65.0, &no_pad());
        assert_eq!(spans(&clips), vec![(0, 0.0, 30.0), (0, 30.0, 60.0), (0, 60.0, 65.0)]);
    }

    #[test]
    fn padding_is_clamped_to_the_recording() {
        let clips = build_clips(&[t(0, 0.1, 3.0)], &[s(0.1, 3.0)], 3.1, &ClipConfig::default());
        assert_eq!(spans(&clips), vec![(0, 0.0, 3.1)]);
    }

    #[test]
    fn clips_without_speech_are_dropped() {
        let clips = build_clips(&[t(0, 10.0, 11.0)], &[s(0.0, 5.0)], 20.0, &no_pad());
        assert!(clips.is_empty());
    }
}
```
Add `pub mod turns;` to `lib.rs`.

- [ ] **Step 2: Run to verify failure**

Run: `cd core && cargo test -p annotator-core turns`
Expected: compile errors.

- [ ] **Step 3: Implement**

Prepend to `core/annotator-core/src/turns.rs`:
```rust
use crate::diarize::Turn;
use crate::vad::Speech;

/// A span of audio from one speaker that is sent to ASR as one request.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Clip {
    pub speaker: usize,
    pub start: f64,
    pub end: f64,
}

#[derive(Debug, Clone, Copy)]
pub struct ClipConfig {
    pub merge_gap_s: f64,
    pub max_len_s: f64,
    pub pad_s: f64,
    pub min_speech_s: f64,
}

impl Default for ClipConfig {
    fn default() -> Self {
        Self { merge_gap_s: 1.0, max_len_s: 30.0, pad_s: 0.2, min_speech_s: 0.3 }
    }
}

/// Merge same-speaker turns separated by short gaps, split clips longer than `max_len_s`,
/// pad both sides and drop clips with too little VAD speech. `speech` must be sorted.
pub fn build_clips(turns: &[Turn], speech: &[Speech], total_s: f64, cfg: &ClipConfig) -> Vec<Clip> {
    let mut sorted = turns.to_vec();
    sorted.sort_by(|a, b| a.start.total_cmp(&b.start));
    let mut merged: Vec<Clip> = Vec::new();
    for t in sorted {
        match merged.last_mut() {
            Some(last) if last.speaker == t.speaker && t.start - last.end < cfg.merge_gap_s => {
                last.end = last.end.max(t.end);
            }
            _ => merged.push(Clip { speaker: t.speaker, start: t.start, end: t.end }),
        }
    }
    merged
        .into_iter()
        .flat_map(|c| split_long(c, speech, cfg.max_len_s))
        .map(|c| Clip { start: (c.start - cfg.pad_s).max(0.0), end: (c.end + cfg.pad_s).min(total_s), ..c })
        .filter(|c| speech_within(speech, c.start, c.end) >= cfg.min_speech_s)
        .collect()
}

/// Seconds of VAD speech inside `[start, end]`.
pub fn speech_within(speech: &[Speech], start: f64, end: f64) -> f64 {
    speech.iter().map(|s| (s.end.min(end) - s.start.max(start)).max(0.0)).sum()
}

/// Split at the middle of the longest silence inside the clip (at least 1 s from either edge),
/// or at `max_len` when there is none, until every piece is at most `max_len` long.
fn split_long(clip: Clip, speech: &[Speech], max_len: f64) -> Vec<Clip> {
    if clip.end - clip.start <= max_len {
        return vec![clip];
    }
    let inside: Vec<&Speech> = speech.iter().filter(|s| s.end > clip.start && s.start < clip.end).collect();
    let mut best: Option<(f64, f64)> = None; // (silence length, split point)
    for pair in inside.windows(2) {
        let (gap_start, gap_end) = (pair[0].end, pair[1].start);
        let point = (gap_start + gap_end) / 2.0;
        let length = gap_end - gap_start;
        if length > 0.0 && point > clip.start + 1.0 && point < clip.end - 1.0 && best.is_none_or(|(l, _)| length > l) {
            best = Some((length, point));
        }
    }
    let point = best.map(|(_, p)| p).unwrap_or(clip.start + max_len);
    let mut out = split_long(Clip { end: point, ..clip }, speech, max_len);
    out.extend(split_long(Clip { start: point, ..clip }, speech, max_len));
    out
}
```

- [ ] **Step 4: Run to verify pass**

Run: `cd core && cargo test -p annotator-core turns`
Expected: 5 passed.

- [ ] **Step 5: Commit**

```bash
git add core/annotator-core/src
git commit -m "feat(core): build per-speaker ASR clips from diarization turns"
```

---

### Task 10: Dual-track echo removal and merge

**Files:**
- Create: `core/annotator-core/src/dual.rs`
- Modify: `core/annotator-core/src/lib.rs` (add `pub mod dual;`)

- [ ] **Step 1: Write the failing tests**

`core/annotator-core/src/dual.rs`:
```rust
#[cfg(test)]
mod tests {
    use super::*;

    fn seg(speaker: &str, start: f64, end: f64, text: &str) -> Segment {
        Segment { speaker: speaker.into(), start, end, text: text.into() }
    }

    #[test]
    fn echoed_mic_speech_is_removed() {
        let system = vec![seg("spk0", 5.0, 9.0, "kita mulai rapat hari ini")];
        let mic = vec![seg("Saya", 5.2, 8.8, "kita mulai rapat hari ini"), seg("Saya", 10.0, 12.0, "oke setuju")];
        assert_eq!(remove_echo(mic, &system), vec![seg("Saya", 10.0, 12.0, "oke setuju")]);
    }

    #[test]
    fn overlapping_but_different_speech_is_kept() {
        let system = vec![seg("spk0", 5.0, 9.0, "kita mulai rapat hari ini")];
        let mic = vec![seg("Saya", 5.0, 9.0, "maaf saya potong sebentar")];
        assert_eq!(remove_echo(mic.clone(), &system), mic);
    }

    #[test]
    fn same_text_at_another_time_is_kept() {
        let system = vec![seg("spk0", 0.0, 2.0, "oke")];
        let mic = vec![seg("Saya", 10.0, 12.0, "oke")];
        assert_eq!(remove_echo(mic.clone(), &system), mic);
    }

    #[test]
    fn merge_sorts_by_start_time() {
        let merged = merge(vec![seg("Saya", 3.0, 4.0, "b")], vec![seg("spk0", 1.0, 2.0, "a")]);
        assert_eq!(merged.iter().map(|s| s.text.as_str()).collect::<Vec<_>>(), vec!["a", "b"]);
    }
}
```
Add `pub mod dual;` to `lib.rs`.

- [ ] **Step 2: Run to verify failure**

Run: `cd core && cargo test -p annotator-core dual`
Expected: compile errors.

- [ ] **Step 3: Implement**

Prepend to `core/annotator-core/src/dual.rs`:
```rust
use crate::filters::word_containment;
use crate::transcript::Segment;

/// A mic segment is echo when at least this share of it overlaps system speech ...
pub const ECHO_MIN_OVERLAP: f64 = 0.5;
/// ... and at least this share of its words appear in the overlapping system text.
pub const ECHO_MIN_SIMILARITY: f64 = 0.6;

/// Drop mic segments that repeat system-audio speech picked up by the microphone (no headphones).
pub fn remove_echo(mic: Vec<Segment>, system: &[Segment]) -> Vec<Segment> {
    mic.into_iter().filter(|m| !is_echo(m, system)).collect()
}

fn is_echo(m: &Segment, system: &[Segment]) -> bool {
    let duration = m.end - m.start;
    if duration <= 0.0 {
        return false;
    }
    let overlapping: Vec<&Segment> = system.iter().filter(|s| s.end > m.start && s.start < m.end).collect();
    let overlap: f64 = overlapping.iter().map(|s| s.end.min(m.end) - s.start.max(m.start)).sum();
    if overlap / duration < ECHO_MIN_OVERLAP {
        return false;
    }
    let system_text: Vec<&str> = overlapping.iter().map(|s| s.text.as_str()).collect();
    word_containment(&m.text, &system_text.join(" ")) >= ECHO_MIN_SIMILARITY
}

/// All segments of both tracks in time order (stable for equal start times).
pub fn merge(mut a: Vec<Segment>, b: Vec<Segment>) -> Vec<Segment> {
    a.extend(b);
    a.sort_by(|x, y| x.start.total_cmp(&y.start));
    a
}
```

- [ ] **Step 4: Run to verify pass**

Run: `cd core && cargo test -p annotator-core dual`
Expected: 4 passed.

- [ ] **Step 5: Commit**

```bash
git add core/annotator-core/src
git commit -m "feat(core): remove mic echo of system audio in dual-track recordings"
```

---

### Task 11: ASR trait and local Whisper engine

**Files:**
- Create: `core/annotator-core/src/asr/mod.rs`, `core/annotator-core/src/asr/whisper.rs`
- Modify: `core/annotator-core/src/lib.rs` (add `pub mod asr;`), `core/annotator-core/tests/real_models.rs` (append test)

- [ ] **Step 1: Write the failing unit test**

`core/annotator-core/src/asr/mod.rs`:
```rust
pub mod whisper;

use crate::Result;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Lang {
    Id,
    En,
    Auto,
}

impl Lang {
    pub fn code(self) -> &'static str {
        match self {
            Lang::Id => "id",
            Lang::En => "en",
            Lang::Auto => "auto",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "id" => Some(Lang::Id),
            "en" => Some(Lang::En),
            "auto" => Some(Lang::Auto),
            _ => None,
        }
    }
}

#[derive(Debug, Clone)]
pub struct AsrOptions {
    pub lang: Lang,
    /// Names and terms that may occur (Whisper prompt / chat instruction).
    pub glossary: Vec<String>,
}

impl Default for AsrOptions {
    fn default() -> Self {
        Self { lang: Lang::Id, glossary: Vec::new() }
    }
}

pub trait AsrEngine: Send + Sync {
    /// Transcribe one clip of 16 kHz mono audio (at most about 30 s).
    fn transcribe(&self, clip: &[f32], opts: &AsrOptions) -> Result<String>;
    fn name(&self) -> String;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lang_codes_roundtrip() {
        for lang in [Lang::Id, Lang::En, Lang::Auto] {
            assert_eq!(Lang::parse(lang.code()), Some(lang));
        }
        assert_eq!(Lang::parse("ms"), None);
    }
}
```
Create `core/annotator-core/src/asr/whisper.rs` empty for now, and add `pub mod asr;` to `lib.rs`.

- [ ] **Step 2: Run to verify the unit test passes**

Run: `cd core && cargo test -p annotator-core asr`
Expected: `lang_codes_roundtrip ... ok`.

- [ ] **Step 3: Write the failing real-model test**

Append to `core/annotator-core/tests/real_models.rs`:
```rust
use annotator_core::asr::whisper::WhisperEngine;
use annotator_core::asr::{AsrEngine, AsrOptions};

fn tiny_whisper() -> WhisperEngine {
    WhisperEngine::load(&store().path("whisper-tiny-q5_1").unwrap(), "whisper-tiny-q5_1", 4).unwrap()
}

#[test]
#[ignore]
fn whisper_transcribes_a_clip() {
    let pcm = audio::load_16k(&fixture("two_speakers.wav")).unwrap();
    let text = tiny_whisper().transcribe(audio::slice(&pcm, 0.8, 9.0), &AsrOptions::default()).unwrap();
    assert!(!text.trim().is_empty());
}
```
Run: `cd core && cargo test --release -p annotator-core --test real_models -- --ignored whisper`
Expected: compile error (`WhisperEngine` missing).

- [ ] **Step 4: Implement**

`core/annotator-core/src/asr/whisper.rs`:
```rust
use std::path::Path;
use std::sync::Mutex;

use whisper_rs::{FullParams, SamplingStrategy, WhisperContext, WhisperContextParameters, WhisperState};

use super::{AsrEngine, AsrOptions};
use crate::{Error, Result};

/// Route whisper.cpp/ggml logs away from stderr (they are very verbose).
pub fn silence_native_logs() {
    whisper_rs::install_logging_hooks();
}

/// Local Whisper (whisper.cpp; Metal on macOS). One state is reused, so clips run one at a time.
pub struct WhisperEngine {
    name: String,
    state: Mutex<WhisperState>,
    threads: i32,
}

impl WhisperEngine {
    pub fn load(model: &Path, model_name: &str, threads: usize) -> Result<Self> {
        let path = model.to_str().ok_or_else(|| Error::Asr("model path is not UTF-8".into()))?;
        let ctx = WhisperContext::new_with_params(path, WhisperContextParameters::default())
            .map_err(|e| Error::Asr(format!("load {path}: {e}")))?;
        let state = ctx.create_state().map_err(|e| Error::Asr(e.to_string()))?; // keeps the context alive
        Ok(Self { name: format!("local:{model_name}"), state: Mutex::new(state), threads: threads as i32 })
    }
}

impl AsrEngine for WhisperEngine {
    fn transcribe(&self, clip: &[f32], opts: &AsrOptions) -> Result<String> {
        let mut params = FullParams::new(SamplingStrategy::Greedy { best_of: 1 });
        params.set_language(Some(opts.lang.code()));
        params.set_no_context(true); // no carry-over between windows (avoids repetition loops)
        params.set_suppress_nst(true); // suppress non-speech tokens such as [MUSIC]
        params.set_n_threads(self.threads);
        params.set_print_special(false);
        params.set_print_progress(false);
        params.set_print_realtime(false);
        params.set_print_timestamps(false);
        // Clips are at most ~30 s (one Whisper window), so the initial prompt covers the whole clip.
        let prompt = opts.glossary.join(", ");
        if !prompt.is_empty() {
            params.set_initial_prompt(&prompt);
        }
        let mut state = self.state.lock().map_err(|_| Error::Asr("whisper state lock poisoned".into()))?;
        state.full(params, clip).map_err(|e| Error::Asr(e.to_string()))?;
        let mut parts = Vec::new();
        for segment in state.as_iter() {
            parts.push(segment.to_str_lossy().map_err(|e| Error::Asr(e.to_string()))?.trim().to_owned());
        }
        Ok(parts.join(" ").trim().to_owned())
    }

    fn name(&self) -> String {
        self.name.clone()
    }
}
```

- [ ] **Step 5: Run to verify pass**

Run: `cd core && cargo test --release -p annotator-core --test real_models -- --ignored whisper`
Expected: `whisper_transcribes_a_clip ... ok`. The whisper-tiny model downloads first.

- [ ] **Step 6: Commit**

```bash
git add core/annotator-core/src core/annotator-core/tests/real_models.rs
git commit -m "feat(core): add ASR engine trait and local Whisper engine"
```

---

### Task 12: OpenRouter engine

**Files:**
- Create: `core/annotator-core/src/asr/openrouter.rs`
- Modify: `core/annotator-core/src/asr/mod.rs` (add `pub mod openrouter;`)

- [ ] **Step 1: Write the failing tests**

`core/annotator-core/src/asr/openrouter.rs`:
```rust
#[cfg(test)]
mod tests {
    use super::*;
    use httpmock::prelude::*;

    const MODEL: &str = "mistralai/voxtral-small-24b-2507";

    fn engine(server: &MockServer) -> OpenRouterEngine {
        OpenRouterEngine::new(MODEL, "test-key").unwrap().with_base_url(&server.base_url()).with_backoff(Duration::ZERO)
    }

    #[test]
    fn only_allowlisted_models_and_a_key_are_accepted() {
        assert!(matches!(OpenRouterEngine::new("google/gemini-2.5-flash", "k"), Err(Error::OpenRouter(_))));
        assert!(matches!(OpenRouterEngine::new(MODEL, "  "), Err(Error::OpenRouter(_))));
        assert!(OpenRouterEngine::new(MODEL, "k").is_ok());
    }

    #[test]
    fn sends_audio_and_cleans_the_reply() {
        let server = MockServer::start();
        let m = server.mock(|when, then| {
            when.method(POST)
                .path("/chat/completions")
                .header("authorization", "Bearer test-key")
                .json_body_includes(r#"{"model":"mistralai/voxtral-small-24b-2507"}"#);
            then.status(200).json_body(serde_json::json!({
                "choices": [{"message": {"role": "assistant", "content": "Transcript: \"halo semua\""}}]
            }));
        });
        let text = engine(&server).transcribe(&[0.0; 1600], &AsrOptions::default()).unwrap();
        assert_eq!(text, "halo semua");
        m.assert();
    }

    #[test]
    fn retries_rate_limits_then_gives_up() {
        let server = MockServer::start();
        let m = server.mock(|when, then| {
            when.method(POST).path("/chat/completions");
            then.status(429).json_body(serde_json::json!({"error": {"code": 429, "message": "slow down"}}));
        });
        let err = engine(&server).transcribe(&[0.0; 1600], &AsrOptions::default()).unwrap_err();
        assert!(err.to_string().contains("gave up"), "{err}");
        m.assert_calls(MAX_ATTEMPTS as usize);
    }

    #[test]
    fn auth_errors_are_not_retried() {
        let server = MockServer::start();
        let m = server.mock(|when, then| {
            when.method(POST).path("/chat/completions");
            then.status(401).json_body(serde_json::json!({"error": {"code": 401, "message": "No auth credentials found"}}));
        });
        let err = engine(&server).transcribe(&[0.0; 1600], &AsrOptions::default()).unwrap_err();
        assert!(err.to_string().contains("401"), "{err}");
        m.assert();
    }

    #[test]
    fn request_body_has_wav_audio_and_instruction() {
        let body = request_body(MODEL, "Transcribe", b"abc");
        assert_eq!(body["messages"][0]["content"][1]["input_audio"]["data"], "YWJj");
        assert_eq!(body["messages"][0]["content"][1]["input_audio"]["format"], "wav");
        let opts = AsrOptions { glossary: vec!["Tauri".into()], ..AsrOptions::default() };
        assert!(instruction(&opts).contains("Tauri"));
        assert!(instruction(&opts).contains("Do not translate"));
    }
}
```
Add `pub mod openrouter;` to `asr/mod.rs`.

- [ ] **Step 2: Run to verify failure**

Run: `cd core && cargo test -p annotator-core openrouter`
Expected: compile errors.

- [ ] **Step 3: Implement**

Prepend to `core/annotator-core/src/asr/openrouter.rs`:
```rust
use std::thread::sleep;
use std::time::Duration;

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use serde_json::{Value, json};

use super::{AsrEngine, AsrOptions, Lang};
use crate::audio::wav_bytes_16k;
use crate::{Error, Result};

pub const DEFAULT_BASE_URL: &str = "https://openrouter.ai/api/v1";
/// Open-weight, audio-capable models on OpenRouter (checked 2026-09-26). Changing this list is a code change.
pub const ALLOWED_MODELS: &[&str] = &[
    "nvidia/nemotron-3-nano-omni-30b-a3b-reasoning",
    "mistralai/voxtral-small-24b-2507",
    "xiaomi/mimo-v2.5",
];
pub const MAX_ATTEMPTS: u32 = 4;

pub struct OpenRouterEngine {
    client: reqwest::blocking::Client,
    base_url: String,
    api_key: String,
    model: String,
    backoff: Duration,
}

impl OpenRouterEngine {
    pub fn new(model: &str, api_key: &str) -> Result<Self> {
        if !ALLOWED_MODELS.contains(&model) {
            return Err(Error::OpenRouter(format!(
                "model '{model}' is not on the open-weight allowlist: {}",
                ALLOWED_MODELS.join(", ")
            )));
        }
        if api_key.trim().is_empty() {
            return Err(Error::OpenRouter("OPENROUTER_API_KEY is not set (see .env.example)".into()));
        }
        let client = reqwest::blocking::Client::builder()
            .timeout(Duration::from_secs(60))
            .build()
            .map_err(|e| Error::OpenRouter(e.to_string()))?;
        Ok(Self {
            client,
            base_url: DEFAULT_BASE_URL.into(),
            api_key: api_key.trim().into(),
            model: model.into(),
            backoff: Duration::from_secs(2),
        })
    }

    pub fn with_base_url(mut self, url: &str) -> Self {
        self.base_url = url.trim_end_matches('/').into();
        self
    }

    pub fn with_backoff(mut self, backoff: Duration) -> Self {
        self.backoff = backoff;
        self
    }

    fn attempt(&self, body: &Value) -> Result<Attempt> {
        let sent = self
            .client
            .post(format!("{}/chat/completions", self.base_url))
            .bearer_auth(&self.api_key)
            .header("X-Title", "meeting-annotator")
            .json(body)
            .send();
        let response = match sent {
            Ok(r) => r,
            Err(e) if e.is_timeout() || e.is_connect() || e.is_request() => return Ok(Attempt::Retry(e.to_string())),
            Err(e) => return Err(Error::OpenRouter(e.to_string())),
        };
        let status = response.status();
        let v: Value = response.json().unwrap_or(Value::Null);
        if status.is_success() {
            return v["choices"][0]["message"]["content"]
                .as_str()
                .map(|s| Attempt::Done(clean_output(s)))
                .ok_or_else(|| Error::OpenRouter(format!("response without text: {v}")));
        }
        let message = format!("HTTP {status}: {}", v["error"]["message"].as_str().unwrap_or(""));
        if status.as_u16() == 429 || status.is_server_error() {
            Ok(Attempt::Retry(message))
        } else {
            Err(Error::OpenRouter(message)) // 400/401/402/403: retrying cannot help
        }
    }
}

enum Attempt {
    Done(String),
    Retry(String),
}

pub fn instruction(opts: &AsrOptions) -> String {
    let language = match opts.lang {
        Lang::Id | Lang::Auto => "mostly Indonesian, sometimes English",
        Lang::En => "English",
    };
    let mut text = format!(
        "Transcribe this audio verbatim in the language spoken ({language}). \
         Do not translate or summarize. Output only the transcript."
    );
    if !opts.glossary.is_empty() {
        text.push_str(&format!(" Names and terms that may occur: {}.", opts.glossary.join(", ")));
    }
    text
}

pub fn request_body(model: &str, prompt: &str, wav: &[u8]) -> Value {
    json!({
        "model": model,
        "temperature": 0,
        "messages": [{
            "role": "user",
            "content": [
                {"type": "text", "text": prompt},
                {"type": "input_audio", "input_audio": {"data": STANDARD.encode(wav), "format": "wav"}}
            ]
        }]
    })
}

/// Strip wrapping quotes and a leading "Transcript:" label that chat models sometimes add.
pub fn clean_output(text: &str) -> String {
    let mut t = text.trim();
    for label in ["Transcript:", "Transcription:", "Transkrip:"] {
        if let Some(rest) = t.strip_prefix(label) {
            t = rest.trim_start();
        }
    }
    t.trim_matches(|c| c == '"' || c == '“' || c == '”').trim().to_owned()
}

impl AsrEngine for OpenRouterEngine {
    fn transcribe(&self, clip: &[f32], opts: &AsrOptions) -> Result<String> {
        let body = request_body(&self.model, &instruction(opts), &wav_bytes_16k(clip));
        let mut last = String::new();
        for attempt in 0..MAX_ATTEMPTS {
            if attempt > 0 {
                sleep(self.backoff * 2u32.pow(attempt - 1));
            }
            match self.attempt(&body)? {
                Attempt::Done(text) => return Ok(text),
                Attempt::Retry(message) => last = message,
            }
        }
        Err(Error::OpenRouter(format!("gave up after {MAX_ATTEMPTS} attempts: {last}")))
    }

    fn name(&self) -> String {
        format!("openrouter:{}", self.model)
    }
}
```

- [ ] **Step 4: Run to verify pass**

Run: `cd core && cargo test -p annotator-core openrouter`
Expected: 5 passed.

- [ ] **Step 5: Commit**

```bash
git add core/annotator-core/src
git commit -m "feat(core): add OpenRouter ASR engine restricted to open-weight models"
```

---

### Task 13: Final-pass pipeline

**Files:**
- Create: `core/annotator-core/src/pipeline.rs`
- Modify: `core/annotator-core/src/lib.rs` (add `pub mod pipeline;`)

- [ ] **Step 1: Write the failing tests (fake engines, real WAV files)**

`core/annotator-core/src/pipeline.rs`:
```rust
#[cfg(test)]
mod tests {
    use super::*;
    use crate::asr::AsrOptions;
    use crate::diarize::{Diarizer, Turn};
    use crate::vad::{Speech, VoiceDetector};

    struct FakeVad(Vec<Speech>);
    impl VoiceDetector for FakeVad {
        fn regions(&self, _pcm: &[f32]) -> Result<Vec<Speech>> {
            Ok(self.0.clone())
        }
    }

    struct FakeDiarizer(Vec<Turn>);
    impl Diarizer for FakeDiarizer {
        fn diarize(&self, _pcm: &[f32], _n: Option<usize>) -> Result<Vec<Turn>> {
            Ok(self.0.clone())
        }
        fn name(&self) -> String {
            "fake-diarizer".into()
        }
    }

    struct FakeAsr(fn(&[f32]) -> Result<String>);
    impl AsrEngine for FakeAsr {
        fn transcribe(&self, clip: &[f32], _opts: &AsrOptions) -> Result<String> {
            (self.0)(clip)
        }
        fn name(&self) -> String {
            "fake-asr".into()
        }
    }

    fn duration_text(clip: &[f32]) -> Result<String> {
        Ok(format!("{:.1} detik", clip.len() as f64 / 16_000.0))
    }

    fn by_amplitude(clip: &[f32]) -> Result<String> {
        let mean = clip.iter().sum::<f32>() / clip.len().max(1) as f32;
        Ok(if mean > 0.2 { "sistem bicara".into() } else { "saya bicara".into() })
    }

    fn wav(dir: &std::path::Path, name: &str, value: f32, seconds: usize) -> PathBuf {
        let path = dir.join(name);
        std::fs::write(&path, audio::wav_bytes_16k(&vec![value; 16_000 * seconds])).unwrap();
        path
    }

    fn sp(start: f64, end: f64) -> Speech {
        Speech { start, end }
    }
    fn turn(speaker: usize, start: f64, end: f64) -> Turn {
        Turn { speaker, start, end }
    }

    fn run_with(inputs: &Inputs, asr: &FakeAsr, turns: Vec<Turn>, opts: &Options) -> Result<Transcript> {
        let vad = FakeVad(vec![sp(1.0, 3.0), sp(5.0, 8.0)]);
        let diarizer = FakeDiarizer(turns);
        let engines = Engines { asr, diarizer: &diarizer, vad: &vad };
        run(inputs, &engines, opts, &CancelToken::default(), &|_| {})
    }

    fn spans(t: &Transcript) -> Vec<(String, f64, f64, String)> {
        t.segments.iter().map(|s| (s.speaker.clone(), (s.start * 10.0).round() / 10.0, (s.end * 10.0).round() / 10.0, s.text.clone())).collect()
    }

    #[test]
    fn single_track_labels_speakers_and_pads_clips() {
        let dir = tempfile::tempdir().unwrap();
        let inputs = Inputs { main: wav(dir.path(), "m.wav", 0.1, 10), system: None };
        let t = run_with(&inputs, &FakeAsr(duration_text), vec![turn(0, 1.0, 3.0), turn(1, 5.0, 8.0)], &Options::default()).unwrap();
        assert_eq!(spans(&t), vec![
            ("spk0".into(), 0.8, 3.2, "2.4 detik".into()),
            ("spk1".into(), 4.8, 8.2, "3.4 detik".into()),
        ]);
        assert_eq!(t.engine.asr, "fake-asr");
        assert_eq!(t.audio.duration_s, 10.0);
    }

    #[test]
    fn empty_diarization_falls_back_to_one_speaker() {
        let dir = tempfile::tempdir().unwrap();
        let inputs = Inputs { main: wav(dir.path(), "m.wav", 0.1, 10), system: None };
        let t = run_with(&inputs, &FakeAsr(duration_text), vec![], &Options::default()).unwrap();
        assert_eq!(t.segments.len(), 2);
        assert!(t.segments.iter().all(|s| s.speaker == "spk0"));
    }

    #[test]
    fn dual_track_labels_owner_and_keeps_distinct_speech() {
        let dir = tempfile::tempdir().unwrap();
        let inputs = Inputs { main: wav(dir.path(), "mic.wav", 0.1, 10), system: Some(wav(dir.path(), "sys.wav", 0.3, 10)) };
        let t = run_with(&inputs, &FakeAsr(by_amplitude), vec![turn(0, 1.0, 3.0)], &Options::default()).unwrap();
        let labels: Vec<&str> = t.segments.iter().map(|s| s.speaker.as_str()).collect();
        assert_eq!(labels, vec!["Saya", "spk0", "Saya"]);
        assert_eq!(t.audio.inputs.len(), 2);
    }

    #[test]
    fn dual_track_drops_echoed_mic_speech() {
        let dir = tempfile::tempdir().unwrap();
        let inputs = Inputs { main: wav(dir.path(), "mic.wav", 0.1, 10), system: Some(wav(dir.path(), "sys.wav", 0.3, 10)) };
        let same = FakeAsr(|_| Ok("kita mulai rapat".into()));
        let t = run_with(&inputs, &same, vec![turn(0, 1.0, 3.0), turn(0, 5.0, 8.0)], &Options::default()).unwrap();
        assert!(t.segments.iter().all(|s| s.speaker == "spk0"), "{:?}", spans(&t));
    }

    #[test]
    fn hallucinations_are_dropped() {
        let dir = tempfile::tempdir().unwrap();
        let inputs = Inputs { main: wav(dir.path(), "m.wav", 0.1, 10), system: None };
        let t = run_with(&inputs, &FakeAsr(|_| Ok("Terima kasih telah menonton.".into())), vec![turn(0, 1.0, 3.0)], &Options::default()).unwrap();
        assert!(t.segments.is_empty());
    }

    #[test]
    fn engine_errors_propagate() {
        let dir = tempfile::tempdir().unwrap();
        let inputs = Inputs { main: wav(dir.path(), "m.wav", 0.1, 10), system: None };
        let err = run_with(&inputs, &FakeAsr(|_| Err(Error::Asr("boom".into()))), vec![turn(0, 1.0, 3.0)], &Options::default()).unwrap_err();
        assert!(matches!(err, Error::Asr(_)));
    }

    #[test]
    fn cancelled_runs_stop_with_cancelled() {
        let dir = tempfile::tempdir().unwrap();
        let inputs = Inputs { main: wav(dir.path(), "m.wav", 0.1, 10), system: None };
        let (vad, diarizer, asr) = (FakeVad(vec![sp(1.0, 3.0)]), FakeDiarizer(vec![turn(0, 1.0, 3.0)]), FakeAsr(duration_text));
        let engines = Engines { asr: &asr, diarizer: &diarizer, vad: &vad };
        let cancel = CancelToken::default();
        cancel.cancel();
        let err = run(&inputs, &engines, &Options::default(), &cancel, &|_| {}).unwrap_err();
        assert!(matches!(err, Error::Cancelled));
    }

    #[test]
    fn parallel_transcription_keeps_clip_order() {
        let dir = tempfile::tempdir().unwrap();
        let inputs = Inputs { main: wav(dir.path(), "m.wav", 0.1, 60), system: None };
        let regions: Vec<Speech> = (0..10).map(|i| sp(i as f64 * 5.0 + 1.0, i as f64 * 5.0 + 2.0 + i as f64 * 0.1)).collect();
        let turns: Vec<Turn> = regions.iter().enumerate().map(|(i, r)| turn(i % 2, r.start, r.end)).collect();
        let (vad, diarizer, asr) = (FakeVad(regions), FakeDiarizer(turns), FakeAsr(duration_text));
        let engines = Engines { asr: &asr, diarizer: &diarizer, vad: &vad };
        let serial = run(&inputs, &engines, &Options::default(), &CancelToken::default(), &|_| {}).unwrap();
        let parallel = run(&inputs, &engines, &Options { concurrency: 4, ..Options::default() }, &CancelToken::default(), &|_| {}).unwrap();
        assert_eq!(serial.segments, parallel.segments);
        assert_eq!(serial.segments.len(), 10);
    }
}
```
Add `pub mod pipeline;` to `lib.rs`.

- [ ] **Step 2: Run to verify failure**

Run: `cd core && cargo test -p annotator-core pipeline`
Expected: compile errors (`run`, `Inputs`, ... missing).

- [ ] **Step 3: Implement**

Prepend to `core/annotator-core/src/pipeline.rs`:
```rust
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use crate::asr::{AsrEngine, AsrOptions};
use crate::audio;
use crate::diarize::{Diarizer, Turn};
use crate::dual;
use crate::filters::is_hallucination;
use crate::transcript::{AudioInfo, EngineInfo, SCHEMA_VERSION, Segment, Transcript};
use crate::turns::{Clip, ClipConfig, build_clips};
use crate::vad::VoiceDetector;
use crate::{Error, Result};

/// Speaker label for the device owner's microphone track in dual-track recordings.
pub const OWNER_LABEL: &str = "Saya";

#[derive(Clone, Default)]
pub struct CancelToken(Arc<AtomicBool>);

impl CancelToken {
    pub fn cancel(&self) {
        self.0.store(true, Ordering::SeqCst);
    }

    pub fn is_cancelled(&self) -> bool {
        self.0.load(Ordering::SeqCst)
    }

    fn check(&self) -> Result<()> {
        if self.is_cancelled() { Err(Error::Cancelled) } else { Ok(()) }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum Event {
    Stage(&'static str),
    Clips { done: usize, total: usize },
    Warning(String),
}

pub struct Inputs {
    /// Single-track recording, or the microphone track when `system` is set.
    pub main: PathBuf,
    /// System-audio track of an online meeting.
    pub system: Option<PathBuf>,
}

#[derive(Clone)]
pub struct Options {
    pub asr: AsrOptions,
    pub num_speakers: Option<usize>,
    /// Parallel ASR requests (useful for cloud engines; local Whisper serializes anyway).
    pub concurrency: usize,
    pub clips: ClipConfig,
}

impl Default for Options {
    fn default() -> Self {
        Self { asr: AsrOptions::default(), num_speakers: None, concurrency: 1, clips: ClipConfig::default() }
    }
}

pub struct Engines<'a> {
    pub asr: &'a dyn AsrEngine,
    pub diarizer: &'a dyn Diarizer,
    pub vad: &'a dyn VoiceDetector,
}

type OnEvent<'a> = &'a (dyn Fn(Event) + Sync);

/// Final pass: decode, diarize, transcribe per-speaker clips and export-ready segments.
pub fn run(inputs: &Inputs, engines: &Engines, opts: &Options, cancel: &CancelToken, on_event: OnEvent) -> Result<Transcript> {
    on_event(Event::Stage("decode"));
    let main = audio::load_16k(&inputs.main)?;
    let mut names = vec![inputs.main.display().to_string()];
    let (segments, duration_s) = match &inputs.system {
        None => {
            let duration = audio::seconds(main.len());
            (diarized_segments(&main, engines, opts, cancel, on_event)?, duration)
        }
        Some(system_path) => {
            names.push(system_path.display().to_string());
            let mut system = audio::load_16k(system_path)?;
            let mut mic = main;
            let diff = (audio::seconds(mic.len()) - audio::seconds(system.len())).abs();
            if diff > 2.0 {
                on_event(Event::Warning(format!("mic and system tracks differ by {diff:.1} s; padding the shorter one")));
            }
            let len = mic.len().max(system.len());
            mic.resize(len, 0.0);
            system.resize(len, 0.0);
            let from_system = diarized_segments(&system, engines, opts, cancel, on_event)?;
            let from_mic = owner_segments(&mic, engines, opts, cancel, on_event)?;
            (dual::merge(dual::remove_echo(from_mic, &from_system), from_system), audio::seconds(len))
        }
    };
    Ok(Transcript {
        version: SCHEMA_VERSION,
        audio: AudioInfo { inputs: names, duration_s },
        engine: EngineInfo { asr: engines.asr.name(), diarizer: engines.diarizer.name() },
        segments,
    })
}

fn diarized_segments(pcm: &[f32], engines: &Engines, opts: &Options, cancel: &CancelToken, on_event: OnEvent) -> Result<Vec<Segment>> {
    on_event(Event::Stage("vad"));
    let speech = engines.vad.regions(pcm)?;
    cancel.check()?;
    on_event(Event::Stage("diarize"));
    let mut turns = engines.diarizer.diarize(pcm, opts.num_speakers)?;
    if turns.is_empty() {
        // very short recordings can yield no turns; treat all speech as one speaker
        turns = speech.iter().map(|s| Turn { speaker: 0, start: s.start, end: s.end }).collect();
    }
    cancel.check()?;
    let clips = build_clips(&turns, &speech, audio::seconds(pcm.len()), &opts.clips);
    transcribe(pcm, &clips, |c| format!("spk{}", c.speaker), engines.asr, opts, cancel, on_event)
}

fn owner_segments(pcm: &[f32], engines: &Engines, opts: &Options, cancel: &CancelToken, on_event: OnEvent) -> Result<Vec<Segment>> {
    on_event(Event::Stage("vad"));
    let speech = engines.vad.regions(pcm)?;
    cancel.check()?;
    let turns: Vec<Turn> = speech.iter().map(|s| Turn { speaker: 0, start: s.start, end: s.end }).collect();
    let clips = build_clips(&turns, &speech, audio::seconds(pcm.len()), &opts.clips);
    transcribe(pcm, &clips, |_| OWNER_LABEL.to_owned(), engines.asr, opts, cancel, on_event)
}

/// Transcribe clips with up to `opts.concurrency` workers; empty and hallucinated text is dropped.
fn transcribe(
    pcm: &[f32],
    clips: &[Clip],
    label: impl Fn(&Clip) -> String,
    asr: &dyn AsrEngine,
    opts: &Options,
    cancel: &CancelToken,
    on_event: OnEvent,
) -> Result<Vec<Segment>> {
    on_event(Event::Stage("transcribe"));
    let next = AtomicUsize::new(0);
    let done = AtomicUsize::new(0);
    let texts: Mutex<Vec<Option<String>>> = Mutex::new(vec![None; clips.len()]);
    let failure: Mutex<Option<Error>> = Mutex::new(None);
    let workers = opts.concurrency.clamp(1, clips.len().max(1));
    std::thread::scope(|scope| {
        for _ in 0..workers {
            scope.spawn(|| loop {
                if cancel.is_cancelled() || failure.lock().unwrap().is_some() {
                    return;
                }
                let i = next.fetch_add(1, Ordering::SeqCst);
                let Some(clip) = clips.get(i) else { return };
                match asr.transcribe(audio::slice(pcm, clip.start, clip.end), &opts.asr) {
                    Ok(text) => {
                        texts.lock().unwrap()[i] = Some(text);
                        let finished = done.fetch_add(1, Ordering::SeqCst) + 1;
                        on_event(Event::Clips { done: finished, total: clips.len() });
                    }
                    Err(e) => {
                        failure.lock().unwrap().get_or_insert(e);
                        return;
                    }
                }
            });
        }
    });
    if let Some(e) = failure.into_inner().unwrap() {
        return Err(e);
    }
    cancel.check()?;
    Ok(clips
        .iter()
        .zip(texts.into_inner().unwrap())
        .filter_map(|(clip, text)| {
            let text = text?.trim().to_owned();
            (!is_hallucination(&text)).then(|| Segment { speaker: label(clip), start: clip.start, end: clip.end, text })
        })
        .collect())
}
```

- [ ] **Step 4: Run to verify pass**

Run: `cd core && cargo test -p annotator-core pipeline`
Expected: 8 passed.

In `dual_track_labels_owner_and_keeps_distinct_speech`, both FakeVad regions become clips on both tracks:
- mic: `Saya` at 0.8 and 4.8
- system (one turn, 1 to 3): `spk0` at 0.8

After the stable merge, the order is Saya(0.8), spk0(0.8), Saya(4.8). If the assertion order differs, check that `dual::merge` puts mic segments first; do not change the test's expectation.

- [ ] **Step 5: Commit**

```bash
git add core/annotator-core/src
git commit -m "feat(core): add final-pass pipeline for single and dual-track recordings"
```

---

### Task 14: Live session

**Files:**
- Create: `core/annotator-core/src/live.rs`
- Modify: `core/annotator-core/src/lib.rs` (add `pub mod live;`), `core/annotator-core/tests/real_models.rs` (append test)

- [ ] **Step 1: Write the failing tests**

`core/annotator-core/src/live.rs`:
```rust
#[cfg(test)]
mod tests {
    use super::*;
    use crate::asr::AsrOptions;
    use crate::vad::Utterance;

    /// Emits one utterance per second of audio; flush emits the remainder.
    struct EverySecond {
        buf: Vec<f32>,
        t: f64,
    }
    impl StreamingVad for EverySecond {
        fn push(&mut self, pcm: &[f32]) -> Vec<Utterance> {
            self.buf.extend_from_slice(pcm);
            let mut out = Vec::new();
            while self.buf.len() >= 16_000 {
                out.push((self.t, self.buf.drain(..16_000).collect()));
                self.t += 1.0;
            }
            out
        }
        fn flush(&mut self) -> Vec<Utterance> {
            if self.buf.is_empty() {
                return Vec::new();
            }
            let rest = std::mem::take(&mut self.buf);
            vec![(self.t, rest)]
        }
    }

    struct Words(&'static str);
    impl AsrEngine for Words {
        fn transcribe(&self, _clip: &[f32], _opts: &AsrOptions) -> Result<String> {
            Ok(self.0.into())
        }
        fn name(&self) -> String {
            "words".into()
        }
    }

    fn feed(session: &mut LiveSession, seconds: f64) -> Vec<LiveEvent> {
        let pcm = vec![0.0f32; (seconds * 16_000.0) as usize];
        pcm.chunks(1_600).flat_map(|c| session.push(c).unwrap()).collect()
    }

    #[test]
    fn emits_events_as_utterances_finish_and_flushes_at_the_end() {
        let asr = Words("kata");
        let mut session = LiveSession::new(&asr, Box::new(EverySecond { buf: Vec::new(), t: 0.0 }), AsrOptions::default());
        let events = feed(&mut session, 2.5);
        assert_eq!(events, vec![
            LiveEvent { start: 0.0, end: 1.0, text: "kata".into() },
            LiveEvent { start: 1.0, end: 2.0, text: "kata".into() },
        ]);
        assert_eq!(session.finish().unwrap(), vec![LiveEvent { start: 2.0, end: 2.5, text: "kata".into() }]);
    }

    #[test]
    fn hallucinations_are_not_emitted() {
        let asr = Words("Thanks for watching!");
        let mut session = LiveSession::new(&asr, Box::new(EverySecond { buf: Vec::new(), t: 0.0 }), AsrOptions::default());
        assert!(feed(&mut session, 2.0).is_empty());
    }
}
```
Add `pub mod live;` to `lib.rs`.

- [ ] **Step 2: Run to verify failure**

Run: `cd core && cargo test -p annotator-core live`
Expected: compile errors.

- [ ] **Step 3: Implement**

Prepend to `core/annotator-core/src/live.rs`:
```rust
use crate::Result;
use crate::asr::{AsrEngine, AsrOptions};
use crate::audio;
use crate::filters::is_hallucination;
use crate::vad::{StreamingVad, Utterance};

/// A provisional draft line. Live events carry no speaker labels; the final pass over the full
/// recording is the transcript of record.
#[derive(Debug, Clone, PartialEq)]
pub struct LiveEvent {
    pub start: f64,
    pub end: f64,
    pub text: String,
}

/// Streams audio through VAD endpointing and transcribes each finished utterance.
/// `push` blocks while it transcribes; callers run it on a worker thread.
pub struct LiveSession<'a> {
    asr: &'a dyn AsrEngine,
    vad: Box<dyn StreamingVad + 'a>,
    opts: AsrOptions,
}

impl<'a> LiveSession<'a> {
    pub fn new(asr: &'a dyn AsrEngine, vad: Box<dyn StreamingVad + 'a>, opts: AsrOptions) -> Self {
        Self { asr, vad, opts }
    }

    /// Feed 16 kHz mono audio of any chunk size; returns events for utterances that ended.
    pub fn push(&mut self, pcm: &[f32]) -> Result<Vec<LiveEvent>> {
        let utterances = self.vad.push(pcm);
        self.transcribe(utterances)
    }

    /// Flush the last utterance.
    pub fn finish(mut self) -> Result<Vec<LiveEvent>> {
        let utterances = self.vad.flush();
        self.transcribe(utterances)
    }

    fn transcribe(&self, utterances: Vec<Utterance>) -> Result<Vec<LiveEvent>> {
        let mut events = Vec::new();
        for (start, samples) in utterances {
            let text = self.asr.transcribe(&samples, &self.opts)?.trim().to_owned();
            if !is_hallucination(&text) {
                events.push(LiveEvent { start, end: start + audio::seconds(samples.len()), text });
            }
        }
        Ok(events)
    }
}
```

- [ ] **Step 4: Run to verify pass**

Run: `cd core && cargo test -p annotator-core live`
Expected: 2 passed.

- [ ] **Step 5: Add the real-model test**

Append to `core/annotator-core/tests/real_models.rs`:
```rust
use annotator_core::live::LiveSession;
use annotator_core::vad::SileroStream;

#[test]
#[ignore]
fn live_session_emits_both_utterances() {
    let pcm = audio::load_16k(&fixture("two_speakers.wav")).unwrap();
    let asr = tiny_whisper();
    let vad = SileroStream::new(&store().path("silero-vad").unwrap(), 0.5, 10.0).unwrap();
    let mut session = LiveSession::new(&asr, Box::new(vad), AsrOptions::default());
    let mut events = Vec::new();
    for chunk in pcm.chunks(1_600) {
        events.extend(session.push(chunk).unwrap());
    }
    events.extend(session.finish().unwrap());
    assert!(events.len() >= 2, "{events:?}");
    assert!(events.windows(2).all(|w| w[0].start <= w[1].start));
}
```
Run: `cd core && cargo test --release -p annotator-core --test real_models -- --ignored live`
Expected: passes.

- [ ] **Step 6: Commit**

```bash
git add core/annotator-core/src core/annotator-core/tests/real_models.rs
git commit -m "feat(core): add live draft session with VAD endpointing"
```

---

### Task 15: Real-model pipeline tests

**Files:**
- Modify: `core/annotator-core/tests/real_models.rs` (append)

- [ ] **Step 1: Append the pipeline tests**

```rust
use annotator_core::pipeline::{self, CancelToken, Engines, Inputs, Options};

fn run_fixture(main: &str, system: Option<&str>, speakers: Option<usize>) -> annotator_core::transcript::Transcript {
    let s = store();
    let asr = tiny_whisper();
    let vad = SileroVad::new(&s.path("silero-vad").unwrap()).unwrap();
    let diarizer = diarizer();
    let engines = Engines { asr: &asr, diarizer: &diarizer, vad: &vad };
    let inputs = Inputs { main: fixture(main), system: system.map(fixture) };
    let opts = Options { num_speakers: speakers, ..Options::default() };
    pipeline::run(&inputs, &engines, &opts, &CancelToken::default(), &|_| {}).unwrap()
}

#[test]
#[ignore]
fn pipeline_separates_two_speakers() {
    let t = run_fixture("two_speakers.wav", None, Some(2));
    let speakers: std::collections::HashSet<&str> = t.segments.iter().map(|s| s.speaker.as_str()).collect();
    assert_eq!(speakers.len(), 2, "{:?}", t.segments);
    assert!(t.segments[0].start < 2.5);
}

#[test]
#[ignore]
fn pipeline_labels_owner_in_dual_track() {
    let t = run_fixture("dual_mic.wav", Some("dual_system.wav"), None);
    let owner: Vec<_> = t.segments.iter().filter(|s| s.speaker == "Saya").collect();
    let others: Vec<_> = t.segments.iter().filter(|s| s.speaker.starts_with("spk")).collect();
    assert!(!owner.is_empty() && !others.is_empty(), "{:?}", t.segments);
    let first_other = others.iter().map(|s| s.start).fold(f64::INFINITY, f64::min);
    assert!(owner.iter().all(|s| s.end <= first_other + 1.0), "owner speaks first in the fixture");
}
```

- [ ] **Step 2: Run the full real-model suite**

Run: `cd core && cargo test --release -p annotator-core --test real_models -- --ignored`
Expected: 7 passed.

- [ ] **Step 3: Run the full unit suite**

Run: `cd core && cargo test -p annotator-core`
Expected: every unit test passes, and the 7 ignored tests are reported as ignored.

- [ ] **Step 4: Commit**

```bash
git add core/annotator-core/tests/real_models.rs
git commit -m "test(core): add real-model pipeline tests for single and dual track"
```

---

### Task 16: CLI

**Files:**
- Create: `core/annotator-cli/Cargo.toml`, `core/annotator-cli/src/main.rs`
- Modify: `core/Cargo.toml` (`members = ["annotator-core", "annotator-cli"]`)

- [ ] **Step 1: Create the crate**

`core/annotator-cli/Cargo.toml`:
```toml
[package]
name = "annotator-cli"
version.workspace = true
edition.workspace = true

[[bin]]
name = "annotator"
path = "src/main.rs"

[dependencies]
annotator-core = { path = "../annotator-core" }
anyhow = "1"
clap = { version = "4", features = ["derive"] }
dotenvy = "0.15"
```
Update `core/Cargo.toml` members to `["annotator-core", "annotator-cli"]`.

- [ ] **Step 2: Implement**

`core/annotator-cli/src/main.rs`:
```rust
use std::path::{Path, PathBuf};
use std::thread::sleep;
use std::time::{Duration, Instant};

use anyhow::{Context, Result};
use clap::{Args, Parser, Subcommand, ValueEnum};

use annotator_core::asr::openrouter::{ALLOWED_MODELS, OpenRouterEngine};
use annotator_core::asr::whisper::{WhisperEngine, silence_native_logs};
use annotator_core::asr::{AsrEngine, AsrOptions, Lang};
use annotator_core::audio;
use annotator_core::config;
use annotator_core::diarize::SherpaDiarizer;
use annotator_core::live::{LiveEvent, LiveSession};
use annotator_core::models::{MODELS, ModelStore};
use annotator_core::pipeline::{self, CancelToken, Engines, Event, Inputs, Options};
use annotator_core::transcript::format_timestamp;
use annotator_core::turns::ClipConfig;
use annotator_core::vad::{SileroStream, SileroVad};

#[derive(Parser)]
#[command(name = "annotator", version, about = "On-device meeting transcription with speaker separation")]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Clone, Copy, ValueEnum)]
enum EngineKind {
    Local,
    Openrouter,
}

#[derive(Args)]
struct AsrArgs {
    /// Speech-recognition engine
    #[arg(long, value_enum, default_value = "local")]
    engine: EngineKind,
    /// Local model key (see `annotator models list`) or OpenRouter model id
    #[arg(long)]
    model: Option<String>,
    /// Spoken language: id, en or auto
    #[arg(long, default_value = "id")]
    lang: String,
    /// File with one name/term per line to bias recognition
    #[arg(long)]
    glossary: Option<PathBuf>,
    /// Parallel requests (OpenRouter engine only)
    #[arg(long, default_value_t = 4)]
    concurrency: usize,
}

#[derive(Subcommand)]
enum Command {
    /// Transcribe a recording into a speaker-attributed transcript (JSON + Markdown)
    Transcribe {
        /// Recording, or the microphone track when --system is given
        audio: PathBuf,
        /// System-audio track of an online meeting; the first track is labelled "Saya"
        #[arg(long)]
        system: Option<PathBuf>,
        /// Number of speakers, if known (improves speaker separation)
        #[arg(long)]
        speakers: Option<usize>,
        #[command(flatten)]
        asr: AsrArgs,
        /// Output directory
        #[arg(long, default_value = ".")]
        out: PathBuf,
    },
    /// Stream a file through the live draft transcriber
    Live {
        audio: PathBuf,
        #[command(flatten)]
        asr: AsrArgs,
        /// Playback speed: 1.0 = real time, 0 = as fast as possible
        #[arg(long, default_value_t = 1.0)]
        speed: f64,
    },
    /// List or download model files
    Models {
        #[command(subcommand)]
        action: ModelsAction,
    },
}

#[derive(Subcommand)]
enum ModelsAction {
    /// List known models
    List,
    /// Download models (all of them when no key is given)
    Download { keys: Vec<String> },
}

fn main() -> Result<()> {
    if let Err(e) = dotenvy::dotenv() {
        if !e.not_found() {
            return Err(e).context("reading .env");
        }
    }
    silence_native_logs();
    let cli = Cli::parse();
    let store = ModelStore::new(ModelStore::default_dir())?;
    match cli.command {
        Command::Transcribe { audio, system, speakers, asr, out } => transcribe(&store, &audio, system, speakers, &asr, &out),
        Command::Live { audio, asr, speed } => live(&store, &audio, &asr, speed),
        Command::Models { action } => models(&store, action),
    }
}

fn asr_options(args: &AsrArgs) -> Result<AsrOptions> {
    let lang = Lang::parse(&args.lang).with_context(|| format!("unknown language '{}' (use id, en or auto)", args.lang))?;
    let glossary = match &args.glossary {
        Some(path) => std::fs::read_to_string(path)
            .with_context(|| format!("reading {}", path.display()))?
            .lines()
            .map(str::trim)
            .filter(|l| !l.is_empty())
            .map(str::to_owned)
            .collect(),
        None => Vec::new(),
    };
    Ok(AsrOptions { lang, glossary })
}

fn asr_engine(store: &ModelStore, args: &AsrArgs, default_local: &str) -> Result<Box<dyn AsrEngine>> {
    Ok(match args.engine {
        EngineKind::Local => {
            let key = args.model.as_deref().unwrap_or(default_local);
            Box::new(WhisperEngine::load(&store.path(key)?, key, config::default_threads())?)
        }
        EngineKind::Openrouter => {
            let model = args.model.as_deref().unwrap_or(ALLOWED_MODELS[0]);
            let key = std::env::var("OPENROUTER_API_KEY").unwrap_or_default();
            Box::new(OpenRouterEngine::new(model, &key)?)
        }
    })
}

fn transcribe(store: &ModelStore, audio_path: &Path, system: Option<PathBuf>, speakers: Option<usize>, args: &AsrArgs, out: &Path) -> Result<()> {
    let opts = Options {
        asr: asr_options(args)?,
        num_speakers: speakers,
        concurrency: match args.engine {
            EngineKind::Local => 1,
            EngineKind::Openrouter => args.concurrency,
        },
        clips: ClipConfig::default(),
    };
    let asr = asr_engine(store, args, config::default_final_model())?;
    let diarizer = SherpaDiarizer::new(
        &store.path("pyannote-seg-3.0")?,
        &store.path("campplus-zh-en")?,
        config::default_threads(),
        config::DIAR_THRESHOLD,
        config::MIN_CLUSTER_SECONDS,
    );
    let vad = SileroVad::new(&store.path("silero-vad")?)?;
    let engines = Engines { asr: asr.as_ref(), diarizer: &diarizer, vad: &vad };
    let started = Instant::now();
    let on_event = |event: Event| match event {
        Event::Stage(stage) => eprintln!("[{:>6.1}s] {stage}", started.elapsed().as_secs_f64()),
        Event::Clips { done, total } => {
            eprint!("\r  clips {done}/{total}");
            if done == total {
                eprintln!();
            }
        }
        Event::Warning(w) => eprintln!("warning: {w}"),
    };
    let inputs = Inputs { main: audio_path.to_path_buf(), system };
    let transcript = pipeline::run(&inputs, &engines, &opts, &CancelToken::default(), &on_event)?;

    std::fs::create_dir_all(out)?;
    let stem = audio_path.file_stem().and_then(|s| s.to_str()).unwrap_or("transcript");
    let (json, md) = (out.join(format!("{stem}.json")), out.join(format!("{stem}.md")));
    std::fs::write(&json, transcript.to_json())?;
    std::fs::write(&md, transcript.to_markdown())?;
    let elapsed = started.elapsed().as_secs_f64();
    eprintln!(
        "wrote {} and {} ({} segments, {:.0} s audio in {:.0} s, RTF {:.2})",
        json.display(),
        md.display(),
        transcript.segments.len(),
        transcript.audio.duration_s,
        elapsed,
        elapsed / transcript.audio.duration_s.max(1e-9)
    );
    if matches!(args.engine, EngineKind::Openrouter) {
        let sent: f64 = transcript.segments.iter().map(|s| s.end - s.start).sum();
        eprintln!("OpenRouter: about {sent:.0} s of audio sent ({})", asr.name());
    }
    Ok(())
}

fn live(store: &ModelStore, audio_path: &Path, args: &AsrArgs, speed: f64) -> Result<()> {
    let asr = asr_engine(store, args, config::LIVE_MODEL)?;
    let vad = SileroStream::new(&store.path("silero-vad")?, 0.5, 10.0)?;
    let mut session = LiveSession::new(asr.as_ref(), Box::new(vad), asr_options(args)?);
    let pcm = audio::load_16k(audio_path)?;
    let started = Instant::now();
    let print = |events: Vec<LiveEvent>| {
        for e in events {
            let wall = started.elapsed().as_secs_f64();
            let lag = if speed > 0.0 { format!(" (+{:.1}s)", wall - e.end / speed) } else { String::new() };
            println!("[{} - {}]{lag} {}", format_timestamp(e.start), format_timestamp(e.end), e.text);
        }
    };
    let chunk = audio::SAMPLE_RATE as usize / 10; // 100 ms
    for (i, samples) in pcm.chunks(chunk).enumerate() {
        if speed > 0.0 {
            let due = Duration::from_secs_f64((i + 1) as f64 * 0.1 / speed);
            if let Some(wait) = due.checked_sub(started.elapsed()) {
                sleep(wait);
            }
        }
        print(session.push(samples)?);
    }
    print(session.finish()?);
    Ok(())
}

fn models(store: &ModelStore, action: ModelsAction) -> Result<()> {
    match action {
        ModelsAction::List => {
            for m in MODELS {
                println!("{:30} {}", m.key, m.file);
            }
        }
        ModelsAction::Download { keys } => {
            let keys: Vec<String> = if keys.is_empty() { MODELS.iter().map(|m| m.key.to_owned()).collect() } else { keys };
            for key in keys {
                println!("{}", store.path(&key)?.display());
            }
        }
    }
    Ok(())
}
```

- [ ] **Step 3: Build and smoke-test**

Run:
```bash
cd core && cargo build --release -p annotator-cli
./target/release/annotator --help
./target/release/annotator models list
./target/release/annotator transcribe annotator-core/tests/fixtures/two_speakers.wav --model whisper-tiny-q5_1 --speakers 2 --out /tmp/annotator-smoke
cat /tmp/annotator-smoke/two_speakers.md
./target/release/annotator transcribe annotator-core/tests/fixtures/dual_mic.wav --system annotator-core/tests/fixtures/dual_system.wav --model whisper-tiny-q5_1 --out /tmp/annotator-smoke
./target/release/annotator live annotator-core/tests/fixtures/two_speakers.wav --model whisper-tiny-q5_1 --speed 0
./target/release/annotator transcribe annotator-core/tests/fixtures/two_speakers.wav --engine openrouter --model google/gemini-2.5-flash
```
Expected:
- help lists `transcribe`, `live` and `models`.
- `two_speakers.md` has `**spk0**` and `**spk1**` headings.
- `dual_mic.md` has `**Saya**` first, then `**spk0**`.
- `live` prints at least 2 lines.
- The last command fails with `model 'google/gemini-2.5-flash' is not on the open-weight allowlist`.

- [ ] **Step 4: Commit**

```bash
git add core/Cargo.toml core/Cargo.lock core/annotator-cli
git commit -m "feat(cli): add annotator CLI for transcribe, live and models"
```

---

### Task 17: OpenRouter benchmark in the eval harness

**Files:**
- Modify: `eval/pyproject.toml` / `eval/uv.lock` (dependencies), `eval/meeting_eval/engines.py`, `eval/meeting_eval/candidates.py`, `eval/meeting_eval/run.py`, `eval/meeting_eval/report.py`, `eval/tests/test_candidates.py`, `eval/tests/test_engines.py`, `eval/tests/test_run.py`

- [ ] **Step 1: Add dependencies (approved: `.env` loading and OpenRouter HTTP)**

Run: `cd eval && uv add httpx python-dotenv`

- [ ] **Step 2: Write the failing tests**

Append to `eval/tests/test_engines.py`:
```python
import httpx

from meeting_eval.engines import OpenRouterEngine, clean_openrouter_text, openrouter_instruction, openrouter_request


def test_openrouter_request_shape_and_instruction():
    body = openrouter_request("mistralai/voxtral-small-24b-2507", "Transcribe", b"abc")
    part = body["messages"][0]["content"][1]
    assert part == {"type": "input_audio", "input_audio": {"data": "YWJj", "format": "wav"}}
    assert "Do not translate" in openrouter_instruction("id", ["Tauri"])
    assert "Tauri" in openrouter_instruction("id", ["Tauri"])
    assert clean_openrouter_text('Transcript: "halo semua"') == "halo semua"


def test_openrouter_engine_retries_rate_limits(tmp_path):
    calls = []

    def handler(request: httpx.Request) -> httpx.Response:
        calls.append(request)
        if len(calls) == 1:
            return httpx.Response(429, json={"error": {"message": "slow down"}})
        return httpx.Response(200, json={"choices": [{"message": {"content": "halo"}}]})

    client = httpx.Client(transport=httpx.MockTransport(handler))
    engine = OpenRouterEngine("mistralai/voxtral-small-24b-2507", tmp_path / "vad.onnx", "key", client=client, backoff=0)
    assert engine.request_text(b"wav", "id") == "halo"
    assert len(calls) == 2
    assert calls[0].headers["authorization"] == "Bearer key"
```

Replace `test_candidate_ids_unique_and_models_registered` in `eval/tests/test_candidates.py` with:
```python
def test_candidate_ids_unique_and_models_registered():
    ids = [c.id for c in ASR_CANDIDATES] + [c.id for c in DIAR_CANDIDATES]
    assert len(ids) == len(set(ids))
    for c in ASR_CANDIDATES:
        assert c.cloud or c.model in MODELS
    for c in DIAR_CANDIDATES:
        assert c.segmentation in MODELS and c.embedding in MODELS


def test_cloud_candidates_only_run_on_their_sets():
    cloud = [c for c in ASR_CANDIDATES if c.cloud]
    assert cloud and all(c.engine == "openrouter" for c in cloud)
    assert all(applies(c, "fleurs-id") and not applies(c, "ami") for c in cloud)
```

Append to `eval/tests/test_run.py`:
```python
def test_cloud_candidates_are_skipped_without_api_key(tmp_path, monkeypatch):
    monkeypatch.delenv("OPENROUTER_API_KEY", raising=False)
    seen = []

    def asr_runner(cand, rset, threads):
        seen.append(cand.id)
        return {"kind": "asr", "candidate": cand.id, "set": rset.name, "status": "ok"}

    run_all(["fleurs-id"], {"asr"}, set(), 2, PROFILE, tmp_path, asr_runner=asr_runner,
            loader=lambda name: RecordingSet(name, [], []))
    assert seen and not any(i.startswith("openrouter-") for i in seen)
```

Run: `cd eval && uv run --extra report pytest -q --ignore=tests/test_smoke.py`
Expected: FAIL (the imports and the `cloud` attribute are missing).

- [ ] **Step 3: Implement the engine**

Append to `eval/meeting_eval/engines.py` (and add `import base64`, `import io`, `import soundfile as sf` and `import httpx` to its imports):
```python
OPENROUTER_URL = "https://openrouter.ai/api/v1/chat/completions"
OPENROUTER_MAX_CHUNK = 30.0
OPENROUTER_ATTEMPTS = 4


def openrouter_instruction(lang: str | None, glossary: list[str]) -> str:
    """Same instruction as the Rust core (core/annotator-core/src/asr/openrouter.rs)."""
    language = "English" if lang == "en" else "mostly Indonesian, sometimes English"
    text = (f"Transcribe this audio verbatim in the language spoken ({language}). "
            "Do not translate or summarize. Output only the transcript.")
    if glossary:
        text += f" Names and terms that may occur: {', '.join(glossary)}."
    return text


def openrouter_request(model: str, prompt: str, wav: bytes) -> dict:
    return {"model": model, "temperature": 0, "messages": [{"role": "user", "content": [
        {"type": "text", "text": prompt},
        {"type": "input_audio", "input_audio": {"data": base64.b64encode(wav).decode(), "format": "wav"}},
    ]}]}


def clean_openrouter_text(text: str) -> str:
    t = text.strip()
    for label in ("Transcript:", "Transcription:", "Transkrip:"):
        if t.startswith(label):
            t = t[len(label):].lstrip()
    return t.strip('"“”').strip()


def _wav_bytes(samples: np.ndarray) -> bytes:
    buf = io.BytesIO()
    sf.write(buf, samples, SR, format="WAV", subtype="PCM_16")
    return buf.getvalue()


class OpenRouterEngine:
    """Open-weight audio models on OpenRouter; audio is VAD-split into chunks of at most 30 s."""

    def __init__(self, model: str, vad_model: Path, api_key: str, client: httpx.Client | None = None,
                 backoff: float = 2.0):
        self.model, self.vad_model, self.api_key = model, vad_model, api_key
        self.client = client or httpx.Client(timeout=60.0)
        self.backoff = backoff
        self.glossary: list[str] = []
        self.load_seconds = 0.0

    def load(self, glossary: list[str]) -> None:
        self.glossary = glossary

    def request_text(self, wav: bytes, lang: str | None) -> str:
        body = openrouter_request(self.model, openrouter_instruction(lang, self.glossary), wav)
        last = ""
        for attempt in range(OPENROUTER_ATTEMPTS):
            if attempt:
                time.sleep(self.backoff * 2 ** (attempt - 1))
            try:
                r = self.client.post(OPENROUTER_URL, json=body, headers={
                    "Authorization": f"Bearer {self.api_key}", "X-Title": "meeting-annotator-eval"})
            except httpx.TransportError as e:
                last = str(e)
                continue
            if r.status_code == 200:
                return clean_openrouter_text(r.json()["choices"][0]["message"]["content"] or "")
            last = f"HTTP {r.status_code}: {r.text[:300]}"
            if r.status_code != 429 and r.status_code < 500:
                raise RuntimeError(last)
        raise RuntimeError(f"OpenRouter gave up after {OPENROUTER_ATTEMPTS} attempts: {last}")

    def transcribe_many(self, paths: list[Path], lang: str | None) -> tuple[list[list[AsrSegment]], float]:
        t = time.perf_counter()
        results = []
        for path in paths:
            segments = []
            for start, chunk in vad_segments(load_audio(path), self.vad_model, max_speech=OPENROUTER_MAX_CHUNK):
                text = self.request_text(_wav_bytes(chunk), lang)
                if text:
                    segments.append(AsrSegment(round(start, 3), round(start + len(chunk) / SR, 3), text))
            results.append(segments)
        return results, time.perf_counter() - t
```

- [ ] **Step 4: Add candidates and runner support**

In `eval/meeting_eval/candidates.py`:
- Add two fields to `AsrCandidate`: `cloud: bool = False` and `only_sets: tuple[str, ...] = ()`.
- Append the candidates below to `ASR_CANDIDATES`.
- Replace `applies` with the version below.

```python
    AsrCandidate("openrouter-nemotron-omni", "openrouter", "nvidia/nemotron-3-nano-omni-30b-a3b-reasoning",
                 cloud=True, only_sets=CLOUD_SETS),
    AsrCandidate("openrouter-voxtral-small", "openrouter", "mistralai/voxtral-small-24b-2507",
                 cloud=True, only_sets=CLOUD_SETS),
    AsrCandidate("openrouter-mimo-v2.5", "openrouter", "xiaomi/mimo-v2.5", cloud=True, only_sets=CLOUD_SETS),
```
Define `CLOUD_SETS = ("fleurs-id", "fleurs-en", "internal")` above `ASR_CANDIDATES`. It keeps the long AMI meetings out of paid cloud runs.
```python
def applies(candidate: AsrCandidate, set_name: str) -> bool:
    if candidate.only_sets and set_name not in candidate.only_sets:
        return False
    return not candidate.internal_only or set_name == "internal"
```

In `eval/meeting_eval/run.py`:
- Import `os`, `from dotenv import load_dotenv`, and `OpenRouterEngine`.
- In `make_asr_engine`, before the qwen branch:
```python
    if cand.engine == "openrouter":
        ensure_model("silero-vad")
        return OpenRouterEngine(cand.model, model_root("silero-vad"), os.environ["OPENROUTER_API_KEY"])
    ensure_model(cand.model)
```
  Move the existing `ensure_model(cand.model)` line below this branch, as shown.
- In `run_all`, extend the ASR job filter to skip cloud candidates without a key:
```python
            jobs += [("asr", c) for c in C.ASR_CANDIDATES
                     if C.applies(c, set_name) and (not c.use_glossary or rset.glossary)
                     and (not c.cloud or os.environ.get("OPENROUTER_API_KEY"))]
```
- In `main()`, make the first line `load_dotenv(EVAL_ROOT.parent / ".env")` (import `EVAL_ROOT` from `meeting_eval.paths`).

In `eval/meeting_eval/report.py`, exclude cloud candidates from the per-tier decisions, since their speed depends on the network, not on the laptop:
```python
    base = [c for c in C.ASR_CANDIDATES if not c.internal_only and not c.cloud]
```

- [ ] **Step 5: Run the tests**

Run: `cd eval && uv run --extra report pytest -q --ignore=tests/test_smoke.py`
Expected: every test passes.

- [ ] **Step 6: Commit**

```bash
git add eval
git commit -m "feat(eval): benchmark open-weight OpenRouter models against local ASR"
```

- [ ] **Step 7: Run the cloud benchmark (needs the user's key in `.env`)**

Run:
```bash
cd eval && EVAL_MACHINE_ID=mac-m4 uv run python -m meeting_eval.run run fleurs-id fleurs-en --kind asr --only openrouter-nemotron-omni openrouter-voxtral-small openrouter-mimo-v2.5
uv run --extra report python -m meeting_eval.report
```
Expected:
- Three new `openrouter-*` rows in the ASR accuracy table of `results/REPORT.md`.
- A candidate that fails (for example because the model rejects audio input) is recorded as `failed` in `results/mac-m4.jsonl` with its error. That is a finding, not a harness bug.

Commit:
```bash
git add eval/results
git commit -m "feat(eval): add OpenRouter benchmark results"
```

---

### Task 18: Parity check (Rust CLI vs harness)

**Files:**
- Create: `eval/meeting_eval/parity.py`, `eval/tests/test_parity.py`

- [ ] **Step 1: Write the failing test**

`eval/tests/test_parity.py`:
```python
from meeting_eval.parity import within


def test_within_tolerance_in_points():
    assert within(0.061, 0.068, 1.0)
    assert not within(0.061, 0.075, 1.0)
```
Run: `cd eval && uv run pytest tests/test_parity.py -q`
Expected: FAIL (`No module named 'meeting_eval.parity'`).

- [ ] **Step 2: Implement**

`eval/meeting_eval/parity.py`:
```python
"""Compares the Rust CLI (`annotator transcribe`) with the Python harness on the same data.

Usage: uv run --extra report python -m meeting_eval.parity --cli ../core/target/release/annotator [--limit 200]
"""
import argparse
import json
import subprocess
import tempfile
from pathlib import Path

from meeting_eval.datasets import load_set
from meeting_eval.der import DerResult, diarization_error
from meeting_eval.metrics import ErrorCount, char_errors, word_errors
from meeting_eval.paths import DATA_DIR, RESULTS_DIR
from meeting_eval.reference import Turn
from meeting_eval.report import load_results, score_asr_record, score_diar_record

WER_TOLERANCE_POINTS = 1.0
DER_TOLERANCE_POINTS = 3.0


def within(a: float, b: float, points: float) -> bool:
    return abs(a - b) * 100 <= points


def run_cli(cli: Path, audio: Path, out: Path, *args: str) -> dict:
    subprocess.run([str(cli), "transcribe", str(audio), "--out", str(out), *args], check=True,
                   capture_output=True, text=True)
    return json.loads((out / f"{audio.stem}.json").read_text(encoding="utf-8"))


def harness_record(kind: str, candidate: str, set_name: str) -> dict:
    _, records = load_results(RESULTS_DIR)
    for key in sorted(records):
        if key[1:] == (kind, candidate, set_name):
            return records[key]
    raise SystemExit(f"no harness result for {kind}/{candidate}/{set_name}; run the benchmark first")


def main() -> None:
    p = argparse.ArgumentParser()
    p.add_argument("--cli", type=Path, required=True)
    p.add_argument("--limit", type=int, default=200)
    args = p.parse_args()

    fleurs = load_set("fleurs-id", DATA_DIR)
    recs = fleurs.recordings[:args.limit]
    wer = cer = ErrorCount(0, 0)
    with tempfile.TemporaryDirectory() as tmp:
        for i, rec in enumerate(recs, 1):
            out = run_cli(args.cli, rec.audio, Path(tmp), "--lang", "id", "--model", "whisper-large-v3-q5_0")
            hyp = " ".join(s["text"] for s in out["segments"])
            wer += word_errors(rec.reference_text(), hyp)
            cer += char_errors(rec.reference_text(), hyp)
            print(f"\rfleurs-id {i}/{len(recs)}", end="", flush=True)
        print()
        harness = harness_record("asr", "whisper-large-v3-q5", "fleurs-id")
        harness_subset = dict(harness, recordings=[r for r in harness["recordings"] if r["id"] in {x.id for x in recs}])
        h_wer, h_cer = score_asr_record(harness_subset, fleurs)

        ami = load_set("ami", DATA_DIR)
        meeting = next(r for r in ami.recordings if r.id == "ES2004a")
        out = run_cli(args.cli, meeting.audio, Path(tmp), "--lang", "en", "--speakers", "4",
                      "--model", "whisper-large-v3-q5_0")
        hyp_turns = [Turn(s["speaker"], s["start"], s["end"]) for s in out["segments"]]
        rust_der = diarization_error(meeting.reference_turns(), hyp_turns)
        h_diar = harness_record("diar", "seg30-campplus-zh-en-oracle", "ami")
        h_diar_one = dict(h_diar, recordings=[r for r in h_diar["recordings"] if r["id"] == "ES2004a"])
        h_der: DerResult = score_diar_record(h_diar_one, ami)

    rows = [
        ("fleurs-id WER", wer.rate, h_wer.rate, WER_TOLERANCE_POINTS),
        ("fleurs-id CER", cer.rate, h_cer.rate, WER_TOLERANCE_POINTS),
        ("ES2004a DER (4 speakers)", rust_der.der, h_der.der, DER_TOLERANCE_POINTS),
    ]
    print(f"{'metric':28} {'rust':>7} {'harness':>8}  result")
    for name, rust, harness_value, tol in rows:
        verdict = "PASS" if within(rust, harness_value, tol) else f"FAIL (>{tol:g} points)"
        print(f"{name:28} {rust * 100:6.1f}% {harness_value * 100:7.1f}%  {verdict}")


if __name__ == "__main__":
    main()
```

- [ ] **Step 3: Run the unit test**

Run: `cd eval && uv run pytest tests/test_parity.py -q`
Expected: 1 passed.

- [ ] **Step 4: Run the parity check (about 20 to 30 min)**

Run:
```bash
cd core && cargo build --release -p annotator-cli
cd ../eval && uv run --extra report python -m meeting_eval.parity --cli ../core/target/release/annotator
```
Expected: a table with 3 rows.
- DER is computed from the CLI's padded clip segments, so it is slightly pessimistic.
- If WER fails by more than 1 point, the diarize-first clip ASR is losing accuracy compared with long-form decoding. Record the numbers and stop; the spec §8 fallback (long-form Whisper, then alignment) is a separate change for the user to approve.

- [ ] **Step 5: Commit**

```bash
git add eval/meeting_eval/parity.py eval/tests/test_parity.py
git commit -m "feat(eval): add Rust CLI parity check against the harness"
```

---

### Task 19: Record results and align the docs

**Files:**
- Modify: `docs/superpowers/specs/2026-09-26-core-pipeline-design.md`, `docs/superpowers/specs/2026-09-25-rebuild-roadmap-design.md`

- [ ] **Step 1: Update the spec to match what was built**

In `2026-09-26-core-pipeline-design.md`:
- §4.1 step 2: the small-cluster merge gives a small speaker's turns to the temporally nearest turn of a large speaker. sherpa-onnx does not expose embeddings, so centroid similarity isn't possible.
- §4.2: `LiveSession::push` returns the events for finished utterances directly (there is no `poll`).
- §4.4: Whisper uses `initial_prompt` only. `carry_initial_prompt` isn't exposed by whisper-rs 0.16, and clips are ≤ 30 s, so it isn't needed.
- §7: `indicatif` was not used; the CLI prints progress lines.

- [ ] **Step 2: Record the parity and OpenRouter results in the roadmap**

Add to `2026-09-25-rebuild-roadmap-design.md` §6:
- the parity table from Task 18 (Rust versus the harness)
- the OpenRouter rows from `eval/results/REPORT.md`

- [ ] **Step 3: Commit and push**

```bash
git add docs/superpowers/specs
git commit -m "docs: align core pipeline spec with implementation and record parity results"
git push
```
