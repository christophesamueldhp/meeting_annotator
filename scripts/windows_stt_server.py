"""
Windows Server STT Microservice for Meeting Annotator
Runs Faster-Whisper with float32 precision on Windows Server and exposes OpenAI-compatible transcription endpoint on port 9000.
"""

import os
import tempfile
import uvicorn
from fastapi import FastAPI, UploadFile, File, Form
from faster_whisper import WhisperModel

app = FastAPI(title="Windows Server Whisper STT Microservice")

MODEL_SIZE = os.getenv("WHISPER_MODEL_SIZE", "base")
COMPUTE_TYPE = os.getenv("WHISPER_COMPUTE_TYPE", "float32")
DEVICE = os.getenv("WHISPER_DEVICE", "cpu")  # "cuda" if GPU is available, else "cpu"

print(f"==================================================")
print(f" Starting Windows Whisper STT Service")
print(f" Model       : {MODEL_SIZE}")
print(f" Compute Type: {COMPUTE_TYPE} (Maximum Precision)")
print(f" Device      : {DEVICE}")
print(f" Port        : 9000")
print(f"==================================================")

model = WhisperModel(MODEL_SIZE, device=DEVICE, compute_type=COMPUTE_TYPE)
print("[WhisperServer] Model loaded successfully! Listening for STT requests...")

@app.post("/v1/audio/transcriptions")
async def transcribe_audio(
    file: UploadFile = File(...), 
    language: str = Form("id"),
    model_name: str = Form(None)
):
    with tempfile.NamedTemporaryFile(suffix=".wav", delete=False) as tmp:
        content = await file.read()
        tmp.write(content)
        tmp_path = tmp.name

    try:
        segments, info = model.transcribe(
            tmp_path,
            language=language if language in ["id", "en"] else None,
            beam_size=5,
            initial_prompt="Rapat dalam Bahasa Indonesia dan English. Rangkuman dan pencatatan live meeting."
        )
        full_text = " ".join([segment.text for segment in segments]).strip()
        print(f"[STT Request] Transcribed ({info.language}): {full_text[:60]}...")
        return {
            "text": full_text,
            "language": info.language
        }
    except Exception as e:
        print(f"[STT Request Error] {e}")
        return {"text": "", "error": str(e)}
    finally:
        if os.path.exists(tmp_path):
            os.remove(tmp_path)

if __name__ == "__main__":
    uvicorn.run(app, host="0.0.0.0", port=9000)
