# Real-Time Meeting Annotator - System Architecture

Document Version: 1.0.0  
Last Updated: 2026-08-10

---

## 1. Overview

The **Real-Time Meeting Annotator** is a high-performance, low-latency audio processing system designed to transcribe streaming speech-to-text (STT), identify and differentiate multiple speakers (*Speaker Diarization*), and generate structured AI meeting notes (Minutes of Meeting, Executive Briefs, Sprint Retrospectives) live via Google Gemini AI.

The system supports two deployment modes:
1. **Online Mode (MaaS - Model-as-a-Service)**: Streams audio via WebSocket to cloud providers like Deepgram (Nova-2 / Nova-3) for ultra-low latency (<300ms) transcription and multi-speaker diarization.
2. **Offline Mode (Local Processing)**: Runs 100% locally on user hardware using CTranslate2-optimized `Faster-Whisper` for STT and an incremental Cosine-Similarity Clustering engine for dynamic speaker diarization, ensuring total data privacy.

---

## 2. Real-Time Data Pipeline Architecture

```mermaid
graph TD
    A[Microphone / Audio Stream] -->|16kHz 16-bit Mono PCM| B[Audio Chunker & VAD Engine]
    B -->|Active Speech Chunks| C[STT & Speaker Diarization Pipeline]
    
    subgraph "Processing Modes"
        C -->|Cloud Mode| D[Deepgram WebSocket MaaS]
        C -->|Offline Mode| E[Faster-Whisper STT]
        C -->|Offline Mode| F[Incremental Cosine Diarizer]
    End

    D --> G[Temporal Alignment & Fusion Layer]
    E --> G
    F --> G

    G -->|Interim Preview| H[Frontend WebSocket Manager]
    G -->|Locked Final Utterance| H
    H -->|Every 3 Final Segments| I[Google Gemini AI Annotator]
    I -->|Structured JSON MoM| H
    H --> J[React Live Dashboard]
```

---

## 3. Core Architectural Components

### 3.1 Audio Ingestion & Frame Chunker
- **Sample Rate**: 16,000 Hz (16 kHz), 16-bit signed PCM, Mono channel.
- **Micro-buffering**: Audio is captured via browser `AudioWorkletNode` in 100ms – 200ms frames and streamed continuously over WebSocket (`/ws/meeting`).

### 3.2 Voice Activity Detection (VAD) & Utterance Boundary Detector
- Filter out background noise and silence intervals using RMS decibel checking and Silero VAD.
- **Utterance Boundary Rule**: Tracks continuous silence duration after active speech. When silence exceeds **>500ms**, the system triggers end-of-utterance, locks the current transcript buffer into `is_final: True`, and resets audio buffering.

### 3.3 Dynamic Speaker Diarization Engine
- **Cloud Mode**: Leverages Deepgram Nova-2 multi-speaker word-level diarization timestamps.
- **Offline Mode**: Uses `LocalSpeakerDiarizer` which extracts normalized log-spectral energy feature vectors ($v$) from incoming PCM frames and compares them against running speaker cluster centroids ($c_i$) using **Cosine Distance**:
  $$d(v, c_i) = 1.0 - \frac{v \cdot c_i}{\|v\| \|c_i\|}$$
  - If $\min d(v, c_i) > \delta_{new}$ (threshold 0.35), a new speaker ID (`Speaker N+1`) is registered automatically.
  - If $\min d(v, c_i) \le \delta_{new}$, the frame is assigned to the nearest speaker and centroid is updated via Exponential Moving Average ($\alpha = 0.85$).

### 3.4 Temporal Alignment & Fusion Layer
- Matches STT word-level timestamps ($t_{start}, t_{end}$) with diarization speaker boundaries using Intersection over Union (IoU).
- Groups contiguous words from the same speaker into readable conversational utterances.

### 3.5 Interim vs Final Result Strategy (Anti Identity Flickering)
- **Interim Results (`is_final: False`)**: Transmitted to frontend for immediate live text preview styling (italicized / translucent) without altering locked transcript history.
- **Final Results (`is_final: True`)**: Committed permanently to `transcript_history`. Speaker labels are locked to prevent label flickering (*identity drift*).

### 3.6 Gemini AI Live Meeting Annotator
- Evaluates accumulated transcript history every 3 new final segments.
- Uses `google-genai` SDK with `gemini-2.5-flash` (with fallback to `gemini-2.0-flash`) in `application/json` mode.
- Generates structured outputs for multiple meeting templates:
  - **Formal MoM**: Agenda, Executive Summary, Action Items, Key Decisions.
  - **Executive Brief**: 3-paragraph summary, Strategic Takeaways, Business Impact.
  - **Sprint Retrospective**: What went well, What to improve, Action items.
  - **General Summary**: Concise discussion points and action items.

---

## 4. Technology Stack

| Layer | Technology |
| :--- | :--- |
| **Backend Framework** | FastAPI (Python 3.9+) |
| **Real-Time Transport** | WebSockets (`/ws/meeting`) |
| **Cloud STT & Diarization** | Deepgram Nova-2 Streaming API |
| **Offline Local STT** | Faster-Whisper (CTranslate2 INT8/FP16) |
| **Offline Diarization** | NumPy Spectral Cosine-Distance Clustering |
| **AI Summarization** | Google GenAI SDK (`gemini-2.5-flash`) |
| **Frontend UI** | React 19 + Vite + Vanilla CSS |
