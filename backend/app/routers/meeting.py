import json
from typing import Dict, Any, List
from fastapi import APIRouter, HTTPException, Response
from pydantic import BaseModel

router = APIRouter(prefix="/api/meeting", tags=["meeting"])

class ExportRequest(BaseModel):
    title: str = "Catatan Rapat"
    transcript: List[Dict[str, Any]] = []
    annotations: Dict[str, Any] = {}

@router.post("/export/markdown")
async def export_markdown(req: ExportRequest):
    """Exports meeting transcript and AI annotations as formatted Markdown."""
    title = req.title or "Catatan Rapat"
    transcript = req.transcript
    annotations = req.annotations

    md = f"# 📝 {title}\n\n"
    
    # Executive Summary
    summary = annotations.get("executive_summary", "")
    if summary:
        md += "## 📌 Rangkuman Eksekutif\n"
        md += f"{summary}\n\n"

    # Action Items
    action_items = annotations.get("action_items", [])
    if action_items:
        md += "## ✅ Action Items & Tugas\n"
        for item in action_items:
            task = item.get("task", "")
            assignee = item.get("assignee", "TBA")
            deadline = item.get("deadline", "-")
            md += f"- [ ] **{task}** (PJ: `{assignee}` | Deadline: {deadline})\n"
        md += "\n"

    # Key Decisions
    decisions = annotations.get("key_decisions", [])
    if decisions:
        md += "## 🎯 Keputusan Penting\n"
        for d in decisions:
            md += f"- {d}\n"
        md += "\n"

    # Discussion Topics
    topics = annotations.get("discussion_topics", [])
    if topics:
        md += "## 💡 Pembahasan Topik\n"
        for t in topics:
            md += f"### {t.get('topic', 'Topik')}\n{t.get('summary', '')}\n\n"

    # Full Transcript
    if transcript:
        md += "## 💬 Transkrip Lengkap Percakapan\n"
        for seg in transcript:
            speaker = seg.get("speaker", "Speaker")
            text = seg.get("transcript", "")
            md += f"**{speaker}:** {text}\n\n"

    return Response(
        content=md,
        media_type="text/markdown",
        headers={"Content-Disposition": f'attachment; filename="{title.lower().replace(" ", "_")}.md"'}
    )

@router.post("/export/json")
async def export_json(req: ExportRequest):
    """Exports full meeting data in structured JSON format."""
    payload = {
        "title": req.title,
        "annotations": req.annotations,
        "transcript": req.transcript
    }
    return Response(
        content=json.dumps(payload, indent=2, ensure_ascii=False),
        media_type="application/json",
        headers={"Content-Disposition": f'attachment; filename="{req.title.lower().replace(" ", "_")}.json"'}
    )

import tempfile
import os
from fastapi import UploadFile, File, Form
from backend.app.services.stt_local import LocalWhisperService

@router.post("/upload-transcribe")
async def upload_transcribe(
    file: UploadFile = File(...),
    language: str = Form("id")
):
    """Processes uploaded audio file (.mp3, .wav, .m4a) and generates transcript with speaker identification."""
    if not file.filename:
        raise HTTPException(status_code=400, detail="File audio tidak valid.")
        
    ext = os.path.splitext(file.filename)[1].lower()
    if ext not in [".wav", ".mp3", ".m4a", ".ogg", ".webm", ".flac"]:
        raise HTTPException(status_code=400, detail=f"Format file '{ext}' tidak didukung.")

    content = await file.read()
    
    # Process transcription using Local Whisper
    whisper_service = LocalWhisperService()
    whisper_service.load_model()
    
    with tempfile.NamedTemporaryFile(suffix=ext, delete=False) as tmp:
        tmp.write(content)
        tmp_path = tmp.name

    try:
        raw_segments = whisper_service.transcribe_file(tmp_path, language=language)
        # Format segments into UI payload
        formatted_segments = []
        for idx, seg in enumerate(raw_segments):
            formatted_segments.append({
                "id": idx,
                "speaker_raw": seg.get("speaker", "Speaker 0"),
                "speaker": seg.get("speaker", "Speaker 0"),
                "transcript": seg.get("transcript", ""),
                "is_final": True,
                "confidence": seg.get("confidence", 0.9),
                "timestamp": idx * 3.0
            })

        return {
            "status": "success",
            "filename": file.filename,
            "transcript": formatted_segments
        }
    finally:
        if os.path.exists(tmp_path):
            os.remove(tmp_path)
