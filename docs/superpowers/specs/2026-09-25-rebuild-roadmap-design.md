# Meeting Annotator rebuild: roadmap & decisions

**Date:** 2026-09-25
**Status:** Approved (architecture and sub-project split)
**Supersedes:** all `2026-08-10-*` specs and the legacy Python/React implementation (snapshot commit `ac7daff`).

## 1. Goal

An on-device meeting annotator installed on each employee's laptop. It turns audio into a per-speaker transcript and then into meeting notes. It must be accurate for Indonesian, English and Indonesian-English code-switching, lightweight, fast, and easy to install for non-technical staff.

## 2. Requirements (confirmed with the user)

| Topic | Decision |
|---|---|
| Hardware | Mixed fleet: Apple Silicon Macs and Windows laptops, many CPU-only. No GPU requirement. |
| Meeting types | Both online (Zoom/Meet/Teams) and in-room (several people, one laptop mic). |
| Live vs. batch | Hybrid: fast live draft during the meeting; high-accuracy final pass after the meeting is the transcript of record. |
| Models | Open-weight models only. Local by default; an optional OpenAI-compatible endpoint (self-hosted or MaaS serving open models) may be configured. |
| Speaker naming | Manual rename per meeting. No stored voiceprints / cross-meeting enrollment (avoids biometric data under UU PDP). |
| Maintainers | Stack chosen on merit; code is largely AI-assisted. |

## 3. Key research findings (2026-09)

- **ASR accuracy (Indonesian):** Qwen3-ASR-1.7B (Apache-2.0) scores FLEURS-id WER 5.16, about the same as Whisper large-v3 at 5.24; Qwen3-ASR-0.6B scores 7.92. Whisper large-v3-turbo is faster but reportedly weaker on lower-resource languages. Parakeet, Canary, Voxtral, SenseVoice, Moonshine and Kyutai do **not** support Indonesian. No public Indonesian-English code-switching benchmark exists, so an internal test set is mandatory.
- **Hardware:** Apple Silicon runs large models well above real time. On CPU-only x86 (Ryzen AI laptop), Qwen3-ASR-1.7B int4 runs at RTF ≈ 0.3 and 0.6B at ≈ 0.17; full Whisper large-v3 can be slower than real time. A GPU is optional.
- **Quantization:** Whisper int8/q5 is close to lossless, and q4 costs ~2 to 5% relative WER. For Qwen3-ASR, per-group int4 is fine; per-tensor int8 breaks the 1.7B model. Indonesian must be re-measured after quantizing.
- **Diarization:** pyannote community-1 (CC-BY-4.0, redistributable) has a DER of about 11 to 17% on meeting audio. Chunked clustering during live capture is poor (38 to 56% DER), so live labels are provisional and the whole meeting is re-diarized afterward. Assign ASR words to speakers by largest temporal overlap (WhisperX approach) using an exclusive (non-overlapping) diarization output.
- **Online meetings:** capture mic ("me") and system audio ("others") as separate tracks; diarize only the system track. It needs echo handling when no headphones are used. macOS 14.4+ uses Core Audio process taps; Windows uses WASAPI loopback.
- **Python:** the engines are C++, so Python does not slow inference. It is a distribution problem (PyTorch 0.5 to 4 GB, macOS notarization issues, poor installers). Successful OSS apps (Meetily, Vibe, Handy, Hyprnote) use Tauri + Rust + whisper.cpp/ONNX.
- **Other pitfalls:** Whisper hallucinates on silence (VAD + phrase filter, `condition_on_previous_text=False`); language auto-detect flips or confuses Malay (force `id`); Bluetooth headset mics drop to narrowband HFP; denoisers often hurt ASR accuracy; recordings must be crash-safe; `initial_prompt` biasing is limited to ~224 tokens.
- **Legal:** UU PDP No. 27/2022 is in force, and GR 33/2026 sanctions apply from 2027-01-16. The law requires consent/notice, visible recording indicator, retention limits and deletion covering derived data. Keeping data on-device avoids cross-border transfer rules.

## 4. Target architecture

- **App:** Tauri 2 (Rust core) + React UI in the webview.
- **Inference (in-process, no PyTorch):** sherpa-onnx (Silero VAD, Qwen3-ASR, pyannote segmentation + speaker embeddings) and whisper.cpp as an alternative ASR engine behind one ASR interface; llama.cpp for local notes.
- **Pipeline:**
  ```
  [mic track] ─┐                          ┌─ live: VAD → small ASR → draft text
               ├─ per-track WAV on disk ───┤
  [system track]┘  (crash-safe)            └─ final: VAD → best ASR → diarization
                                              → word↔speaker alignment → transcript
                                              → LLM notes → export
  ```
- **Storage:** local files, one folder per meeting with JSON metadata/transcript + audio (decided in 2a; SQLite only if cross-meeting search needs it); configurable auto-delete of raw audio.
- **Python:** retained only for the offline evaluation harness (run via `uv`); never shipped to employees.

## 5. Sub-projects (each gets its own spec, plan and implementation)

| # | Sub-project | Output |
|---|---|---|
| 0 | Evaluation & model selection | Harness, datasets, benchmark report choosing default live/final models and diarization settings per hardware tier. Spec: `2026-09-25-eval-harness-design.md`. |
| 1 | Core pipeline (Rust library + CLI) | `annotator transcribe meeting.wav` produces a per-speaker transcript (JSON/Markdown). |
| 2a | Desktop app (Tauri + React): record, transcribe, edit, export | Mic recording (crash-safe), file import, local final pass, speaker rename/segment editing, export (Markdown/DOCX/JSON). Spec: `2026-09-27-desktop-app-design.md`. |
| 2b | Desktop app: online meetings | System-audio capture (dual track, "Saya"), live draft. |
| 3 | Notes & release | LLM notes (llama.cpp or OpenAI-compatible endpoint, map-reduce), retention/consent settings, model download, signing/notarization, auto-update. |

Sub-project 3 is split into 3a notes, 3b privacy (consent, retention), 3c release (model download, signing, auto-update) and 3d Windows (build, WASAPI loopback), each with its own spec (decision 2026-10-03; see `2026-10-03-meeting-notes-design.md` §1).

The legacy backend, frontend and tests are removed when sub-project 1/2 replaces them (with user confirmation at that time).

## 6. Model decisions from sub-project 0 (provisional)

Source: `eval/results/REPORT.md` (Apple Silicon M4 only). Provisional until internal Indonesian-English recordings are evaluated.

| Tier | Final-pass ASR | Live ASR | Diarization |
|---|---|---|---|
| Apple Silicon | Whisper large-v3 q5_0 via whisper.cpp + Metal (FLEURS-id WER 6.1 %, RTF 0.14 on AMI) | Whisper large-v3-turbo q8_0 (WER 6.8 %, RTF 0.18) | pyannote segmentation-3.0 + CAM++ via sherpa-onnx, **speaker count supplied by the user** (AMI DER 29.1 %, RTF 0.05) |
| Windows / x86 CPU-only | Deferred (user decision 2026-09-26); the Mac numbers rely on the Metal GPU and do not transfer. | Deferred | Deferred |

Findings that shape sub-project 1:
- Whisper beats the available Qwen3-ASR sherpa-onnx int8 exports on Indonesian (CER 2.0 % vs 6.5 to 7.1 %). The community 1.7B export also leaks prompt markers and mis-detects Malay/Spanish.
- Automatic speaker counting with threshold clustering over-splits meetings (best AMI DER 34 %). The app should ask for the number of participants, and sub-project 1 must evaluate a stronger offline clustering (e.g., pyannote community-1 or small-cluster merging).

OpenRouter ASR benchmark (sub-project 1, `eval/results/REPORT.md`): open-weight audio models on OpenRouter do not beat local Whisper on Indonesian. MiMo-v2.5 scores fleurs-id WER 7.2 % / CER 3.6 % and fleurs-en 3.5 % / 1.6 %; Voxtral-small is much weaker on Indonesian (fleurs-id 31.0 % / 23.0 %) despite a strong fleurs-en score (4.2 % / 2.2 %). Whisper large-v3 q5 local stays best on Indonesian (6.1 % / 1.9 %). Nemotron-3-Nano-Omni could not be benchmarked, because its paid OpenRouter endpoint no longer exists and only a `:free` variant remains. Cloud ASR is not adopted as a result.

The ASR choices above are superseded for the developer phase (user decision, recorded in `2026-09-27-desktop-app-design.md` §3 and `2026-09-26-core-pipeline-design.md` §4.3). The desktop app uses Whisper via OpenRouter (`openai/whisper-large-v3` final pass, `-turbo` live draft) whenever `OPENROUTER_API_KEY` is set, until a self-hosted inference server exists; local Whisper stays the fallback and the CLI default. Which ASR path ships to employees is still open.

## 7. Cloud option: OpenRouter with open-weight models only (user decision 2026-09-26)

- OpenRouter is the approved Model-as-a-Service option alongside fully local processing, through its OpenAI-compatible API.
- Only open-weight models may be used (e.g., Qwen, Llama, Gemma, Mistral open releases, SEA-LION), so any workload can later be moved to self-hosted serving. The app enforces this with an allowlist of model IDs rather than free-text model names.
- Primary use: meeting notes/summaries (sub-project 3). Cloud ASR through OpenRouter is only adopted if an open-weight audio model with Indonesian support is available there and beats local Whisper on the internal test set.
- Sending transcripts to OpenRouter moves personal data off the device (UU PDP cross-border transfer rules). It is opt-in per organisation, requires a configured API key, and must be disclosed in the consent notice.
- The `eval/` OpenRouter benchmark itself is opt-in: candidate models must be named explicitly with `--only`, and it never runs on internal recordings.
