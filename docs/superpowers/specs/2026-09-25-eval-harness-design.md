# Sub-project 0: Evaluation harness & model selection

**Date:** 2026-09-25
**Status:** Approved (design)
**Roadmap:** `2026-09-25-rebuild-roadmap-design.md`

## 1. Purpose

Choose the default ASR models (live and final pass) and diarization settings from measured numbers, on the same runtimes the app will ship (sherpa-onnx and whisper.cpp), on real target hardware. The harness stays in the repo so every later model or setting change is re-measured the same way.

## 2. Scope

In scope: dataset download/normalization, engine wrappers, metrics, a benchmark CLI, a Markdown report, and a written model decision.
Out of scope: the Rust pipeline, the desktop app, LLM notes, live streaming simulation beyond per-chunk RTF.

## 3. Data

| Set | Content | Measures |
|---|---|---|
| FLEURS `id_id` and `en_us` (fixed ~200-utterance test subsets, seeded) | Read speech | WER, CER |
| AMI test, single distant mic (4 fixed meetings) | Real meetings, one room mic, English | DER, cpWER (in-room proxy) |
| `internal/` (empty initially) | Company recordings with references in the same format | All metrics incl. code-switching |

- Sources: FLEURS from Hugging Face `google/fleurs`. AMI full-meeting SDM audio (`Array1-01`) from the official AMI corpus download, with reference RTTMs from `pyannote/AMI-diarization-setup` and word transcripts from the AMI manual annotations (the per-utterance HF `edinburghcstr/ami` set cannot be used for DER/cpWER).
- Datasets are downloaded by script into `eval/data/` (git-ignored). Subset selection is deterministic and recorded in the report.
- **Reference format** (one directory per recording): `audio.wav` (16 kHz mono), or `mic.wav` + `system.wav` for dual-track (mixed into `audio.wav` for evaluation); `reference.json` = `{id, lang, segments: [{speaker, start, end, text, lang}]}` where `lang ∈ {id, en, mix}`; optional `reference.rttm` (used for DER when present, otherwise derived from the segments). A set-level `glossary.txt` (one term per line) enables the glossary variants.
- **Known gap:** no public Indonesian-English code-switching set. The report must state this. Recording 1 or 2 consented internal mock meetings early is strongly recommended.

## 4. Candidates

**ASR**
- Qwen3-ASR 0.6B (official sherpa-onnx int8 export) and 1.7B (community int8 export `solavr/sherpa-onnx-qwen3-asr-1.7B-int8`, pinned revision) via sherpa-onnx. No int4 exports are published; producing our own quantizations is out of scope. The sherpa-onnx Qwen3-ASR path has verified constraints. It has no language-forcing parameter (auto-detect only; hotwords are supported). Inputs must stay under ~30 s (`max_total_len` 512), and the default `max_new_tokens` (128) truncates long chunks, so Silero VAD splits the audio into chunks of at most 15 s, decoded with `max_new_tokens=256`. Only the `cpu`/`cuda` providers exist (no CoreML/Metal acceleration on Macs).
- Whisper large-v3-turbo (q5_0, q8_0) and large-v3 (q5_0; no upstream q8_0) via whisper.cpp (prebuilt `whisper-cli` binary: Homebrew on macOS, release binaries on Windows), with whisper.cpp's built-in Silero VAD.
- Variants per engine: language forced to the recording's `lang` from `reference.json` (auto-detect is compared against forced `id` only on `mix`/internal recordings); VAD on (Silero); Whisper with and without a glossary `--prompt`; Whisper context carry-over disabled (`--max-context 0`).

**Diarization (sherpa-onnx offline)**
- Segmentation: pyannote segmentation-3.0 (sherpa-onnx export). community-1 has no sherpa-onnx-compatible export and is deferred.
- Embedding: 3D-Speaker CAM++ (zh/en, advanced) vs WeSpeaker ResNet34 (VoxCeleb).
- Speaker count: auto (threshold) vs given count.

Model files are downloaded into `eval/models/` (git-ignored) from pinned URLs (release tags / Hugging Face commit revisions). The SHA-256 of each file is recorded in the committed `eval/models.lock.json` on first download and verified on every later use.

## 5. Metrics

- **Text normalization (shared):** lowercase, strip punctuation, collapse whitespace, keep digits as written; Indonesian-specific rules (e.g., hyphenated reduplication `anak-anak` kept as one token) are unit-tested.
- **WER, CER:** aggregated per dataset (total edits / total reference tokens); the raw per-recording hypotheses are stored, so a per-language breakdown of internal recordings can be added once that data exists.
- **DER:** collar 0.25 s, overlap scored, optimal one-to-one speaker mapping; implemented in the harness (numpy/scipy) because MeetEval's md-eval wrapper needs Perl, which Windows machines lack. **cpWER** via MeetEval; ASR segments get the diarization speaker with the largest temporal overlap.
- **Performance:** RTF (processing time / audio duration), peak RSS memory, model load time. Measured per machine; machine profile (CPU, RAM, OS, accelerator) captured automatically.

## 6. Decision rule (agreed in advance)

- The **final-pass model** per hardware tier is the most accurate ASR (lowest WER on Indonesian; CER as tie-break) with **RTF ≤ 0.5** on the weakest machine of that tier.
- The **live model** per tier is the most accurate ASR with **RTF ≤ 0.3** on 5 to 10 s chunks. If none qualifies, live draft is disabled for that tier.
- **Diarization** uses the lowest-DER configuration whose RTF, added to the final-pass ASR RTF, keeps the whole final pass ≤ 0.5 on the weakest machine. If none qualifies, the fastest configuration is chosen and the report states the resulting post-meeting processing time.
- Tiers: Apple Silicon; Windows/x86 CPU-only. Minimum measured machines: one Apple Silicon Mac and one CPU-only Windows laptop.

## 7. Structure

```
eval/                     # its own uv project (no legacy torch dependencies)
  pyproject.toml
  models.lock.json
  meeting_eval/
    datasets.py   # download + normalize FLEURS/AMI/internal into the reference format
    engines.py    # thin wrappers: sherpa-onnx (Python package), whisper.cpp (CLI binary)
    metrics.py    # normalization, WER/CER, cpWER via MeetEval
    der.py        # DER
    run.py        # CLI: run candidates × datasets → results/<machine>.jsonl
    report.py     # aggregate results → results/REPORT.md
  tests/          # unit + smoke tests
```

- Runs through `uv` inside `eval/` (`uv run python -m meeting_eval.run ...`), so test laptops install only the harness dependencies.
- Dependencies: `sherpa-onnx`, `meeteval`, `huggingface-hub`, `soundfile`, `soxr`, `numpy`, `scipy`, `psutil`; dev: `pytest`. (`datasets` is not needed, because the download script fetches FLEURS TSV/TAR files directly.)
- `tests/metrics.py` logic is reused and moved into `eval/metrics.py`; the legacy sine-wave benchmark is not carried over.

## 8. Error handling

- A failing candidate (download, crash, timeout) is recorded as a failed result with the error and does not abort the run.
- Checksum mismatch on a model or dataset file aborts that candidate with a clear message.
- Runs are resumable: already-completed (candidate, recording, machine) results are skipped.

## 9. Testing

- Metrics: hand-computed WER/CER/DER cases, normalization rules, empty-reference edge cases.
- Dataset conversion: fixture files convert to the expected reference JSON/RTTM.
- Smoke test: two short utterances through one ASR and one diarization candidate end-to-end (skipped automatically when model files are absent).

## 10. Deliverables

1. `eval/` harness with passing tests.
2. `eval/results/REPORT.md` with per-machine tables and the chosen defaults per tier, plus stated limitations (read-speech optimism, missing code-switching data).
3. Update of the roadmap spec with the chosen models, feeding sub-project 1.
