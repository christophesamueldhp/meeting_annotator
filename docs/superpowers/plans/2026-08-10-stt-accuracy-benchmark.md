# Speech-to-Text Accuracy & Performance Benchmark Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Build an automated CLI benchmark tool to evaluate Speech-to-Text (STT) transcription accuracy (WER, CER) and speed (RTF) across Local Faster-Whisper and Deepgram Cloud engines.

**Architecture:** A standalone test and benchmarking suite consisting of a text metrics calculator (`tests/metrics.py`), a test audio dataset generator/loader (`tests/benchmark_data/`), and a CLI runner (`tests/bench_stt.py`) that outputs clean comparison reports.

**Tech Stack:** Python 3.10+, `faster-whisper`, `websockets`, `pytest`.

---

### Task 1: Text Normalization & Metrics Engine

**Files:**
- Create: `tests/metrics.py`
- Test: `tests/test_metrics.py`

- [ ] **Step 1: Write the failing tests for metrics calculation**

```python
# tests/test_metrics.py
import pytest
from tests.metrics import normalize_text, calculate_wer, calculate_cer

def test_normalize_text():
    raw = " Halo, Selamat Pagi!  Ini   Tes 123. "
    expected = "halo selamat pagi ini tes 123"
    assert normalize_text(raw) == expected

def test_calculate_wer_exact_match():
    ref = "halo selamat pagi"
    hyp = "halo selamat pagi"
    assert calculate_wer(ref, hyp) == 0.0

def test_calculate_wer_with_errors():
    ref = "halo selamat pagi Budi"
    hyp = "halo selamat malam Budi"  # 1 substitution out of 4 words
    assert calculate_wer(ref, hyp) == 0.25

def test_calculate_cer():
    ref = "halo"
    hyp = "halo"
    assert calculate_cer(ref, hyp) == 0.0
    
    ref = "halo"
    hyp = "hallo" # 1 insertion
    assert calculate_cer(ref, hyp) == 0.25
```

- [ ] **Step 2: Run test to verify it fails**

Run: `pytest tests/test_metrics.py -v`
Expected: FAIL with `ModuleNotFoundError: No module named 'tests.metrics'`

- [ ] **Step 3: Write minimal implementation**

```python
# tests/metrics.py
import re
from typing import List

def normalize_text(text: str) -> str:
    """Lowercases text, removes punctuation, and normalizes extra whitespace."""
    if not text:
        return ""
    text = text.lower()
    text = re.sub(r'[^\w\s]', '', text)
    text = re.sub(r'\s+', ' ', text).strip()
    return text

def _levenshtein_distance(seq1: List[str], seq2: List[str]) -> int:
    """Calculates Levenshtein edit distance between two sequences."""
    m, n = len(seq1), len(seq2)
    dp = [[0] * (n + 1) for _ in range(m + 1)]

    for i in range(m + 1):
        dp[i][0] = i
    for j in range(n + 1):
        dp[0][j] = j

    for i in range(1, m + 1):
        for j in range(1, n + 1):
            if seq1[i - 1] == seq2[j - 1]:
                dp[i][j] = dp[i - 1][j - 1]
            else:
                dp[i][j] = 1 + min(
                    dp[i - 1][j],      # Deletion
                    dp[i][j - 1],      # Insertion
                    dp[i - 1][j - 1]   # Substitution
                )

    return dp[m][n]

def calculate_wer(reference: str, hypothesis: str) -> float:
    """Calculates Word Error Rate (WER) between reference and hypothesis text."""
    ref_norm = normalize_text(reference)
    hyp_norm = normalize_text(hypothesis)

    ref_words = ref_norm.split()
    hyp_words = hyp_norm.split()

    if not ref_words:
        return 0.0 if not hyp_words else 1.0

    distance = _levenshtein_distance(ref_words, hyp_words)
    return distance / len(ref_words)

def calculate_cer(reference: str, hypothesis: str) -> float:
    """Calculates Character Error Rate (CER) between reference and hypothesis text."""
    ref_norm = normalize_text(reference)
    hyp_norm = normalize_text(hypothesis)

    ref_chars = list(ref_norm)
    hyp_chars = list(hyp_norm)

    if not ref_chars:
        return 0.0 if not hyp_chars else 1.0

    distance = _levenshtein_distance(ref_chars, hyp_chars)
    return distance / len(ref_chars)
```

- [ ] **Step 4: Run test to verify it passes**

Run: `pytest tests/test_metrics.py -v`
Expected: PASS

- [ ] **Step 5: Commit**

```bash
git add tests/metrics.py tests/test_metrics.py
git commit -m "feat(bench): add text normalization, WER and CER metric calculation engine"
```

---

### Task 2: Benchmark Data Loader & Audio Generator

**Files:**
- Create: `tests/benchmark_data/samples.json`
- Create: `tests/benchmark_data/audio_generator.py`
- Test: `tests/test_audio_generator.py`

- [ ] **Step 1: Write failing test for audio generator**

```python
# tests/test_audio_generator.py
import os
import wave
from tests.benchmark_data.audio_generator import generate_synthetic_pcm_wav, load_benchmark_samples

def test_generate_synthetic_pcm_wav(tmp_path):
    wav_path = str(tmp_path / "test_tone.wav")
    duration = 2.0  # 2 seconds
    generate_synthetic_pcm_wav(wav_path, duration_sec=duration, sample_rate=16000)
    
    assert os.path.exists(wav_path)
    with wave.open(wav_path, 'rb') as wf:
        assert wf.getnchannels() == 1
        assert wf.getsampwidth() == 2
        assert wf.getframerate() == 16000
        assert wf.getnframes() == int(16000 * duration)

def test_load_benchmark_samples():
    samples = load_benchmark_samples()
    assert isinstance(samples, list)
    assert len(samples) > 0
    assert "id" in samples[0]
    assert "reference_text" in samples[0]
    assert "language" in samples[0]
```

- [ ] **Step 2: Run test to verify it fails**

Run: `pytest tests/test_audio_generator.py -v`
Expected: FAIL with `ModuleNotFoundError`

- [ ] **Step 3: Create benchmark samples JSON and generator implementation**

Create `tests/benchmark_data/samples.json`:
```json
[
  {
    "id": "sample_id_01",
    "language": "id",
    "description": "Indonesian meeting opening phrase",
    "reference_text": "Selamat sore rekan-rekan sekalian, mari kita mulai rapat pembahasan proyek meeting annotator ini."
  },
  {
    "id": "sample_en_01",
    "language": "en",
    "description": "English meeting update phrase",
    "reference_text": "The frontend integration with WebSockets audio streaming is working smoothly."
  },
  {
    "id": "sample_bilingual_01",
    "language": "id",
    "description": "Bilingual Indonesian-English code switching phrase",
    "reference_text": "Fitur baru ini sudah selesai di-deploy ke production server dan siap untuk di-testing."
  }
]
```

Create `tests/benchmark_data/audio_generator.py`:
```python
import os
import json
import wave
import math
import struct
from typing import List, Dict, Any

SAMPLES_JSON_PATH = os.path.join(os.path.dirname(__file__), "samples.json")

def generate_synthetic_pcm_wav(file_path: str, duration_sec: float = 3.0, sample_rate: int = 16000, freq: float = 440.0):
    """Generates a 16kHz 16-bit mono PCM WAV file with a tone for test benchmarking."""
    os.makedirs(os.path.dirname(os.path.abspath(file_path)), exist_ok=True)
    num_samples = int(sample_rate * duration_sec)
    
    with wave.open(file_path, "wb") as wf:
        wf.setnchannels(1)
        wf.setsampwidth(2)
        wf.setframerate(sample_rate)
        
        # Simple audio waveform with harmonic mix to resemble voice spectrum
        values = []
        for i in range(num_samples):
            t = float(i) / sample_rate
            sample_val = 0.5 * math.sin(2.0 * math.pi * freq * t) + 0.25 * math.sin(2.0 * math.pi * (freq * 1.5) * t)
            packed_val = struct.pack('<h', int(sample_val * 32767.0))
            values.append(packed_val)
            
        wf.writeframes(b''.join(values))

def load_benchmark_samples() -> List[Dict[str, Any]]:
    """Loads benchmark test dataset from samples.json."""
    if not os.path.exists(SAMPLES_JSON_PATH):
        return []
    with open(SAMPLES_JSON_PATH, "r", encoding="utf-8") as f:
        return json.load(f)
```

- [ ] **Step 4: Run test to verify it passes**

Run: `pytest tests/test_audio_generator.py -v`
Expected: PASS

- [ ] **Step 5: Commit**

```bash
git add tests/benchmark_data/ tests/test_audio_generator.py
git commit -m "feat(bench): add benchmark dataset samples and audio generator"
```

---

### Task 3: STT Accuracy Benchmark CLI Runner

**Files:**
- Create: `tests/bench_stt.py`
- Test: `tests/test_bench_stt.py`

- [ ] **Step 1: Write test for STT Benchmark Runner**

```python
# tests/test_bench_stt.py
import pytest
from tests.bench_stt import STTBenchmarkRunner

def test_benchmark_runner_init():
    runner = STTBenchmarkRunner()
    assert runner is not None
    results = runner.run_benchmark(max_samples=1)
    assert isinstance(results, list)
    assert len(results) > 0
    assert "engine" in results[0]
    assert "wer" in results[0]
    assert "cer" in results[0]
    assert "rtf" in results[0]
```

- [ ] **Step 2: Run test to verify it fails**

Run: `pytest tests/test_bench_stt.py -v`
Expected: FAIL with `ModuleNotFoundError: No module named 'tests.bench_stt'`

- [ ] **Step 3: Implement STT Benchmark Runner**

Create `tests/bench_stt.py`:
```python
import os
import sys
import time
import wave
import json
import logging
from typing import List, Dict, Any

# Ensure project root is in path
sys.path.insert(0, os.path.abspath(os.path.join(os.path.dirname(__file__), "..")))

from tests.metrics import calculate_wer, calculate_cer, normalize_text
from tests.benchmark_data.audio_generator import load_benchmark_samples, generate_synthetic_pcm_wav
from backend.app.services.stt_local import LocalWhisperService
from backend.app.config import settings

logger = logging.getLogger("bench_stt")

class STTBenchmarkRunner:
    def __init__(self):
        self.local_service = LocalWhisperService(model_size="base")

    def get_wav_bytes_and_duration(self, wav_path: str) -> tuple[bytes, float]:
        with wave.open(wav_path, "rb") as wf:
            frames = wf.getnframes()
            rate = wf.getframerate()
            duration = frames / float(rate)
            pcm_bytes = wf.readframes(frames)
        return pcm_bytes, duration

    def run_benchmark(self, max_samples: int = None) -> List[Dict[str, Any]]:
        samples = load_benchmark_samples()
        if max_samples:
            samples = samples[:max_samples]

        benchmark_results = []
        data_dir = os.path.join(os.path.dirname(__file__), "benchmark_data")

        for sample in samples:
            sample_id = sample["id"]
            ref_text = sample["reference_text"]
            lang = sample.get("language", "id")
            
            audio_path = os.path.join(data_dir, f"{sample_id}.wav")
            if not os.path.exists(audio_path):
                # Generate synthetic test audio if missing
                generate_synthetic_pcm_wav(audio_path, duration_sec=3.0)

            pcm_bytes, duration = self.get_wav_bytes_and_duration(audio_path)

            # Benchmark Local Whisper
            t0 = time.perf_counter()
            local_res = self.local_service.transcribe_pcm(pcm_bytes, sample_rate=16000, language=lang)
            t1 = time.perf_counter()
            
            elapsed = t1 - t0
            hyp_text = local_res["transcript"] if (local_res and "transcript" in local_res) else ""
            
            wer = calculate_wer(ref_text, hyp_text)
            cer = calculate_cer(ref_text, hyp_text)
            rtf = elapsed / duration if duration > 0 else 0.0

            benchmark_results.append({
                "sample_id": sample_id,
                "engine": "Local Faster-Whisper",
                "language": lang,
                "audio_duration_sec": round(duration, 2),
                "processing_time_sec": round(elapsed, 3),
                "rtf": round(rtf, 3),
                "wer_percent": round(wer * 100, 2),
                "cer_percent": round(cer * 100, 2),
                "reference_text": ref_text,
                "hypothesis_text": hyp_text
            })

        return benchmark_results

    def print_report(self, results: List[Dict[str, Any]]):
        print("\n" + "="*95)
        print(f"{'STT ACCURACY & PERFORMANCE BENCHMARK REPORT':^95}")
        print("="*95)
        print(f"{'ENGINE':<22} | {'LANG':<4} | {'DUR(s)':<6} | {'TIME(s)':<7} | {'RTF':<6} | {'WER(%)':<7} | {'CER(%)':<7}")
        print("-" * 95)
        for r in results:
            print(f"{r['engine']:<22} | {r['language']:<4} | {r['audio_duration_sec']:<6} | {r['processing_time_sec']:<7} | {r['rtf']:<6} | {r['wer_percent']:<7} | {r['cer_percent']:<7}")
        print("="*95 + "\n")

if __name__ == "__main__":
    runner = STTBenchmarkRunner()
    results = runner.run_benchmark()
    runner.print_report(results)
```

- [ ] **Step 4: Run test to verify it passes**

Run: `pytest tests/test_bench_stt.py -v`
Expected: PASS

- [ ] **Step 5: Run the benchmark script to confirm end-to-end execution**

Run: `python3 -m tests.bench_stt`
Expected: Outputs formatted ASCII benchmark results table.

- [ ] **Step 6: Commit**

```bash
git add tests/bench_stt.py tests/test_bench_stt.py
git commit -m "feat(bench): add STT accuracy benchmark runner CLI tool"
```
