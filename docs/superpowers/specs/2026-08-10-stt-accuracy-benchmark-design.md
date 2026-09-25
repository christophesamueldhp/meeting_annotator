# Speech-to-Text Accuracy & Performance Benchmark Design Spec

- **Date**: 2026-08-10
- **Status**: Approved
- **Target Feature**: STT Accuracy & Latency Benchmarking (`WER`, `CER`, `RTF`)

---

## 1. Overview
The goal of this feature is to establish a standardized, repeatable benchmark framework for evaluating Speech-to-Text (STT) accuracy and latency in the `meeting_annotator` project.

It measures:
- **Word Error Rate (WER)** %
- **Character Error Rate (CER)** %
- **Real-Time Factor (RTF)** (Processing speed relative to audio duration)

The benchmark runner tests both **Local Faster-Whisper** (`LocalWhisperService`) and **Deepgram Cloud STT** (`DeepgramStreamingService`).

---

## 2. Architecture & Components

### 2.1 Metrics Calculation Engine (`tests/metrics.py`)
- `normalize_text(text: str) -> str`: Normalizes text by converting to lowercase, stripping punctuation, and compressing consecutive spaces.
- `calculate_wer(reference: str, hypothesis: str) -> float`: Calculates Word Error Rate using Levenshtein edit distance over word tokens.
- `calculate_cer(reference: str, hypothesis: str) -> float`: Calculates Character Error Rate using Levenshtein edit distance over character sequences.

### 2.2 Dataset Management & Audio Synthesizer (`tests/benchmark_data/`)
- `samples.json`: Defines benchmark audio ground truth test cases in Indonesian (`id`), English (`en`), and Bilingual (`id-en` code-switching).
- Audio Generation Utility: Generates or uses standard 16kHz mono PCM WAV test files matching the exact format expected by `LocalWhisperService` and `DeepgramStreamingService`.

### 2.3 Benchmark CLI Runner (`tests/bench_stt.py`)
- Evaluates test cases across available STT engines.
- Outputs console results formatted as an ASCII table and saves structured results to `tests/benchmark_results.json`.

---

## 3. Success Criteria
1. Running `python -m tests.bench_stt` completes cleanly without errors.
2. Accurately reports WER %, CER %, and execution RTF for all configured test samples.
3. Automatically skips Deepgram Cloud testing gracefully if `DEEPGRAM_API_KEY` is not present in `.env`, while still completing Local Whisper evaluation.
