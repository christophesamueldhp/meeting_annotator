# Echo cancellation implementation plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Cancel the laptop-speaker echo from the microphone track in the dual-track final pass, using `system.wav` as the reference, and pick the echo and language defaults from a scripted test recording.

**Architecture:** A new `annotator-core` module `aec` wraps `sonora` (pure-Rust port of WebRTC audio processing, AEC3) and turns a mic track plus a reference track into a cleaned mic track. `pipeline::run` calls it in the dual-track branch before the mic is transcribed; the text-level echo filter in `dual.rs` stays as a second layer. A small eval tool runs the CLI over a scripted recording and scores the owner's words.

**Tech Stack:** Rust (`annotator-core`, `annotator-cli`, Tauri app), `sonora 0.2`, Python 3 via `uv` for `eval/`.

**Spec:** `docs/superpowers/specs/2026-10-03-echo-cancellation-design.md`

**Environment notes:**
- Rust tools: `export PATH="/opt/homebrew/opt/rustup/bin:$PATH"` before `cargo`.
- Branch: `fix/2b-smoke-test` (all work is committed there).
- The spike recording is `~/Library/Application Support/meeting-annotator/meetings/1791001848701` (mic `audio.wav`, `system.wav`, 33 s; remote speech at 0 to 8 s and 26 to 33 s, owner speech at 9 to 24 s). It is the user's recording. Never copy it into the repo.
- Every commit message ends with:
  ```
  Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>
  Claude-Session: https://claude.ai/code/session_01YBMHPbc9gAsU7LfMfuEwER
  ```

## File structure

| File | Change | Responsibility |
|---|---|---|
| `core/annotator-core/Cargo.toml` | Modify | Add `sonora = "0.2"` |
| `core/annotator-core/src/aec.rs` | Create | `EchoCancel`, `cancel_echo` |
| `core/annotator-core/src/lib.rs` | Modify | `pub mod aec;` |
| `core/annotator-core/src/pipeline.rs` | Modify | `Options.echo`, call AEC in the dual-track branch, `CancelToken::check` visible to the crate |
| `core/annotator-cli/src/main.rs` | Modify | `--echo-cancel off\|aec\|full` |
| `app/src/strings.ts` | Modify | Stage label `echo` |
| `eval/echo/script.txt` | Create | The 5 scripted sentences |
| `eval/meeting_eval/echo.py` | Create | Scoring and the 6-run measurement |
| `eval/tests/test_echo.py` | Create | Tests for the scoring |
| `docs/superpowers/specs/2026-10-03-echo-cancellation-design.md` | Modify | "As built" with measured numbers |

---

### Task 1: `aec` module

**Files:**
- Modify: `core/annotator-core/Cargo.toml`
- Modify: `core/annotator-core/src/lib.rs`
- Modify: `core/annotator-core/src/pipeline.rs` (only `CancelToken::check` visibility)
- Create: `core/annotator-core/src/aec.rs`

- [ ] **Step 1: Add the dependency and module**

In `core/annotator-core/Cargo.toml`, under `[dependencies]` after `dirs = "6"`:

```toml
sonora = "0.2"
```

In `core/annotator-core/src/lib.rs`, add as the first module line:

```rust
pub mod aec;
```

In `core/annotator-core/src/pipeline.rs`, make the cancel check usable from `aec`:

```rust
    pub(crate) fn check(&self) -> Result<()> {
```

(replacing `    fn check(&self) -> Result<()> {` inside `impl CancelToken`).

- [ ] **Step 2: Write the failing tests**

Create `core/annotator-core/src/aec.rs` with only the type, a stub and the tests:

```rust
//! Acoustic echo cancellation of the microphone track, with the system-audio track as the
//! far-end reference (spec 2026-10-03-echo-cancellation-design.md).

use crate::pipeline::CancelToken;
use crate::{Error, Result};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EchoCancel {
    Off,
    /// Echo cancellation and high-pass filter.
    Aec,
    /// `Aec` plus noise suppression and automatic gain control.
    Full,
}

/// Removes the far-end signal `reference` from `mic`. Both are 16 kHz mono of equal length.
pub fn cancel_echo(
    mic: &[f32],
    reference: &[f32],
    mode: EchoCancel,
    cancel: &CancelToken,
) -> Result<Vec<f32>> {
    let _ = (reference, mode, cancel);
    Ok(mic.to_vec())
}

#[cfg(test)]
mod tests {
    use super::*;

    const S: usize = 16_000;

    /// Deterministic white noise (xorshift), so the tests need no `rand`.
    fn noise(seed: u32, len: usize, gain: f32) -> Vec<f32> {
        let mut x = seed;
        (0..len)
            .map(|_| {
                x ^= x << 13;
                x ^= x >> 17;
                x ^= x << 5;
                (x as f32 / u32::MAX as f32 * 2.0 - 1.0) * gain
            })
            .collect()
    }

    fn db(a: &[f32]) -> f32 {
        10.0 * (a.iter().map(|s| s * s).sum::<f32>() / a.len() as f32).log10()
    }

    #[test]
    fn cancels_a_delayed_echo_and_keeps_the_owner() {
        // 0-6 s: only the far end plays; its echo reaches the mic 40 ms later at 30 %.
        // 6-9 s: only the owner talks.
        let mut reference = noise(1, 9 * S, 0.3);
        reference[6 * S..].fill(0.0);
        let mut owner = noise(2, 9 * S, 0.1);
        owner[..6 * S].fill(0.0);
        let delay = 640;
        let mic: Vec<f32> = (0..9 * S)
            .map(|i| owner[i] + if i >= delay { 0.3 * reference[i - delay] } else { 0.0 })
            .collect();
        let out = cancel_echo(&mic, &reference, EchoCancel::Aec, &CancelToken::default()).unwrap();
        assert_eq!(out.len(), mic.len());
        let echo_drop = db(&mic[3 * S..6 * S]) - db(&out[3 * S..6 * S]);
        assert!(echo_drop >= 15.0, "echo reduced by only {echo_drop:.1} dB");
        let owner_change = (db(&mic[7 * S..9 * S]) - db(&out[7 * S..9 * S])).abs();
        assert!(owner_change < 1.0, "owner speech changed by {owner_change:.1} dB");
    }

    #[test]
    fn leaves_the_mic_alone_when_the_reference_never_reaches_it() {
        // Headphones: the far end plays but never reaches the mic.
        let mic = noise(3, 6 * S, 0.1);
        let reference = noise(4, 6 * S, 0.3);
        let out = cancel_echo(&mic, &reference, EchoCancel::Aec, &CancelToken::default()).unwrap();
        let change = (db(&mic[2 * S..]) - db(&out[2 * S..])).abs();
        assert!(change < 1.0, "mic changed by {change:.1} dB");
    }

    #[test]
    fn off_returns_the_input_and_a_partial_last_frame_passes_through() {
        let mic = noise(5, S + 37, 0.1);
        let reference = noise(6, S + 37, 0.3);
        let off = cancel_echo(&mic, &reference, EchoCancel::Off, &CancelToken::default()).unwrap();
        assert_eq!(off, mic);
        let out = cancel_echo(&mic, &reference, EchoCancel::Aec, &CancelToken::default()).unwrap();
        assert_eq!(out.len(), mic.len());
        assert_eq!(out[S..], mic[S..]);
        assert_ne!(out[..S], mic[..S]);
    }

    #[test]
    fn stops_when_cancelled() {
        let cancel = CancelToken::default();
        cancel.cancel();
        let pcm = vec![0.0; S];
        assert!(matches!(
            cancel_echo(&pcm, &pcm, EchoCancel::Aec, &cancel),
            Err(Error::Cancelled)
        ));
    }
}
```

- [ ] **Step 3: Run the tests to verify they fail**

Run: `cargo test -p annotator-core --lib aec`
Expected: `cancels_a_delayed_echo_and_keeps_the_owner` fails ("echo reduced by only 0.0 dB"), `off_returns...` fails on `assert_ne!`, `stops_when_cancelled` fails; `leaves_the_mic_alone...` passes (the stub changes nothing).

- [ ] **Step 4: Implement `cancel_echo`**

Replace the stub (keep the type and the tests) with:

```rust
use sonora::config::{AdaptiveDigital, EchoCanceller, GainController2, HighPassFilter, NoiseSuppression};
use sonora::{AudioProcessing, Config, StreamConfig};

use crate::audio::SAMPLE_RATE;
use crate::pipeline::CancelToken;
use crate::{Error, Result};

/// 10 ms, the frame size of WebRTC audio processing.
const FRAME: usize = SAMPLE_RATE as usize / 100;
/// About 10 s of audio between cancellation checks.
const CANCEL_CHECK_FRAMES: usize = 1_000;

/// Removes the far-end signal `reference` from `mic`. Both are 16 kHz mono of equal length;
/// a final partial frame passes through unchanged.
pub fn cancel_echo(
    mic: &[f32],
    reference: &[f32],
    mode: EchoCancel,
    cancel: &CancelToken,
) -> Result<Vec<f32>> {
    let mut out = mic.to_vec();
    if mode == EchoCancel::Off {
        return Ok(out);
    }
    let full = mode == EchoCancel::Full;
    let config = Config {
        high_pass_filter: Some(HighPassFilter::default()),
        echo_canceller: Some(EchoCanceller::default()),
        noise_suppression: full.then(NoiseSuppression::default),
        gain_controller2: full.then(|| GainController2 {
            adaptive_digital: Some(AdaptiveDigital::default()),
            ..Default::default()
        }),
        ..Default::default()
    };
    let stream = StreamConfig::new(SAMPLE_RATE, 1);
    let mut apm = AudioProcessing::builder()
        .config(config)
        .capture_config(stream)
        .render_config(stream)
        .build();
    let mut render_out = [0.0f32; FRAME];
    for (i, frame) in out.chunks_exact_mut(FRAME).enumerate() {
        if i % CANCEL_CHECK_FRAMES == 0 {
            cancel.check()?;
        }
        let far = &reference[i * FRAME..(i + 1) * FRAME];
        apm.process_render_f32(&[far], &mut [&mut render_out])
            .map_err(aec_error)?;
        let near: [f32; FRAME] = (&*frame).try_into().expect("chunks_exact yields full frames");
        apm.process_capture_f32(&[&near], &mut [frame])
            .map_err(aec_error)?;
    }
    Ok(out)
}

fn aec_error(e: sonora::Error) -> Error {
    Error::Audio(format!("echo cancellation: {e:?}"))
}
```

- [ ] **Step 5: Run the tests to verify they pass**

Run: `cargo test -p annotator-core --lib aec`
Expected: 4 passed.

If `leaves_the_mic_alone_when_the_reference_never_reaches_it` or the owner check in `cancels_a_delayed_echo_and_keeps_the_owner` fails, do not loosen the threshold. Report the measured dB to the controller. It means AEC would damage the owner's speech (headphone case, spec §5) and needs a decision.

- [ ] **Step 6: Run the whole crate and clippy**

Run: `cargo test -p annotator-core && cargo clippy -p annotator-core --all-targets`
Expected: all tests pass, no clippy warnings.

- [ ] **Step 7: Commit**

```bash
git add core/annotator-core/Cargo.toml Cargo.lock core/annotator-core/src/lib.rs core/annotator-core/src/aec.rs core/annotator-core/src/pipeline.rs
git commit -m "feat(core): add acoustic echo cancellation with sonora (AEC3)"
```

---

### Task 2: Library check on the spike recording (gate)

**Files:**
- Create (throwaway, never committed): `core/annotator-core/examples/aec_check.rs`

- [ ] **Step 1: Write the check**

```rust
//! Throwaway check (echo-cancellation plan, Task 2): sonora on the spike recording.

use std::path::PathBuf;
use std::time::Instant;

use annotator_core::aec::{EchoCancel, cancel_echo};
use annotator_core::audio::load_16k;
use annotator_core::pipeline::CancelToken;

fn db(a: &[f32]) -> f32 {
    10.0 * (a.iter().map(|s| s * s).sum::<f32>() / a.len() as f32).log10()
}

fn main() {
    let dir = PathBuf::from(std::env::args().nth(1).expect("meeting folder"));
    let mic = load_16k(&dir.join("audio.wav")).unwrap();
    let mut system = load_16k(&dir.join("system.wav")).unwrap();
    system.resize(mic.len(), 0.0);
    let started = Instant::now();
    let out = cancel_echo(&mic, &system, EchoCancel::Aec, &CancelToken::default()).unwrap();
    let rtf = started.elapsed().as_secs_f64() / (mic.len() as f64 / 16_000.0);
    let s = 16_000;
    for (name, from, to) in [("echo 1-8 s", 1, 8), ("owner 9-24 s", 9, 24), ("echo 26-33 s", 26, 33)] {
        let before = db(&mic[from * s..to * s]);
        let after = db(&out[from * s..to * s]);
        println!("{name}: {before:.1} dB -> {after:.1} dB ({:+.1})", after - before);
    }
    println!("RTF {rtf:.4}");
}
```

- [ ] **Step 2: Run it**

Run: `cargo run --release -q -p annotator-core --example aec_check -- "$HOME/Library/Application Support/meeting-annotator/meetings/1791001848701"`

Pass criteria (spec §7 step 1):
- both echo spans drop by at least 15 dB (the LiveKit spike reached about 20 dB);
- the owner span changes by less than 1 dB;
- RTF at most 0.01.

- [ ] **Step 3: Decide and clean up**

Delete the example: `rm core/annotator-core/examples/aec_check.rs` (and the `examples/` folder if empty). Report the printed numbers to the controller. If any criterion fails, stop here. The controller decides with the user whether to switch to `webrtc-audio-processing` (spec §3). This task has nothing to commit.

---

### Task 3: Pipeline integration

**Files:**
- Modify: `core/annotator-core/src/pipeline.rs`

- [ ] **Step 1: Write the failing test**

In `pipeline.rs` tests, add after `dual_track_drops_echoed_mic_speech`:

```rust
    #[test]
    fn dual_track_cancels_echo_before_transcribing_the_mic() {
        let dir = tempfile::tempdir().unwrap();
        let dual = Inputs {
            main: wav(dir.path(), "mic.wav", 0.1, 10),
            system: Some(wav(dir.path(), "sys.wav", 0.3, 10)),
        };
        let single = Inputs {
            main: wav(dir.path(), "m.wav", 0.1, 10),
            system: None,
        };
        let stages = |inputs: &Inputs, echo: EchoCancel| {
            let seen = Mutex::new(Vec::new());
            let vad = FakeVad(vec![sp(1.0, 3.0)]);
            let diarizer = FakeDiarizer(vec![turn(0, 1.0, 3.0)]);
            let asr = FakeAsr(duration_text);
            let engines = Engines {
                asr: &asr,
                diarizer: &diarizer,
                vad: &vad,
            };
            let opts = Options {
                echo,
                ..Options::default()
            };
            run(inputs, &engines, &opts, &CancelToken::default(), &|e| {
                if let Event::Stage(s) = e {
                    seen.lock().unwrap().push(s);
                }
            })
            .unwrap();
            seen.into_inner().unwrap()
        };
        assert!(stages(&dual, EchoCancel::Aec).contains(&"echo"));
        assert!(!stages(&dual, EchoCancel::Off).contains(&"echo"));
        assert!(!stages(&single, EchoCancel::Aec).contains(&"echo"));
        assert_eq!(Options::default().echo, EchoCancel::Aec);
    }
```

The two existing dual-track tests (`dual_track_labels_owner_and_keeps_distinct_speech`, `dual_track_drops_echoed_mic_speech`) test labelling and the text-level filter on constant-level fixtures that AEC's high-pass filter would erase. In both, replace `&Options::default(),` with:

```rust
            // These fixtures are DC levels, not audio; AEC is covered by its own test.
            &Options {
                echo: EchoCancel::Off,
                ..Options::default()
            },
```

- [ ] **Step 2: Run the test to verify it fails**

Run: `cargo test -p annotator-core --lib pipeline`
Expected: compile error, `Options` has no field `echo` / `EchoCancel` not found.

- [ ] **Step 3: Implement**

In `pipeline.rs` imports, add:

```rust
use crate::aec::{self, EchoCancel};
```

In `struct Options`, after `pub clips: ClipConfig,`:

```rust
    /// Echo cancellation of the microphone track in dual-track runs.
    pub echo: EchoCancel,
```

In `impl Default for Options`, after `clips: ClipConfig::default(),`:

```rust
            echo: EchoCancel::Aec,
```

In `run`, dual-track branch, right after `warn_if_too_long(audio::seconds(len), on_event);`:

```rust
            if opts.echo != EchoCancel::Off {
                on_event(Event::Stage("echo"));
                mic = aec::cancel_echo(&mic, &system, opts.echo, cancel)?;
            }
```

- [ ] **Step 4: Run the tests to verify they pass**

Run: `cargo test --workspace && cargo clippy --workspace --all-targets`
Expected: all tests pass and clippy reports no warnings. The CLI and app compile because they use `..Options::default()` or are updated in Task 4. If `annotator-cli` fails to compile on the missing `echo` field, add `echo: Options::default().echo,` to its `Options { ... }` literal now and replace it in Task 4.

- [ ] **Step 5: Commit**

```bash
git add core/annotator-core/src/pipeline.rs core/annotator-cli/src/main.rs
git commit -m "feat(core): cancel speaker echo from the mic track before the final pass"
```

---

### Task 4: CLI flag `--echo-cancel`

**Files:**
- Modify: `core/annotator-cli/src/main.rs`

- [ ] **Step 1: Add the flag**

Imports: add `use annotator_core::aec::EchoCancel;`.

After the `EngineKind` enum, add:

```rust
#[derive(Clone, Copy, ValueEnum)]
enum EchoArg {
    Off,
    Aec,
    Full,
}
```

In `Command::Transcribe`, after `speakers`:

```rust
        /// Echo cancellation of the microphone track (only with --system) [default: aec]
        #[arg(long, value_enum)]
        echo_cancel: Option<EchoArg>,
```

In the `Command::Transcribe { ... }` match arm, bind `echo_cancel` and pass it to `transcribe` after `speakers.map(|n| n as usize),`. Add the parameter `echo: Option<EchoArg>,` to `fn transcribe` after `speakers: Option<usize>,`, and in its `Options { ... }` literal add (replacing any placeholder from Task 3):

```rust
        echo: match echo {
            Some(EchoArg::Off) => EchoCancel::Off,
            Some(EchoArg::Aec) => EchoCancel::Aec,
            Some(EchoArg::Full) => EchoCancel::Full,
            None => Options::default().echo,
        },
```

- [ ] **Step 2: Verify**

Run: `cargo build -p annotator-cli && cargo run -q -p annotator-cli -- transcribe --help | grep -A1 echo-cancel`
Expected: `--echo-cancel <ECHO_CANCEL>` with `[possible values: off, aec, full]`.

Run the real dual-track case once (needs the key; never print it):

```bash
set -a; . "$HOME/Library/Application Support/meeting-annotator/.env"; set +a
M="$HOME/Library/Application Support/meeting-annotator/meetings/1791001848701"
for e in off aec; do cargo run -q -p annotator-cli -- transcribe "$M/audio.wav" --system "$M/system.wav" --engine openrouter --echo-cancel $e --out "$CLAUDE_JOB_DIR/tmp/echo_$e"; done
```

Expected: the `off` transcript still has the `Saya` echo segment "Hai awy Madiun" at 00:00; the `aec` transcript has no `Saya` segment before 00:09. Report both Markdown files to the controller.

- [ ] **Step 3: Run tests and clippy, then commit**

Run: `cargo test --workspace && cargo clippy --workspace --all-targets`

```bash
git add core/annotator-cli/src/main.rs
git commit -m "feat(cli): add --echo-cancel to compare echo cancellation modes"
```

---

### Task 5: App stage label

**Files:**
- Modify: `app/src/strings.ts`

- [ ] **Step 1: Add the label**

In `stages`, after `diarize: "Finding speakers",`:

```ts
    echo: "Removing echo",
```

The pipeline runs the stages in this order: decode, echo, vad/diarize, transcribe. The progress pane looks labels up by key, so nothing else changes.

- [ ] **Step 2: Verify and commit**

Run: `cd app && npm run typecheck && npm run build`
Expected: no errors.

```bash
git add app/src/strings.ts
git commit -m "feat(app): show the echo removal stage"
```

---

### Task 6: Measurement tool

**Files:**
- Create: `eval/echo/script.txt`
- Create: `eval/meeting_eval/echo.py`
- Create: `eval/tests/test_echo.py`

- [ ] **Step 1: Add the script**

`eval/echo/script.txt`:

```
id: Selamat pagi semuanya, hari ini kita bahas laporan penjualan bulan lalu.
id: Angka di wilayah timur naik sekitar dua belas persen dibanding kuartal sebelumnya.
mix: Tolong kirim the updated deck sebelum meeting jam tiga sore nanti.
id: Saya rasa kita perlu menambah dua orang lagi di tim gudang.
mix: Next step-nya, Rina akan follow up dengan vendor soal timeline pengiriman.
```

- [ ] **Step 2: Write the failing tests**

`eval/tests/test_echo.py`:

```python
from pathlib import Path

from meeting_eval.echo import load_script, owner_text, score


def test_load_script_reads_class_and_sentence(tmp_path: Path):
    p = tmp_path / "s.txt"
    p.write_text("id: Satu dua.\n\nmix: Three empat.\n", encoding="utf-8")
    assert load_script(p) == [("id", "Satu dua."), ("mix", "Three empat.")]


def test_owner_text_joins_owner_segments_in_time_order():
    t = {"segments": [
        {"speaker": "Saya", "start": 5.0, "text": "dua"},
        {"speaker": "spk0", "start": 1.0, "text": "lain"},
        {"speaker": "Saya", "start": 2.0, "text": "satu"},
    ]}
    assert owner_text(t) == "satu dua"


def test_score_is_zero_for_a_perfect_owner_transcript():
    s = score([("id", "Satu dua."), ("mix", "tiga empat")], "satu dua tiga empat")
    assert s == {"wer": 0.0, "wer_id": 0.0, "wer_mix": 0.0, "insertions": 0}


def test_score_attributes_errors_to_sentence_classes():
    # "dua" -> "x" is a substitution in the id sentence; trailing "lima" is an insertion
    # counted for the sentence of the nearest preceding reference word (mix).
    s = score([("id", "satu dua"), ("mix", "tiga empat")], "satu x tiga empat lima")
    assert s == {"wer": 0.5, "wer_id": 0.5, "wer_mix": 0.5, "insertions": 1}


def test_leading_insertions_count_for_the_first_sentence():
    s = score([("id", "satu"), ("mix", "dua")], "halo satu dua")
    assert s == {"wer": 0.5, "wer_id": 1.0, "wer_mix": 0.0, "insertions": 1}
```

- [ ] **Step 3: Run the tests to verify they fail**

Run: `cd eval && uv run pytest tests/test_echo.py -q`
Expected: collection error, `No module named 'meeting_eval.echo'`.

- [ ] **Step 4: Implement**

`eval/meeting_eval/echo.py`:

```python
"""Scores the owner's ("Saya") words of a scripted dual-track recording (echo-cancellation spec §6).

Usage (from eval/, with OPENROUTER_API_KEY in the environment):
    uv run python -m meeting_eval.echo --cli ../target/release/annotator --meeting <meeting folder>
"""
import argparse
import json
import subprocess
import tempfile
from pathlib import Path

from meeting_eval.metrics import normalize_text

OWNER = "Saya"
ECHO_MODES = ("off", "aec", "full")
LANGS = ("id", "auto")
SCRIPT = Path(__file__).resolve().parent.parent / "echo" / "script.txt"


def load_script(path: Path) -> list[tuple[str, str]]:
    sentences = []
    for line in path.read_text(encoding="utf-8").splitlines():
        if line.strip():
            cls, text = line.split(":", 1)
            sentences.append((cls.strip(), text.strip()))
    return sentences


def owner_text(transcript: dict) -> str:
    segments = sorted((s for s in transcript["segments"] if s["speaker"] == OWNER), key=lambda s: s["start"])
    return " ".join(s["text"] for s in segments)


def align(ref: list[str], hyp: list[str]) -> list[tuple[int | None, int | None]]:
    """Levenshtein alignment as (ref index, hyp index) pairs; None marks an insertion or a deletion."""
    d = [[i + j if i == 0 or j == 0 else 0 for j in range(len(hyp) + 1)] for i in range(len(ref) + 1)]
    for i in range(1, len(ref) + 1):
        for j in range(1, len(hyp) + 1):
            d[i][j] = min(d[i - 1][j] + 1, d[i][j - 1] + 1, d[i - 1][j - 1] + (ref[i - 1] != hyp[j - 1]))
    pairs = []
    i, j = len(ref), len(hyp)
    while i or j:
        if i and j and d[i][j] == d[i - 1][j - 1] + (ref[i - 1] != hyp[j - 1]):
            pairs.append((i - 1, j - 1))
            i, j = i - 1, j - 1
        elif i and d[i][j] == d[i - 1][j] + 1:
            pairs.append((i - 1, None))
            i -= 1
        else:
            pairs.append((None, j - 1))
            j -= 1
    return pairs[::-1]


def score(script: list[tuple[str, str]], hyp: str) -> dict:
    """WER overall and per sentence class, plus inserted words (leaked echo).

    Substitutions and deletions count for the sentence of their reference word; insertions for the
    sentence of the nearest preceding reference word (the first sentence for leading insertions).
    """
    ref, classes = [], []
    for cls, text in script:
        words = normalize_text(text).split()
        ref += words
        classes += [cls] * len(words)
    words = normalize_text(hyp).split()
    errors = dict.fromkeys(classes, 0)
    insertions = 0
    current = classes[0]
    for r, h in align(ref, words):
        if r is None:
            insertions += 1
            errors[current] += 1
            continue
        current = classes[r]
        if h is None or ref[r] != words[h]:
            errors[current] += 1
    result = {"wer": sum(errors.values()) / len(ref)}
    result.update({f"wer_{c}": errors[c] / classes.count(c) for c in errors})
    result["insertions"] = insertions
    return result


def transcribe(cli: Path, meeting: Path, echo: str, lang: str, out: Path) -> dict:
    subprocess.run(
        [str(cli), "transcribe", str(meeting / "audio.wav"), "--system", str(meeting / "system.wav"),
         "--engine", "openrouter", "--echo-cancel", echo, "--lang", lang, "--out", str(out)],
        check=True, capture_output=True, text=True,
    )
    return json.loads((out / "audio.json").read_text(encoding="utf-8"))


def main() -> None:
    p = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    p.add_argument("--cli", type=Path, required=True)
    p.add_argument("--meeting", type=Path, required=True)
    p.add_argument("--script", type=Path, default=SCRIPT)
    args = p.parse_args()
    script = load_script(args.script)
    print(f"{'echo':<5} {'lang':<5} {'WER':>6} {'id':>6} {'mix':>6} {'ins':>4}")
    for echo in ECHO_MODES:
        for lang in LANGS:
            with tempfile.TemporaryDirectory() as tmp:
                s = score(script, owner_text(transcribe(args.cli, args.meeting, echo, lang, Path(tmp))))
            print(f"{echo:<5} {lang:<5} {s['wer']:6.1%} {s['wer_id']:6.1%} {s['wer_mix']:6.1%} {s['insertions']:4d}")


if __name__ == "__main__":
    main()
```

- [ ] **Step 5: Run the tests to verify they pass**

Run: `cd eval && uv run pytest -q`
Expected: all eval tests pass, including the 5 new ones.

- [ ] **Step 6: Commit**

```bash
git add eval/echo/script.txt eval/meeting_eval/echo.py eval/tests/test_echo.py
git commit -m "feat(eval): score owner speech of a scripted dual-track recording"
```

---

### Task 7: Scripted recording and defaults (needs the user)

The controller runs this task with the user; it can't be delegated.

- [ ] **Step 1: Build the app and the CLI**

```bash
cd app && npx tauri build --debug --bundles app && cd ..
cargo build --release -p annotator-cli
```

Rebuilding resets the system-audio permission because the app has an ad-hoc signature. The user quits the app, removes "Meeting Annotator" with "−" in System Settings, under Privacy & Security, Screen & System Audio Recording, reopens it and allows the prompt on the first Online Record.

- [ ] **Step 2: The user records the script**

Protocol (spec §6.2): Online, laptop speakers, no headphones. Start a YouTube video with speech and press Record; let the video play alone for 20 s; pause it and read sentences 1 and 2; resume it and read 3 and 4 over the video; pause it and read 5; press Stop. Show the user the 5 sentences from `eval/echo/script.txt`. Note the new meeting folder (the newest under `~/Library/Application Support/meeting-annotator/meetings`) and check that its `system.wav` is larger than 44 bytes.

- [ ] **Step 3: Measure**

```bash
cd eval
set -a; . "$HOME/Library/Application Support/meeting-annotator/.env"; set +a
uv run python -m meeting_eval.echo --cli ../target/release/annotator --meeting "<meeting folder>"
```

- [ ] **Step 4: Apply the rules (spec §6.4)**

- Echo default: the mode with the lowest overall WER; `aec` wins if within 1 point of `full`. If it isn't `aec`, change `echo: EchoCancel::Aec,` in `impl Default for Options` (`pipeline.rs`) and the `assert_eq!(Options::default().echo, ...)` line in `dual_track_cancels_echo_before_transcribing_the_mic`, and the `[default: aec]` in the CLI doc comment.
- Language default: `auto` only if its `mix` WER is lower and its `id` WER is at most 1 point higher than `id`'s (compare within the chosen echo mode). If so, change `lang: Lang::Id,` to `lang: Lang::Auto,` in `impl Default for AsrOptions` (`core/annotator-core/src/asr/mod.rs`) and `--lang`'s `default_value` in the CLI to `"auto"`.

Run `cargo test --workspace && cargo clippy --workspace --all-targets` after any change.

- [ ] **Step 5: Record "As built" and commit**

Append to the spec:

```markdown
## 8. As built

- **Library:** `sonora` 0.2; spike recording: echo <x> dB / <y> dB, owner <z> dB, RTF <r> (Task 2).
- **Scripted recording (<date>):** the six-run table from `meeting_eval.echo`.
- **Defaults chosen:** echo `<mode>`, language `<id|auto>`, with the reason from §6.4.
```

filling in the measured values, then:

```bash
git add docs/superpowers/specs/2026-10-03-echo-cancellation-design.md core/annotator-core/src/pipeline.rs core/annotator-core/src/asr/mod.rs core/annotator-cli/src/main.rs
git commit -m "docs: record echo cancellation measurements and chosen defaults"
```

Add only the files that changed.

---

### Task 8: Manual checks in the app (needs the user)

- [ ] **Step 1:** If Task 7 changed a default, rebuild the app (and redo the permission reset from Task 7 Step 1).
- [ ] **Step 2:** Online meeting through laptop speakers, about 1 minute with the owner talking between video passages: the final transcript has no echo segments under `Saya`, and the progress pane showed "Removing echo".
- [ ] **Step 3:** Online meeting of about 10 minutes (a long video with occasional owner remarks): no echo under `Saya` near the end (clock drift, spec §5).
- [ ] **Step 4:** Pending 2b checks. With the permission switched off, the system track is all zeros, and the app gives a mic-only transcript with speakers separated, the "System audio wasn't recorded" notice, and the "No system audio yet" hint during recording. With Wi-Fi off during a recording, the app shows "Live draft unavailable", the recording continues, and the final transcript includes the offline part.
- [ ] **Step 5:** Record the results in the spec's "As built" and commit.
