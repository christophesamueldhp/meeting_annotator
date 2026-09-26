# Sub-project 1 — Core Pipeline (Rust library + CLI)

**Date:** 2026-09-26
**Status:** Draft for user review
**Roadmap:** `2026-09-25-rebuild-roadmap-design.md` (§4 architecture, §6 provisional models, §7 OpenRouter)

## 1. Purpose

A Rust library that turns meeting audio into a per-speaker transcript, plus a CLI that exercises it. The desktop app (sub-project 2) embeds this library; this sub-project delivers everything except audio capture, UI and LLM notes.

## 2. Scope

In scope:
- **Final pass:** audio file(s) → speaker-attributed transcript (JSON + Markdown).
- **Live API:** audio chunks in → provisional transcript events out. The CLI exercises it by streaming a file in real time.
- **Two input layouts:**
  - single track (in-room meeting)
  - dual track (online meeting: `mic` + `system`)
- **Pluggable ASR engines:** local Whisper, and OpenRouter (open-weight models only).
- **Pluggable diarizer:** sherpa-onnx today; the model choice is deferred.
- **Model download** with sha256 verification.
- **Evaluation hook:** CLI output is scorable by the existing Python harness (`eval/`), and the harness gains an OpenRouter engine so it can be benchmarked.

Out of scope: microphone/system-audio capture, UI, LLM notes, speaker enrollment, installers and auto-update (sub-projects 2–3).

## 3. Decisions (confirmed with the user)

| Topic | Decision |
|---|---|
| Implementation | Rust workspace; inference in-process (no Python, no sidecar binaries) |
| Local ASR | whisper.cpp via `whisper-rs` (Metal on Apple Silicon, CPU elsewhere) |
| Cloud ASR | OpenRouter, OpenAI-compatible chat API with audio input; **only allowlisted open-weight models** |
| ASR mode | Hybrid: engine selectable per run (`local` or `openrouter`); local always available offline |
| VAD + diarization | Official `sherpa-onnx` Rust crate (1.13.x, same runtime as the harness); always local |
| Dual track | `mic` track is labelled **"Saya"** (device owner) and is not diarized; only `system` is diarized |
| Model choice | Deferred. Defaults below are provisional (from `eval/results/REPORT.md`) and every model is overridable |

## 4. Architecture

Cargo workspace `core/`:

```
core/
  Cargo.toml                 # workspace
  annotator-core/src/
    audio.rs        # decode (WAV/MP3/M4A/FLAC/OGG via symphonia) → 16 kHz mono f32 (rubato)
    vad.rs          # Silero VAD (sherpa-onnx): speech regions
    diarize.rs      # trait Diarizer; SherpaDiarizer (pyannote-seg-3.0 + CAM++, FastClustering)
    asr/mod.rs      # trait AsrEngine { fn transcribe(&self, clip: &Clip, opts: &AsrOptions) -> Result<String> }
    asr/whisper.rs  # WhisperEngine (whisper-rs)
    asr/openrouter.rs # OpenRouterEngine (HTTP, allowlist, retries, bounded concurrency)
    turns.rs        # diarization turns → ASR clips (merge, split, pad)
    dual.rs         # dual-track merge + echo removal
    filters.rs      # hallucination phrase filter
    pipeline.rs     # final-pass orchestration, progress callback, cancellation
    live.rs         # streaming API
    models.rs       # model registry, download (resume/retry), sha256 lock
    transcript.rs   # Transcript model; JSON + Markdown export
    config.rs       # defaults, allowlist, thread count
  annotator-cli/src/main.rs   # `transcribe` and `live` subcommands
```

### 4.1 Final pass: diarize first, then transcribe each turn

Diarizing first gives every ASR clip exactly one speaker, and it works the same for both engines. OpenRouter models return no timestamps, so ASR-then-align is not possible with them.

1. **Decode** each input to 16 kHz mono.
2. **Diarize** the track to be separated (the single track, or `system` in dual mode). The result is a list of speaker turns.
   - With `--speakers N`, the clustering uses exactly N clusters.
   - Otherwise it uses threshold clustering (default 0.9), then merges clusters with less than 5 s of total speech into the nearest large cluster (by centroid similarity). This targets the over-splitting measured in sub-project 0.
3. **Build clips** (`turns.rs`):
   - merge consecutive turns of the same speaker separated by < 1.0 s
   - split clips longer than 30 s at the longest VAD silence inside them, or at 30 s if there is none
   - pad each clip by 0.2 s on both sides
   - drop clips with less than 0.3 s of VAD speech
4. **Transcribe** each clip with the selected `AsrEngine`. Local runs clips sequentially; OpenRouter runs up to `--concurrency` (default 4) requests in parallel.
5. **Filter** hallucinations: drop a clip whose normalized text consists only of a known phrase ("terima kasih telah menonton", "thanks for watching", "subtitle by …", etc.). The list lives in `filters.rs` and is unit-tested.
6. **Dual track only** (`dual.rs`):
   - VAD the `mic` track, build clips (no diarization), transcribe them, and label them "Saya".
   - **Echo removal:** drop a mic clip if it overlaps system clips in time by ≥ 50 % and its normalized text has ≥ 0.6 word-level similarity to the overlapping system text. This catches remote speech leaking into the mic when no headphones are used.
7. **Merge and export:** sort all segments by start time, then write `Transcript` → JSON and Markdown.

### 4.2 Live API (`live.rs`)

```rust
let mut session = LiveSession::new(engine, vad_model, LiveOptions { max_clip_s: 10.0, ..Default::default() })?;
session.push(&samples_16k_f32);     // any chunk size
for event in session.poll() { ... } // LiveEvent::Partial { start, end, text } | LiveEvent::Error(..)
session.finish();                    // flushes the last utterance
```

- VAD endpointing: an utterance ends after ≥ 0.5 s of silence, or when it reaches `max_clip_s`. Each finished utterance is transcribed and emitted as an event.
- Live events have no speaker labels; the app shows them as a draft.
- The transcript of record always comes from the final pass over the full recording.
- The CLI's `live` subcommand feeds a file in 100 ms chunks, in real time or accelerated (`--speed`), and prints events with a latency measurement.

### 4.3 OpenRouter engine (`asr/openrouter.rs`)

- **Endpoint:** `POST https://openrouter.ai/api/v1/chat/completions`. The request carries one user message with an `input_audio` part (base64 16 kHz mono WAV of the clip) and a text part containing the instruction:
  > "Transcribe this audio verbatim in the language spoken (mostly Indonesian, sometimes English). Do not translate or summarize. Output only the transcript."
  - Glossary terms, if given, are appended to the instruction.
  - `temperature` is 0.
- **Allowlist** (`config.rs`): initially these open-weight audio-capable models listed on OpenRouter (2026-09-26):
  - `nvidia/nemotron-3-nano-omni-30b-a3b-reasoning`
  - `mistralai/voxtral-small-24b-2507`
  - `xiaomi/mimo-v2.5`

  Any other model ID is rejected with an error. The list changes only by code change.
- **API key:** read from the `OPENROUTER_API_KEY` environment variable. If the variable isn't set, the CLI (`dotenvy`) and the harness (`python-dotenv`) load it from a `.env` file in the current directory or the repo root; `.env.example` documents the variables. The key is never logged or written to output files.
- **Reliability:**
  - 60 s timeout per request
  - retry with exponential backoff on 429/5xx/timeouts (max 4 attempts)
  - any clip still failing aborts the run with a clear error; no silent gaps
- **Output cleanup:** strip wrapping quotes and leading labels such as "Transcript:".
- **Usage log:** the CLI prints the total audio seconds sent, and the token usage when the response reports it, so users can see the cost.

### 4.4 Defaults (provisional, overridable)

| Setting | Default |
|---|---|
| ASR engine | `local` |
| Local final model | Apple Silicon: `whisper-large-v3-q5_0`; other: `whisper-large-v3-turbo-q5_0` |
| Local live model | `whisper-large-v3-turbo-q8_0` |
| Whisper options | language `id` (flag `--lang id\|en\|auto`); context carry-over off; glossary via prompt with `carry_initial_prompt` |
| Diarizer | `pyannote-seg-3.0` + `campplus-zh-en`, threshold 0.9 + small-cluster merge; `--speakers N` overrides |
| Threads | Apple Silicon: performance cores; other: physical cores |

### 4.5 CLI

```
annotator transcribe <audio> [--system <audio>] [--speakers N] [--lang id|en|auto]
                     [--engine local|openrouter] [--model <id>] [--glossary <file>]
                     [--concurrency N] [--out <dir>] [--format json,md]
annotator live <audio> [--engine ...] [--speed 1.0]
annotator models download [--all | <key>...]
```

JSON output schema, version 1:
```json
{"version": 1, "audio": {"inputs": ["meeting.wav"], "duration_s": 3600.0},
 "engine": {"asr": "local:whisper-large-v3-q5_0", "diarizer": "sherpa:seg30+campplus"},
 "segments": [{"speaker": "spk0", "start": 1.2, "end": 5.8, "text": "..."}]}
```
The Markdown export groups consecutive segments of the same speaker under `**spk0** [00:01]` headings.

## 5. Error handling

- **Missing model:** downloaded on first use with resume and retry; a sha256 mismatch stops with a message naming the file. `models download` pre-fetches.
- **Undecodable or unsupported audio:** an error naming the file and codec.
- **Dual-track inputs:** duration differences above 2 s produce a warning; the shorter track is zero-padded.
- **OpenRouter:**
  - missing API key, a model not on the allowlist, or network failure after retries → a clear error, non-zero exit
  - HTTP 401/402 (auth/credits) are reported as such and are not retried
- **Cancellation:** a `CancelToken` is checked between clips; a cancelled run returns `Err(Cancelled)` and writes no partial output.
- **Long audio:** audio is held in memory. Above 2 h the CLI warns about memory; it does not refuse.

## 6. Testing

1. **Unit tests (pure logic, no models):**
   - clip building (merge/split/pad/drop)
   - small-cluster merge
   - echo removal
   - hallucination filter
   - Markdown/JSON export
   - OpenRouter request construction, response parsing and allowlist enforcement (against a local mock HTTP server, including 429 retry and 401 no-retry)
   - model lock verification
2. **Integration tests (small real models: Whisper `tiny` q5_1, Silero, pyannote-seg-3.0, CAM++):**
   - single-track and dual-track transcription of short fixture recordings: speakers are separated, and "Saya" appears only in dual mode
   - live session events
   - cancellation
   - These are skipped automatically when the models are absent.
3. **Harness parity (manual, documented command):**
   - Run the CLI on the 200 FLEURS-id utterances (engine `local`, large-v3) and on AMI `ES2004a`, and score the JSON with `eval/`.
   - Pass criteria:
     - WER within ±1.0 point of the harness's `whisper-large-v3-q5` result
     - DER within ±3 points of the sherpa baseline, given `--speakers`
4. **OpenRouter benchmark (in `eval/`):**
   - Add an `OpenRouterEngine` to the Python harness, using the same request as §4.3 and allowlisted models as candidates.
   - Run it on `fleurs-id` and `fleurs-en` with the user's API key.
   - The report then shows cloud WER/CER next to local. Choosing the default engine stays a later decision.

## 7. Dependencies and toolchain

- **Toolchain:** `rustup` (stable) and `cmake` (Homebrew). whisper.cpp builds from source through `whisper-rs`; sherpa-onnx ships prebuilt libraries through its crate.
- **Crates:**
  - `whisper-rs` (feature `metal` on macOS)
  - `sherpa-onnx`
  - `symphonia`, `rubato` (audio)
  - `reqwest` with blocking + rustls, `base64`, `serde`, `serde_json` (OpenRouter and output)
  - `sha2`, `clap`, `indicatif`, `thiserror`/`anyhow`, `dotenvy`
  - dev: `wiremock` or `httpmock` for the mock server
- **Python harness additions:** `httpx` (the OpenRouter engine) and `python-dotenv` (`.env` loading) in `eval/`.

## 8. Risks

- **`whisper-rs` lags whisper.cpp releases** (0.16.0 vs whisper.cpp 1.9.4 used in the harness). The parity test detects any accuracy drift.
- **Unknown quality of general omni LLMs on Indonesian verbatim transcription.** Mitigation: the harness benchmark before any default change.
- **Clip-level ASR loses cross-turn context.** Clips of a few seconds may transcribe worse than long-form decoding. The parity test measures this against the harness's long-form Whisper numbers. If WER is worse by more than 1 point, the fallback is local Whisper long-form ASR followed by largest-overlap alignment (the harness method), used for the local engine only.
