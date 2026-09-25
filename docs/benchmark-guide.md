# STT Benchmark & Performance Evaluation Guide

Document Version: 1.0.0  
Last Updated: 2026-08-10

---

## 1. Overview

The `tests/bench_stt.py` benchmark utility evaluates Automatic Speech Recognition (ASR) accuracy and processing latency for the Meeting Annotator system. 

It measures three core performance metrics:
1. **Word Error Rate (WER %)**
2. **Character Error Rate (CER %)**
3. **Real-Time Factor (RTF)**

---

## 2. Benchmark Metrics Definitions

### 2.1 Word Error Rate (WER)
Calculates edit distance (substitutions $S$, deletions $D$, insertions $I$) between normalized reference text $R$ and hypothesis text $H$:
$$\text{WER} = \frac{S + D + I}{N_{words}} \times 100\%$$

### 2.2 Character Error Rate (CER)
Measures character-level edit distance, providing precise accuracy evaluation for languages with agglutinative structure (such as Indonesian):
$$\text{CER} = \frac{S_{char} + D_{char} + I_{char}}{N_{chars}} \times 100\%$$

### 2.3 Real-Time Factor (RTF)
Measures inference processing speed relative to audio duration:
$$\text{RTF} = \frac{\text{Processing Time (seconds)}}{\text{Audio Duration (seconds)}}$$
- $\text{RTF} < 1.0$: Inference is faster than real-time.
- $\text{RTF} < 0.3$: Ideal for low-latency streaming applications.

---

## 3. Running Benchmarks On-Demand

To prevent storing heavy dataset files (~134MB parquet/zip/wav) inside the repository, the benchmark suite utilizes **lightweight synthetic audio generation** in temporary directories on-the-fly.

### 3.1 Execute Benchmark Runner
Run benchmark via command line:
```bash
python3 tests/bench_stt.py
```

To limit maximum test samples:
```bash
python3 tests/bench_stt.py --max 3
```

---

## 4. Benchmark Report Output Example

```text
====================================================================================================
                             STT ACCURACY & PERFORMANCE BENCHMARK REPORT
====================================================================================================
SAMPLE ID              | ENGINE                 | LANG | DUR(s) | TIME(s) | RTF    | WER(%)  | CER(%) 
----------------------------------------------------------------------------------------------------
sample_id_01           | Local Faster-Whisper   | id   | 3.0    | 0.421   | 0.140  | 0.00    | 0.00   
sample_en_01           | Local Faster-Whisper   | en   | 3.0    | 0.385   | 0.128  | 0.00    | 0.00   
sample_bilingual_01    | Local Faster-Whisper   | id   | 3.0    | 0.410   | 0.137  | 0.00    | 0.00   
----------------------------------------------------------------------------------------------------
AVG EN                 |                        | en   |        |         | 0.128  | 0.00    | 0.00   
AVG ID                 |                        | id   |        |         | 0.138  | 0.00    | 0.00   
====================================================================================================
```
