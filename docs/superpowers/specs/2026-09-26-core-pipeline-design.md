# Sub-project 1: Core pipeline (Rust library + CLI)

**Date:** 2026-09-26
**Status:** Implemented (sub-project 1)
**Roadmap:** `2026-09-25-rebuild-roadmap-design.md` (§4 architecture, §6 provisional models, §7 OpenRouter)

## 1. Purpose

A Rust library that turns meeting audio into a per-speaker transcript, plus a CLI that exercises it. The desktop app (sub-project 2) embeds this library; this sub-project delivers everything except audio capture, UI and LLM notes.

## 2. Scope

In scope:
- **Final pass:** audio file(s) in, speaker-attributed transcript (JSON + Markdown) out.
- **Live API:** audio chunks in, provisional transcript events out. The CLI exercises it by streaming a file in real time.
- **Two input layouts:**
  - single track (in-room meeting)
  - dual track (online meeting: `mic` + `system`)
- **Pluggable ASR engines:** local Whisper, and OpenRouter (open-weight models only).
- **Pluggable diarizer:** sherpa-onnx today; the model choice is deferred.
- **Model download** with sha256 verification.
- **Evaluation hook:** CLI output is scorable by the existing Python harness (`eval/`), and the harness gains an OpenRouter engine so it can be benchmarked.

Out of scope: microphone/system-audio capture, UI, LLM notes, speaker enrollment, installers and auto-update (sub-projects 2 and 3).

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
    audio.rs        # decode (WAV/MP3/M4A/FLAC/OGG via symphonia) → 16 kHz mono f32 (rubato,
                    #   driven chunk by chunk: rubato 5's `process_all` trims the startup delay incorrectly)
    vad.rs          # Silero VAD (sherpa-onnx): speech regions
    diarize.rs      # trait Diarizer; SherpaDiarizer (pyannote-seg-3.0 + CAM++, FastClustering)
    asr/mod.rs      # trait AsrEngine { fn transcribe(&self, clip: &[f32], opts: &AsrOptions) -> Result<String> }
    asr/whisper.rs  # WhisperEngine (whisper-rs)
    asr/openrouter.rs # OpenRouterEngine (HTTP, allowlist, retries, bounded concurrency)
    turns.rs        # diarization turns → ASR clips (merge, split, pad)
    dual.rs         # dual-track merge + echo removal
    filters.rs      # hallucination phrase filter
    pipeline.rs     # final-pass orchestration, progress callback, cancellation
    live.rs         # streaming API
    models.rs       # model registry, download (resume/retry), sha256 lock
    transcript.rs   # Transcript model; JSON + Markdown export
    config.rs       # defaults, thread count
  annotator-cli/src/main.rs   # `transcribe` and `live` subcommands
```

### 4.1 Final pass: diarize first, then transcribe each turn

Diarizing first gives every ASR clip exactly one speaker, and it works the same for both engines. OpenRouter models return no timestamps, so ASR-then-align is not possible with them.

1. **Decode** each input to 16 kHz mono.
2. **Diarize** the track to be separated (the single track, or `system` in dual mode). The result is a list of speaker turns.
   - With `--speakers N`, the clustering uses exactly N clusters (`0` is treated as unset, i.e. auto).
   - Otherwise it uses threshold clustering (default 0.9), then merges each turn of a speaker with less than 5 s of total speech into the temporally nearest turn of a large speaker. This targets the over-splitting measured in sub-project 0. As built, this is by temporal proximity, not centroid similarity, because sherpa's Rust API exposes no embeddings to compare.
3. **Build clips** (`turns.rs`):
   - merge consecutive turns of the same speaker separated by < 1.0 s (a different speaker's turn in between, e.g. a backchannel, blocks the merge); an outright-overlapping same-speaker turn also merges
   - split clips longer than an effective limit of `max_len_s − 2×pad_s` (so the padded clip still fits one 30 s Whisper window) at the longest VAD silence inside them, or into `⌈len/max⌉` equal pieces if there is no usable silence
   - pad each clip by 0.2 s on both sides
   - drop clips with less than 0.3 s of VAD speech
4. **Transcribe** each clip with the selected `AsrEngine`. Local runs clips sequentially; OpenRouter runs up to `--concurrency` (default 4) requests in parallel.
5. **Filter** hallucinations: drop a clip whose normalized text consists only of a known phrase ("terima kasih telah menonton", "thanks for watching", "subtitle by …", etc.). The list lives in `filters.rs` and is unit-tested.
6. **Dual track only** (`dual.rs`):
   - VAD the `mic` track, build clips (no diarization), transcribe them, and label them "Saya".
   - **Echo removal:** drop a mic clip if it overlaps system clips in time by ≥ 50 % (overlapping system intervals are merged first) and its normalized text has ≥ 0.6 order-aware bigram containment in the overlapping system text; mic clips under 3 words are never treated as echo, since bigram evidence that short is unreliable. This catches remote speech leaking into the mic when no headphones are used. Known limitation: a mic clip that mixes echo and the owner's own reply is kept or dropped as a whole (word timestamps would be needed to split it); the 0.6 threshold is untuned and should be checked against a real dual-track recording.
7. **Merge and export:** sort all segments by start time, then write `Transcript` as JSON and Markdown.

### 4.2 Live API (`live.rs`)

```rust
let mut session = LiveSession::new(&asr_engine, vad, AsrOptions::default()); // borrows the engine
let events: Vec<Result<LiveEvent>> = session.push(&samples_16k_f32); // any chunk size, one result per finished utterance
let tail = session.finish(); // consumes the session, flushes the last utterance
```

As built, there is no `poll()` or `LiveOptions`. `push` is synchronous and returns directly, and options are the same `AsrOptions` used by the final pass. Because the session borrows its `AsrEngine`, the app should construct the engine inside its worker thread rather than share one across threads.

- VAD endpointing: an utterance ends after ≥ 0.5 s of silence, or when it reaches `max_clip_s` (a soft cap in sherpa's Silero implementation, not a hard limit). Each finished utterance is transcribed and emitted as its own `Result`, so one ASR error doesn't abort the session or drop the other utterances in the same batch.
- Live events have no speaker labels; the app shows them as a draft.
- The transcript of record always comes from the final pass over the full recording.
- The CLI's `live` subcommand feeds a file in 100 ms chunks, in real time or accelerated (`--speed`), and prints events with a latency measurement. It exits non-zero if any utterance failed. `--concurrency` has no effect here (it only applies to the OpenRouter final pass).

### 4.3 OpenRouter engine (`asr/openrouter.rs`)

- **Whisper (default since 2026-10-03):** `openai/whisper-large-v3` (`FINAL_MODEL`, final pass) and `openai/whisper-large-v3-turbo` (`LIVE_MODEL`, live draft) go to `POST /audio/transcriptions` with `model`, `temperature: 0`, `input_audio` (base64 16 kHz mono WAV) and `language` (omitted for `auto`). They are on their own allowlist, `TRANSCRIPTION_MODELS`. The reply's `text` is only trimmed. The glossary isn't sent, because OpenRouter ignores a top-level `prompt` on this endpoint (checked 2026-10-03). MiMo stopped being the default because its only provider returned null `content` for most clips.
- **Chat models** (the endpoint below) stay available through `--model`. `POST https://openrouter.ai/api/v1/chat/completions`. The request carries one user message with an `input_audio` part (base64 16 kHz mono WAV of the clip) and a text part containing the instruction:
  > "Transcribe this audio verbatim in the language spoken (mostly Indonesian, sometimes English). Do not translate or summarize. Output only the transcript."
  - Glossary terms, if given, are appended to the instruction.
  - `temperature` is 0. `reasoning: {enabled: false}` is also set, since reasoning models (e.g. MiMo) otherwise return the transcript in `reasoning` with a null `content`.
- **Allowlist** (`asr/openrouter.rs`): initially these open-weight audio-capable models listed on OpenRouter (2026-09-26), in default-selection order:
  - `xiaomi/mimo-v2.5`
  - `mistralai/voxtral-small-24b-2507`
  - `nvidia/nemotron-3-nano-omni-30b-a3b-reasoning`, kept on the allowlist but currently without a paid endpoint (HTTP 404) and not the default

  Any other model ID is rejected with an error. The list changes only by code change.
- **API key:** read from the `OPENROUTER_API_KEY` environment variable. If the variable isn't set, the CLI (`dotenvy`) and the harness (`python-dotenv`) load it from a `.env` file, found by walking up from the working directory; `.env.example` documents the variables. The key is never logged or written to output files.
- **Reliability:**
  - 60 s timeout per request
  - retry with exponential backoff (max 4 attempts) on 429/408/5xx responses, on transport errors (timeout/connect/request), and on a 2xx response whose body carries an `error` object (a provider can fail after sending headers)
  - an integer `Retry-After` header on 429/503 is honoured over the backoff, capped at 30 s
  - a clip still failing is tried once more after the other clips of its track. If it fails again it stays in the transcript as a segment with text `[not transcribed]` and `"failed": true`, and the run warns how many clips failed (changed 2026-11-17 by the user; before, one failed clip discarded the whole run). The run still fails when no clip at all was transcribed, when the first 3 clips fail before any succeeds (the engine is most likely unreachable), and on HTTP 401/402/403 (`Error::Refused`), which stops at the first clip. The retry pass stops after 3 failed retries in a row and leaves the remaining failed clips marked
  - a cancel takes effect within about 100 ms, also while a request is in flight (it runs on a helper thread that is abandoned) or waiting to retry
  - notes requests (300 s timeout) are not retried after a timeout, since each attempt is billed
- **Output cleanup (chat models):** strip wrapping quotes and leading labels such as "Transcript:".
- **Usage log:** the CLI prints the total audio seconds sent, and the token usage when the response reports it (`prompt_tokens`/`completion_tokens` for chat, `input_tokens`/`output_tokens` for transcriptions), so users can see the cost.

### 4.4 Defaults (provisional, overridable)

| Setting | Default |
|---|---|
| ASR engine | `local` |
| Local final model | Apple Silicon: `whisper-large-v3-q5_0`; other: `whisper-large-v3-turbo-q5_0` |
| Local live model | `whisper-large-v3-turbo-q8_0` |
| Whisper options | language `id` (flag `--lang id\|en\|auto`); beam search 5, matching the benchmarked whisper-cli configuration; no context carry-over between clips; glossary via `initial_prompt` (whisper.cpp keeps only the last ~223 prompt tokens, so a very long glossary loses its first terms) |
| Diarizer | `pyannote-seg-3.0` + `campplus-zh-en`, threshold 0.9 + small-cluster merge; `--speakers N` overrides |
| Threads | Apple Silicon: performance cores (`sysctl hw.perflevel0.physicalcpu`); other: half the available logical threads (`std::thread::available_parallelism()`, min 1) |

### 4.5 CLI

```
annotator transcribe <audio> [--system <audio>] [--speakers N] [--lang id|en|auto]
                     [--engine local|openrouter] [--model <id>] [--glossary <file>]
                     [--concurrency N] [--out <dir>]
annotator live <audio> [--engine ...] [--speed 1.0]
annotator models download [<key>...]
```

As built there is no `--format` flag. The CLI always writes both JSON and Markdown. `models download` with no keys downloads all of them. In dual-track mode, `--speakers` counts remote speakers only (it excludes the mic owner, "Saya", who is never diarized).

JSON output schema, version 1:
```json
{"version": 1, "audio": {"inputs": ["meeting.wav"], "duration_s": 3600.0},
 "engine": {"asr": "local:whisper-large-v3-q5_0", "diarizer": "sherpa:seg30+campplus"},
 "segments": [{"speaker": "spk0", "start": 1.2, "end": 5.8, "text": "..."}]}
```
A segment of a clip that could not be transcribed also carries `"failed": true` (the key is left out otherwise) and has the text `[not transcribed]`; notes leave it out.
The Markdown export groups consecutive segments of the same speaker under `**spk0** [00:01]` headings.

## 5. Error handling

- **Missing model:** downloaded on first use with resume and retry; a sha256 mismatch stops with a message naming the file. `models download` pre-fetches.
- **Undecodable or unsupported audio:** an error naming the file and codec.
- **Dual-track inputs:** duration differences above 2 s produce a warning; the shorter track is zero-padded.
- **OpenRouter:**
  - a missing API key, a model not on the allowlist, or network failure after retries ends the run with a clear error and a non-zero exit
  - HTTP 401/402/403 (key, credits, access) are reported as such, are not retried and end the run
  - other clip failures leave `[not transcribed]` segments instead of failing the run (§4.3 Reliability)
- **Cancellation:** a `CancelToken` is checked between stages and clips, and OpenRouter requests and retry waits watch it too; a cancelled run returns `Err(Cancelled)` and writes no partial output.
- **Long audio:** audio is held in memory, about 460 MB per track for 2 h at 16 kHz. Above 2 h the CLI warns about memory; it does not refuse. Peak memory footprint of a 2 h final pass (2026-11-17, Apple Silicon, real VAD and diarizer, stand-in ASR, `examples/final_pass.rs` under `/usr/bin/time -l`; looped speech):

  | Input | Before | After |
  |---|---|---|
  | single track, 16 kHz WAV | 1.31 GB | 1.32 GB |
  | dual track, 16 kHz WAV | 1.86 GB | 1.41 GB |
  | single track, 48 kHz AAC (M4A import) | 1.88 GB | 1.33 GB |

  The changes: audio is resampled while it is decoded (no full copy at the native rate, and none for a 16 kHz file), offline voice detection keeps only times, and the echo-cancelled mic is dropped before the system track is diarized. The single-track peak did not move. The harness samples memory only at stage starts, so where it occurs is inferred. It is most likely inside the diarizer (sherpa-onnx), which ran for most of the 17 to 30 min, not in the audio copies. The dual-track and M4A peaks came from those copies.

  Follow-up measurement (2026-11-17, single track, same harness, looped speech): the peak footprint was 256 MB at 10 min, 308 MB at 20 min and 421 MB at 40 min. That fits about 200 MB that does not depend on length (models, ONNX Runtime), about 4.8 MB per minute (3.8 MB of it the one f32 copy of the audio) and a part that grows with the square of the length, 24 MB at 40 min and a few hundred MB at 2 h. Resident memory rose only during the diarize stage, so the quadratic part is the diarizer's clustering over all speaker embeddings. The pipeline itself holds one copy of the audio on this path; lowering the single-track peak further would mean diarizing in parts, which changes speaker assignment and is not planned.

## 6. Testing

1. **Unit tests (pure logic, no models):**
   - clip building (merge/split/pad/drop)
   - small-cluster merge
   - echo removal
   - hallucination filter
   - Markdown/JSON export
   - OpenRouter request construction, response parsing and allowlist enforcement (against a local mock HTTP server, including 429 retry and 401 no-retry)
   - model lock verification
   - cancellation
2. **Integration tests (small real models: Whisper `tiny` q5_1, Silero, pyannote-seg-3.0, CAM++):**
   - single-track and dual-track transcription of short fixture recordings: speakers are separated, and "Saya" appears only in dual mode
   - live session events
   - As built, these are `#[ignore]`d by default (`cargo test --release -p annotator-core --test real_models -- --ignored`) and download their small models on demand rather than being skipped when models are absent.
   - As built, the fixtures are two hand-verified FLEURS id_id recordings rather than an arbitrary pair. The seeded fleurs-id test/dev subset labels every recording MALE, so speaker identity can't be picked from metadata. The chosen pair has CAM++ cosine similarity 0.35 (confirmed distinct speakers; same-recording halves score ≥ 0.55).
3. **Harness parity (manual, documented command):**
   - Run the CLI on the 200 FLEURS-id utterances (engine `local`, large-v3) and on AMI `ES2004a`, and score the JSON with `eval/`.
   - Pass criteria:
     - WER within ±1.0 point of the harness's `whisper-large-v3-q5` result
     - DER within ±3 points of the sherpa baseline, given `--speakers`
   - Measured (Task 18): fleurs-id WER 6.0 % vs harness 6.1 %, CER 1.9 % vs 1.9 %; AMI `ES2004a` DER (4 speakers) 35.6 % vs harness 36.3 %. Both within tolerance, so the long-form ASR fallback in §8 is not needed.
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
  - `sha2`, `clap`, `thiserror`/`anyhow`, `dotenvy`
  - dev: `wiremock` or `httpmock` for the mock server
- **Python harness additions:** `httpx` (the OpenRouter engine) and `python-dotenv` (`.env` loading) in `eval/`.

## 8. Risks

- **`whisper-rs` lags whisper.cpp releases** (0.16.0 vs whisper.cpp 1.9.4 used in the harness). The parity test detects any accuracy drift.
- **Unknown quality of general omni LLMs on Indonesian verbatim transcription.** Mitigation: the harness benchmark before any default change.
- **Clip-level ASR loses cross-turn context.** Clips of a few seconds may transcribe worse than long-form decoding. The parity test measures this against the harness's long-form Whisper numbers. If WER is worse by more than 1 point, the fallback is local Whisper long-form ASR followed by largest-overlap alignment (the harness method), used for the local engine only. As measured (§6.3), WER was within tolerance, so this fallback was not needed.
