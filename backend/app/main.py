import logging
from fastapi import FastAPI
from fastapi.middleware.cors import CORSMiddleware
from backend.app.config import settings
from backend.app.routers.websocket import router as ws_router
from backend.app.routers.meeting import router as meeting_router

# Logging setup
logging.basicConfig(
    level=logging.INFO,
    format="%(asctime)s [%(levelname)s] %(name)s: %(message)s"
)

app = FastAPI(
    title=settings.PROJECT_NAME,
    version=settings.VERSION,
    description="Live Meeting Annotator with Real-time Multi-Speaker Diarization & Gemini AI Notes"
)

# CORS setup for Vite frontend development server
app.add_middleware(
    CORSMiddleware,
    allow_origins=["*"],  # Adjust in production
    allow_credentials=True,
    allow_methods=["*"],
    allow_headers=["*"],
)

# Include Routers
app.include_router(ws_router)
app.include_router(meeting_router)

@app.get("/")
async def root():
    return {
        "status": "online",
        "app": settings.PROJECT_NAME,
        "version": settings.VERSION,
        "mode": settings.MODEL_MODE
    }

@app.get("/api/config")
async def get_config():
    return {
        "model_mode": settings.MODEL_MODE,
        "primary_language": settings.PRIMARY_LANGUAGE,
        "has_deepgram_key": bool(settings.DEEPGRAM_API_KEY)
    }
