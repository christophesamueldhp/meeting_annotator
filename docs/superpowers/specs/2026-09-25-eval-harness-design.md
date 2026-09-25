# Sub-project 0 — Evaluation Harness & Model Selection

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
- **Reference format** (one directory per recording): `audio.wav` (16 kHz mono) or `mic.wav` + `system.wav` for dual-track; `reference.json` = list of `{speaker, start, end, text, lang}` segments where `lang ∈ {id, en, mix}`; `reference.rttm` derived from it.
- **Known gap:** no public Indonesian–English code-switching set. The report must state this; recording 1–2 consented internal mock meetings early is strongly recommended.

## 4. Candidates

**ASR**
- Qwen3-ASR 0.6B and 1.7B via sherpa-onnx — the official int8 export, plus per-group int4 only where a published export exists (producing our own quantizations is out of scope).
- Whisper large-v3-turbo and large-v3 via whisper.cpp (prebuilt `whisper-cli` binary: Homebrew on macOS, release binaries on Windows) — q5_0 and q8_0.
- Variants per engine: language forced to the recording's `lang` from `reference.json` (auto-detect is compared against forced `id` only on `mix`/internal recordings); VAD on (Silero); Whisper with and without a glossary `--prompt`; Whisper context carry-over disabled (`--max-context 0`).

**Diarization (sherpa-onnx offline)**
- Segmentation: pyannote segmentation-3.0 vs community-1 ONNX.
- Embedding: 3D-Speaker CAM++ vs WeSpeaker ResNet34.
- Speaker count: auto (threshold) vs given count.

Model files are downloaded into `eval/models/` (git-ignored) with pinned URLs and SHA-256 checksums.

## 5. Metrics

- **Text normalization (shared):** lowercase, strip punctuation, collapse whitespace, keep digits as written; Indonesian-specific rules (e.g., hyphenated reduplication `anak-anak` kept as one token) are unit-tested.
- **WER, CER:** per utterance and aggregated (total edits / total reference tokens), split by `lang` where available.
- **DER:** collar 0.25 s, overlap scored; **cpWER** via MeetEval.
- **Performance:** RTF (processing time / audio duration), peak RSS memory, model load time. Measured per machine; machine profile (CPU, RAM, OS, accelerator) captured automatically.

## 6. Decision rule (agreed in advance)

- **Final-pass model** per hardware tier = most accurate ASR (lowest WER on Indonesian; CER as tie-break) with **RTF ≤ 0.5** on the weakest machine of that tier.
- **Live model** per tier = most accurate ASR with **RTF ≤ 0.3** on 5–10 s chunks. If none qualifies, live draft is disabled for that tier.
- **Diarization** = lowest DER configuration whose RTF, added to the final-pass ASR RTF, keeps the whole final pass ≤ 0.5 on the weakest machine. If none qualifies, the fastest configuration is chosen and the report states the resulting post-meeting processing time.
- Tiers: Apple Silicon; Windows/x86 CPU-only. Minimum measured machines: one Apple Silicon Mac and one CPU-only Windows laptop.

## 7. Structure

```
eval/
  datasets.py   # download + normalize FLEURS/AMI/internal into the reference format
  engines.py    # thin wrappers: sherpa-onnx (Python package), whisper.cpp (CLI binary)
  metrics.py    # normalization, WER/CER, DER/cpWER via MeetEval
  run.py        # CLI: run candidates × datasets → results/<machine>.jsonl
  report.py     # aggregate results → results/REPORT.md
  tests/        # unit + smoke tests
```

- Runs through `uv` from the repo root (`uv run python -m eval.run ...`).
- New dependencies (require approval at plan time): `sherpa-onnx`, `meeteval`, `datasets`, `soundfile`, `soxr`.
- `tests/metrics.py` logic is reused and moved into `eval/metrics.py`; the legacy sine-wave benchmark is not carried over.

## 8. Error handling

- A failing candidate (download, crash, timeout) is recorded as a failed result with the error and does not abort the run.
- Checksum mismatch on a model or dataset file aborts that candidate with a clear message.
- Runs are resumable: already-completed (candidate, recording, machine) results are skipped.

## 9. Testing

- Metrics: hand-computed WER/CER/DER cases, normalization rules, empty-reference edge cases.
- Dataset conversion: fixture files → expected reference JSON/RTTM.
- Smoke test: two short utterances through one ASR and one diarization candidate end-to-end (skipped automatically when model files are absent).

## 10. Deliverables

1. `eval/` harness with passing tests.
2. `eval/results/REPORT.md` with per-machine tables and the chosen defaults per tier, plus stated limitations (read-speech optimism, missing code-switching data).
3. Update of the roadmap spec with the chosen models, feeding sub-project 1.
