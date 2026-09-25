# Developer & Setup Guide - Meeting Annotator

Document Version: 1.0.0  
Last Updated: 2026-08-10

---

## 1. Prerequisites

Before installing, ensure your system meets the following requirements:
- **Node.js**: v18.0.0 or higher
- **Python**: v3.9.0 or higher
- **FFmpeg** *(Optional, required for audio file uploads in non-WAV formats)*: Installed and accessible on system `PATH`.
- **GPU Driver & CUDA** *(Optional, for hardware-accelerated local Faster-Whisper)*.

---

## 2. Installation & Environment Configuration

### 2.1 Clone Repository & Setup Virtual Environment
```bash
cd /Users/christophesamueldhp/Desktop/Project/meeting_annotator

# Sync virtual environment and backend dependencies with uv
uv sync
```

### 2.2 Install Frontend Dependencies
```bash
cd frontend
npm install
```

### 2.3 Environment Variables Configuration (`.env`)
Create a `.env` file in the project root directory:

```env
PROJECT_NAME="Live Meeting Annotator"
VERSION="1.0.0"

# Processing Mode: "cloud" (Deepgram + Gemini) or "local" (Faster-Whisper)
MODEL_MODE="cloud"

# Supported Primary Language: 'id' (Indonesian) or 'en' (English)
PRIMARY_LANGUAGE="id"

# API Keys
DEEPGRAM_API_KEY="your_deepgram_api_key_here"
GEMINI_API_KEY="your_gemini_api_key_here"
```

---

## 3. Running the Application

### 3.1 Start Backend Server (FastAPI)
Run Uvicorn server from project root:
```bash
cd /Users/christophesamueldhp/Desktop/Project/meeting_annotator
uv run python backend/run.py
```
The backend server starts on `http://127.0.0.1:8000`.  
API Documentation (Swagger UI) is available at `http://127.0.0.1:8000/docs`.

### 3.2 Start Frontend Dev Server (Vite)
Run Vite dev server from `frontend/`:
```bash
cd frontend
npm run dev
```
Open your browser at `http://localhost:3000`.

---

## 4. API & WebSocket Endpoint Specifications

### 4.1 Live Streaming WebSocket (`/ws/meeting`)
- **URL**: `ws://127.0.0.1:8000/ws/meeting`
- **Incoming Binary Frames**: Send raw 16kHz mono 16-bit PCM audio chunks (arraybuffer).
- **Incoming Text Commands (JSON)**:
  - `PING`: `{"type": "PING"}`
  - `RENAME_SPEAKER`: `{"type": "RENAME_SPEAKER", "data": {"raw_name": "Speaker 0", "custom_name": "Budi"}}`
  - `SET_TEMPLATE`: `{"type": "SET_TEMPLATE", "data": {"template": "formal_mom"}}`
  - `UPDATE_CONFIG`: `{"type": "UPDATE_CONFIG", "data": {"mode": "cloud", "language": "id", "deepgram_api_key": "...", "gemini_api_key": "..."}}`
  - `REQUEST_ANNOTATION`: `{"type": "REQUEST_ANNOTATION", "data": {}}`

- **Outgoing Events (JSON)**:
  - `CONNECTED`: Connection status and active mode.
  - `AUDIO_LEVEL`: Live volume level in decibels (`{"db": -24.5}`).
  - `TRANSCRIPT_UPDATE`: Live transcript segment payload:
    ```json
    {
      "type": "TRANSCRIPT_UPDATE",
      "data": {
        "segment": { "id": 1, "speaker": "Budi", "transcript": "Halo semuanya", "is_final": true },
        "interim_segment": { "speaker": "Budi", "transcript": "Halo...", "is_final": false },
        "all_segments": [...]
      }
    }
    ```
  - `ANNOTATION_UPDATE`: Live AI meeting notes JSON payload.

### 4.2 Rest API Endpoints

#### `POST /api/meeting/export/markdown`
Exports transcript and annotations to `.md` file download.

#### `POST /api/meeting/export/json`
Exports full meeting state to `.json` file download.

#### `POST /api/meeting/upload-transcribe`
Uploads audio file (`.wav`, `.mp3`, `.m4a`) for offline batch transcription and AI annotation generation.

---

## 5. Running Test Suite

Execute Python backend test suite with `pytest`:
```bash
uv run python -m pytest tests/
```
