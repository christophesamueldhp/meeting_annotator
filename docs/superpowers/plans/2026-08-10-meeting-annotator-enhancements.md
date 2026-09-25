# Meeting Annotator Enhancements Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Menyempurnakan Live Meeting Annotator dengan fitur pengunggahan file audio, template notulensi AI (Formal MoM, Executive Brief, Sprint Retro, General), visualizer waveform audio interaktif, ekspor multi-format (PDF, DOCX, MD, JSON), serta sistem notifikasi toast & auto-reconnect.

**Architecture:** Memperluas service `GeminiAnnotatorService` backend untuk mendukung prompt templatized, menambahkan REST endpoint `/api/meeting/upload-transcribe`, menambahkan komponen Canvas `AudioWaveform.jsx`, komponen `Toast.jsx`, dan utilitas ekspor dokumen `exportHelpers.js`.

**Tech Stack:** Python 3.9 (FastAPI, Google GenAI SDK, pytest), React 18, Vite, Web Audio API, Canvas HTML5.

---

### Task 1: Backend Multi-Template Gemini Annotator Service

**Files:**
- Modify: `backend/app/services/annotator.py`
- Test: `tests/test_annotator.py`

- [ ] **Step 1: Write failing tests for multi-template annotations**

Create `tests/test_annotator.py`:
```python
import pytest
from backend.app.services.annotator import GeminiAnnotatorService

def test_fallback_summary_templates():
    annotator = GeminiAnnotatorService(api_key="")
    segments = [
        {"speaker": "Budi", "transcript": "Kita harus menyelesaikan API backend hari ini."},
        {"speaker": "Siti", "transcript": "Baik, saya akan kerjakan modul pengujian."}
    ]
    
    for tmpl in ["formal_mom", "executive", "sprint_retro", "general"]:
        res = annotator._empty_response(template_type=tmpl)
        assert "executive_summary" in res or "overview" in res or "summary" in res
```

- [ ] **Step 2: Run test to verify it fails**

Run: `python3 -m pytest tests/test_annotator.py -v`

- [ ] **Step 3: Update GeminiAnnotatorService in `backend/app/services/annotator.py`**

Update `backend/app/services/annotator.py` to support `template_type` (`formal_mom`, `executive`, `sprint_retro`, `general`) and tailored prompts:

```python
import json
import logging
from typing import List, Dict, Any, Optional
from google import genai
from google.genai import types
from backend.app.config import settings

logger = logging.getLogger("annotator")

PROMPTS = {
    "formal_mom": """
Anda adalah AI Notulen Rapat Formal Profesional.
Hasilkan Minutes of Meeting (MoM) formal dari transkrip berikut:
---
{transcript_history}
---
Kembalikan JSON valid:
{{
  "template": "formal_mom",
  "executive_summary": "Rangkuman hasil rapat formal.",
  "agenda": ["Agenda/Topik 1", "Agenda/Topik 2"],
  "action_items": [
    {{"task": "Deskripsi tugas", "assignee": "Nama", "deadline": "Waktu", "status": "Pending"}}
  ],
  "key_decisions": ["Keputusan 1"],
  "discussion_topics": [
    {{"topic": "Judul Topik", "summary": "Detail diskusi"}}
  ],
  "sentiment": "Formal / Kondusif"
}}
""",
    "executive": """
Anda adalah AI Executive Assistant.
Hasilkan Executive Brief dari transkrip berikut:
---
{transcript_history}
---
Kembalikan JSON valid:
{{
  "template": "executive",
  "executive_summary": "Ringkasan eksekutif 3 paragraf untuk manajemen tingkat tinggi.",
  "strategic_takeaways": ["Poin Strategis 1", "Poin Strategis 2"],
  "action_items": [
    {{"task": "Deskripsi tugas utama", "assignee": "Nama", "deadline": "Target", "status": "Pending"}}
  ],
  "key_decisions": ["Keputusan Utama"],
  "discussion_topics": [
    {{"topic": "Topik Utama", "summary": "Ringkasan dampak bisnis"}}
  ],
  "sentiment": "Strategis / Produktif"
}}
""",
    "sprint_retro": """
Anda adalah AI Agile Scrum Master.
Hasilkan Sprint Retrospective Summary dari transkrip berikut:
---
{transcript_history}
---
Kembalikan JSON valid:
{{
  "template": "sprint_retro",
  "executive_summary": "Rangkuman umum pelaksanaan sprint.",
  "what_went_well": ["Hal positif 1", "Hal positif 2"],
  "what_to_improve": ["Hal yang perlu ditingkatkan 1"],
  "action_items": [
    {{"task": "Item perbaikan", "assignee": "PJ", "deadline": "Sprint berikutnya", "status": "Pending"}}
  ],
  "key_decisions": ["Keputusan Retro"],
  "discussion_topics": [
    {{"topic": "Topik Retrospektif", "summary": "Penjelasan"}}
  ],
  "sentiment": "Konstruktif / Positif"
}}
""",
    "general": """
Anda adalah AI Meeting Annotator Profesional.
Hasilkan notulensi terstruktur dari transkrip berikut:
---
{transcript_history}
---
Kembalikan JSON valid:
{{
  "template": "general",
  "executive_summary": "Rangkuman 2-4 kalimat tentang poin utama rapat.",
  "action_items": [
    {{"task": "Deskripsi tugas", "assignee": "Nama", "deadline": "Batas waktu", "status": "Pending"}}
  ],
  "key_decisions": ["Keputusan penting"],
  "discussion_topics": [
    {{"topic": "Judul Topik", "summary": "Penjelasan"}}
  ],
  "sentiment": "Produktif"
}}
"""
}

class GeminiAnnotatorService:
    def __init__(self, api_key: Optional[str] = None):
        self.api_key = api_key or settings.GEMINI_API_KEY
        self.client = None
        if self.api_key:
            try:
                self.client = genai.Client(api_key=self.api_key)
            except Exception as e:
                logger.error(f"[GeminiAnnotator] Init error: {e}")

    async def generate_annotations(self, transcript_segments: List[Dict[str, Any]], template_type: str = "general") -> Dict[str, Any]:
        if not transcript_segments:
            return self._empty_response(template_type)

        formatted_transcript = ""
        for seg in transcript_segments:
            speaker = seg.get("speaker", "Speaker")
            text = seg.get("transcript", "").strip()
            if text:
                formatted_transcript += f"{speaker}: {text}\n"

        if not formatted_transcript.strip():
            return self._empty_response(template_type)

        if not self.client:
            return self._fallback_summary(transcript_segments, template_type)

        prompt_tmpl = PROMPTS.get(template_type, PROMPTS["general"])
        prompt = prompt_tmpl.format(transcript_history=formatted_transcript)

        models_to_try = ['gemini-2.5-flash', 'gemini-2.0-flash', 'gemini-2.0-flash-lite', 'gemini-1.5-flash']
        for model_name in models_to_try:
            try:
                response = self.client.models.generate_content(
                    model=model_name,
                    contents=prompt,
                    config=types.GenerateContentConfig(
                        response_mime_type="application/json",
                        temperature=0.2,
                    )
                )
                if response.text:
                    data = json.loads(response.text)
                    data["template"] = template_type
                    return data
            except Exception as e:
                logger.warning(f"[GeminiAnnotator] Model {model_name} failed: {e}")

        return self._fallback_summary(transcript_segments, template_type)

    def _empty_response(self, template_type: str = "general") -> Dict[str, Any]:
        return {
            "template": template_type,
            "executive_summary": "Belum ada transkrip rapat yang tercatat.",
            "action_items": [],
            "key_decisions": [],
            "discussion_topics": [],
            "sentiment": "Netral"
        }

    def _fallback_summary(self, transcript_segments: List[Dict[str, Any]], template_type: str = "general") -> Dict[str, Any]:
        count = len(transcript_segments)
        speakers = set(s.get("speaker", "Speaker") for s in transcript_segments)
        return {
            "template": template_type,
            "executive_summary": f"Rapat berlangsung dengan {count} segmen dari {len(speakers)} pembicara ({', '.join(list(speakers)[:3])}).",
            "action_items": [
                {
                    "task": "Masukkan GEMINI_API_KEY di Pengaturan untuk notulensi AI akurat",
                    "assignee": "User / System",
                    "deadline": "Segera",
                    "status": "Pending"
                }
            ],
            "key_decisions": ["Transkripsi live aktif."],
            "discussion_topics": [{"topic": "Diskusi Umum", "summary": f"{count} percakapan tercatat."}],
            "sentiment": "Produktif"
        }
```

- [ ] **Step 4: Run test to verify it passes**

Run: `python3 -m pytest tests/test_annotator.py -v`

---

### Task 2: REST Endpoint Upload File Audio & Dynamic Meeting Exporters

**Files:**
- Modify: `backend/app/routers/meeting.py`
- Test: `tests/test_meeting_router.py`

- [ ] **Step 1: Write failing test for upload endpoint**

Create `tests/test_meeting_router.py`:
```python
import pytest
from fastapi.testclient import TestClient
from backend.app.main import app

client = TestClient(app)

def test_export_markdown():
    res = client.post("/api/meeting/export/markdown", json={
        "title": "Uji Rapat",
        "transcript": [{"speaker": "Budi", "transcript": "Halo semuanya"}],
        "annotations": {"executive_summary": "Uji ringkasan"}
    })
    assert res.status_code == 200
    assert "Uji Rapat" in res.text
```

- [ ] **Step 2: Add `/api/meeting/upload-transcribe` endpoint in `backend/app/routers/meeting.py`**

Modify `backend/app/routers/meeting.py`:
```python
from fastapi import APIRouter, HTTPException, Response, UploadFile, File, Form
import tempfile
import os
from backend.app.services.stt_local import LocalWhisperService
from backend.app.services.annotator import GeminiAnnotatorService

# Add Upload Endpoint
@router.post("/upload-transcribe")
async def upload_transcribe(
    file: UploadFile = File(...),
    language: str = Form("id"),
    template_type: str = Form("general")
):
    """Processes uploaded audio file (.mp3, .wav, .m4a) and generates transcript & annotations."""
    if not file.filename:
        raise HTTPException(status_code=400, detail="File audio tidak valid.")
        
    ext = os.path.splitext(file.filename)[1].lower()
    if ext not in [".wav", ".mp3", ".m4a", ".ogg", ".webm", ".flac"]:
        raise HTTPException(status_code=400, detail=f"Format file '{ext}' tidak didukung.")

    content = await file.read()
    
    # Process transcription using Local Whisper
    whisper_service = LocalWhisperService()
    whisper_service.load_model()
    
    # Save temporary file for transcription
    with tempfile.NamedTemporaryFile(suffix=ext, delete=False) as tmp:
        tmp.write(content)
        tmp_path = tmp.name

    try:
        segments = whisper_service.transcribe_file(tmp_path, language=language)
        annotator = GeminiAnnotatorService()
        annotations = await annotator.generate_annotations(segments, template_type=template_type)
        return {
            "status": "success",
            "filename": file.filename,
            "transcript": segments,
            "annotations": annotations
        }
    finally:
        if os.path.exists(tmp_path):
            os.remove(tmp_path)
```

- [ ] **Step 3: Run test to verify it passes**

Run: `python3 -m pytest tests/test_meeting_router.py -v`

---

### Task 3: WebSocket Template Switch Command & Heartbeat Support

**Files:**
- Modify: `backend/app/routers/websocket.py`

- [ ] **Step 1: Add template state and `SET_TEMPLATE` handler in `MeetingSession`**

Update `backend/app/routers/websocket.py`:
- Add `self.template_type = "general"` in `MeetingSession.__init__`.
- Update `trigger_ai_annotation`: pass `self.template_type` to `self.annotator.generate_annotations(self.transcript_history, template_type=self.template_type)`.
- Handle `SET_TEMPLATE` command in `meeting_websocket_endpoint`:
```python
elif cmd_type == "SET_TEMPLATE":
    template = data.get("template", "general")
    session.template_type = template
    await session.send_event("TEMPLATE_UPDATED", {"template": template})
    asyncio.create_task(session.trigger_ai_annotation())
```

- [ ] **Step 2: Run pytest to ensure backend tests still pass**

Run: `python3 -m pytest`

---

### Task 4: Frontend AudioWaveform Canvas Component & Toast System

**Files:**
- Create: `frontend/src/components/AudioWaveform.jsx`
- Create: `frontend/src/components/Toast.jsx`
- Create: `frontend/src/hooks/useToast.js`

- [ ] **Step 1: Create `frontend/src/components/AudioWaveform.jsx`**

```jsx
import React, { useEffect, useRef } from 'react';

export default function AudioWaveform({ audioLevel, isRecording }) {
  const canvasRef = useRef(null);
  const animFrameRef = useRef(null);

  useEffect(() => {
    const canvas = canvasRef.current;
    if (!canvas) return;
    const ctx = canvas.getContext('2d');
    let phase = 0;

    const render = () => {
      const width = canvas.width;
      const height = canvas.height;
      ctx.clearRect(0, 0, width, height);

      const normalizedLevel = isRecording ? Math.max(0.1, (audioLevel + 80) / 80) : 0.05;
      ctx.beginPath();
      ctx.lineWidth = 2;
      ctx.strokeStyle = isRecording ? '#6366f1' : '#64748b';

      for (let x = 0; x < width; x++) {
        const angle = (x / width) * Math.PI * 4 + phase;
        const amp = (height / 3) * normalizedLevel;
        const y = height / 2 + Math.sin(angle) * amp;
        if (x === 0) ctx.moveTo(x, y);
        else ctx.lineTo(x, y);
      }
      ctx.stroke();

      phase += 0.1;
      animFrameRef.current = requestAnimationFrame(render);
    };

    render();
    return () => {
      if (animFrameRef.current) cancelAnimationFrame(animFrameRef.current);
    };
  }, [audioLevel, isRecording]);

  return (
    <canvas
      ref={canvasRef}
      width={180}
      height={32}
      style={{
        borderRadius: '8px',
        background: '#0f172a',
        border: '1px solid #1e293b'
      }}
    />
  );
}
```

- [ ] **Step 2: Create `frontend/src/hooks/useToast.js` & `frontend/src/components/Toast.jsx`**

`useToast.js`:
```js
import { useState, useCallback } from 'react';

export function useToast() {
  const [toast, setToast] = useState(null);

  const showToast = useCallback((message, type = 'info', duration = 3000) => {
    setToast({ message, type });
    setTimeout(() => setToast(null), duration);
  }, []);

  return { toast, showToast };
}
```

`Toast.jsx`:
```jsx
import React from 'react';

export default function Toast({ toast }) {
  if (!toast) return null;
  const colors = {
    info: '#3b82f6',
    success: '#10b981',
    warning: '#f59e0b',
    error: '#ef4444'
  };

  return (
    <div style={{
      position: 'fixed',
      bottom: '24px',
      right: '24px',
      background: '#1e293b',
      borderLeft: `4px solid ${colors[toast.type] || colors.info}`,
      color: '#f8fafc',
      padding: '12px 20px',
      borderRadius: '8px',
      boxShadow: '0 10px 15px -3px rgba(0, 0, 0, 0.3)',
      zIndex: 9999,
      display: 'flex',
      alignItems: 'center',
      gap: '12px',
      fontWeight: 500,
      fontSize: '14px'
    }}>
      <span>{toast.message}</span>
    </div>
  );
}
```

---

### Task 5: Template Selector in LiveAnnotator & Multi-Format Exporters

**Files:**
- Modify: `frontend/src/components/LiveAnnotator.jsx`
- Modify: `frontend/src/utils/exportHelpers.js`

- [ ] **Step 1: Add Multi-Format Exporters in `frontend/src/utils/exportHelpers.js`**

Add `downloadJsonReport`, `downloadPdfReport`, and `downloadDocxReport` helper functions.

- [ ] **Step 2: Add Template Selector Dropdown in `frontend/src/components/LiveAnnotator.jsx`**

Add template selection dropdown (`general`, `formal_mom`, `executive`, `sprint_retro`) with live trigger callback `onSelectTemplate`.

---

### Task 6: Audio File Upload in AudioControls & App Integration

**Files:**
- Modify: `frontend/src/components/AudioControls.jsx`
- Modify: `frontend/src/App.jsx`
- Modify: `frontend/src/hooks/useAudioRecorder.js`

- [ ] **Step 1: Add File Upload Button in `frontend/src/components/AudioControls.jsx`**

Add file input button `<input type="file" accept="audio/*" />` to allow users to pick `.mp3`, `.wav`, `.m4a` audio files.

- [ ] **Step 2: Update `frontend/src/hooks/useAudioRecorder.js` for WebSocket Auto-Reconnect & Upload File Transcribe**

Add exponential backoff auto-reconnect (up to 5 attempts) and `uploadAudioFile` function.

- [ ] **Step 3: Integrate components in `frontend/src/App.jsx`**

Wire `AudioWaveform`, `Toast`, `uploadAudioFile`, `TemplateSelector`, and Export buttons into `App.jsx`.

- [ ] **Step 4: Test Vite build**

Run: `cd frontend && npm run build`
Expected: Success with no syntax errors.
