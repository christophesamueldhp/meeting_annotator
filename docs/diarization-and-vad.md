# Speaker Diarization & VAD Technical Deep Dive

Document Version: 1.0.0  
Last Updated: 2026-08-10

---

## 1. Introduction

Real-time speaker diarization ("who spoke when") presents significant engineering challenges due to local acoustic fragmentation and *identity flickering* (unstable speaker label switching). This document details the technical implementation of our offline dynamic speaker diarization engine (`LocalSpeakerDiarizer`) and Voice Activity Detection (`VADService`).

---

## 2. Voice Activity Detection (VAD) & Utterance Boundary Filtering

### 2.1 Dual-Stage VAD Filtering
1. **Stage 1 (RMS Decibel Energy Check)**:
   Computes root-mean-square (RMS) energy in decibels for each incoming audio frame:
   $$\text{RMS}_{dB} = 20 \cdot \log_{10}\left(\sqrt{\frac{1}{N} \sum_{i=1}^{N} x_i^2} + 10^{-12}\right)$$
   Frames below threshold (default: `-45.0 dB`) are immediately classified as silence, bypassing GPU/ASR compute.

2. **Stage 2 (Silero Neural VAD)**:
   If RMS energy exceeds threshold, the chunk is evaluated by Silero VAD (PyTorch model) to confirm human speech probabilities ($p_{speech} > 0.5$).

### 2.2 Utterance Boundary Detector
To prevent fragmented transcript outputs, `VADService.check_utterance_boundary()` tracks continuous silence after active speech:
- Maintains a running silence timer $\tau_{silence}$.
- If $\tau_{silence} \ge 500\text{ ms}$, an utterance boundary is declared.
- The audio buffer is flushed to STT engine, producing a locked `is_final: True` transcript segment.

---

## 3. Offline Incremental Cosine-Distance Diarization

### 3.1 Feature Vector Extraction
From 16kHz mono 16-bit PCM audio chunks, `LocalSpeakerDiarizer` extracts a normalized log-spectral energy feature vector $v \in \mathbb{R}^{K}$ ($K=24$ log-spaced frequency bands):

1. Compute FFT magnitude spectrum $|X(f)| = |\mathcal{F}\{x(t)\}|$.
2. Calculate average magnitude across $K$ log-spaced frequency bins.
3. Apply log compression $f_k = \log(1 + \text{mean}(|X(f)|_k))$.
4. Normalize to unit norm:
   $$v = \frac{f}{\|f\|_2}$$

### 3.2 Dynamic Cosine Distance Clustering Algorithm

Given active speaker centroids $\mathcal{C} = \{c_1, c_2, \dots, c_M\}$, the cosine distance between input vector $v$ and centroid $c_i$ is computed as:
$$d(v, c_i) = 1.0 - (v \cdot c_i)$$

#### Decision Logic:
```text
1. If C is empty:
     Assign v to new Speaker 0 (c_0 = v).

2. Else:
     Compute min_distance = min_{i} d(v, c_i) and best_id = argmin_{i} d(v, c_i).

     If min_distance > delta_new (threshold 0.35):
         Dynamic Speaker Discovery: Create new Speaker N+1 (c_{N+1} = v).
     Else:
         Assign frame to Speaker best_id.
         Update centroid: c_{best_id} = alpha * c_{best_id} + (1 - alpha) * v
         Re-normalize c_{best_id} = c_{best_id} / ||c_{best_id}||_2
```

---

## 4. Anti Identity Flickering & UI Synchronization

To maintain clean display annotations:
- **Interim Preview**: Interim hypotheses do not modify speaker centroids or locked transcript history.
- **Retroactive Speaker Mapping**: When users customize a speaker label (e.g. `Speaker 0` $\rightarrow$ `Budi (PM)`), the system retroactively updates all historical segments and re-triggers AI annotation generation with updated speaker context.
