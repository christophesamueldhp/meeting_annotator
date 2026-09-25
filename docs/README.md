# Real-Time Meeting Annotator Documentation

Welcome to the documentation for **Real-Time Meeting Annotator**.

## Table of Contents

1. [Architecture Overview](file:///Users/christophesamueldhp/Desktop/Project/meeting_annotator/docs/architecture.md)
   - Real-time audio pipeline design (Online MaaS vs Offline Local GPU).
   - Micro-buffering, VAD filtering, temporal alignment, and Gemini AI integration.

2. [Setup & Developer Guide](file:///Users/christophesamueldhp/Desktop/Project/meeting_annotator/docs/setup-and-usage.md)
   - Prerequisites, installation, environment configuration (`.env`).
   - Running FastAPI backend & Vite React frontend.
   - REST API and WebSocket (`/ws/meeting`) specs.

3. [Speaker Diarization & VAD Technical Deep Dive](file:///Users/christophesamueldhp/Desktop/Project/meeting_annotator/docs/diarization-and-vad.md)
   - Dual-stage VAD & 500ms utterance boundary detection.
   - Offline Log-Spectral feature extraction and Cosine Distance Clustering ($\delta_{new} = 0.35$).
   - Anti identity flickering & speaker label mapping strategy.

4. [Benchmark & Performance Evaluation Guide](file:///Users/christophesamueldhp/Desktop/Project/meeting_annotator/docs/benchmark-guide.md)
   - Evaluation metrics: WER, CER, RTF.
   - Running lightweight on-demand benchmark runner (`tests/bench_stt.py`).
