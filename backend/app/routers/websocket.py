import asyncio
import json
import logging
from typing import Dict, List, Any
from fastapi import APIRouter, WebSocket, WebSocketDisconnect
from backend.app.config import settings
from backend.app.services.vad import VADService
from backend.app.services.stt_deepgram import DeepgramStreamingService
from backend.app.services.stt_local import LocalWhisperService
from backend.app.utils.audio_helpers import calculate_rms_db

logger = logging.getLogger("ws_router")
router = APIRouter()

class MeetingSession:
    def __init__(self, websocket: WebSocket):
        self.websocket = websocket
        self.speaker_map: Dict[str, str] = {}  # e.g. {"Speaker 0": "Budi", "Speaker 1": "Siti"}
        self.transcript_history: List[Dict[str, Any]] = []
        self.vad_service = VADService()
        self.deepgram_service: DeepgramStreamingService = None
        self.local_whisper: LocalWhisperService = None
        self.model_mode = settings.MODEL_MODE
        self.language = settings.PRIMARY_LANGUAGE
        self.audio_buffer = bytearray()

    async def initialize_stt(self, language: str = "id", mode: str = "cloud"):
        """Initializes STT engine based on requested mode (cloud vs local)."""
        self.model_mode = mode
        self.language = language
        if mode == "cloud" and settings.DEEPGRAM_API_KEY:
            self.deepgram_service = DeepgramStreamingService(
                api_key=settings.DEEPGRAM_API_KEY,
                on_transcript_callback=self.handle_stt_result
            )
            connected = await self.deepgram_service.connect(language=language)
            if connected:
                logger.info("[Session] Deepgram STT engine connected.")
                return
            logger.warning("[Session] Deepgram connection failed. Falling back to local mode.")
        
        # Fallback to local mode
        self.model_mode = "local"
        self.local_whisper = LocalWhisperService()
        asyncio.create_task(asyncio.to_thread(self.local_whisper.load_model))
        logger.info("[Session] Local Whisper engine initializing in background.")

    async def handle_stt_result(self, stt_payload: Dict[str, Any]):
        """Callback triggered when STT engine produces transcript segment."""
        speaker_raw = stt_payload.get("speaker", "Speaker 0")
        
        # Apply user's custom speaker name if mapped (e.g. "Speaker 0" -> "Budi")
        display_speaker = self.speaker_map.get(speaker_raw, speaker_raw)
        
        is_final = stt_payload.get("is_final", False)
        timestamp = asyncio.get_event_loop().time()
        
        formatted_segment = {
            "id": len(self.transcript_history) if is_final else -1,
            "speaker_raw": speaker_raw,
            "speaker": display_speaker,
            "transcript": stt_payload.get("transcript", ""),
            "is_final": is_final,
            "confidence": stt_payload.get("confidence", 0.0),
            "timestamp": timestamp
        }

        if is_final:
            self.transcript_history.append(formatted_segment)

        # Broadcast transcript event to frontend WebSocket client
        await self.send_event("TRANSCRIPT_UPDATE", {
            "segment": formatted_segment if is_final else None,
            "interim_segment": None if is_final else formatted_segment,
            "all_segments": self.transcript_history[-50:] # send latest 50 for sync
        })

    async def process_audio_chunk(self, pcm_bytes: bytes):
        """Processes audio chunk from client with VAD utterance boundary detection."""
        db_level = calculate_rms_db(pcm_bytes)
        
        # Send volume level visualizer event to frontend
        await self.send_event("AUDIO_LEVEL", {"db": db_level})

        # Evaluate Voice Activity Detection (VAD) & Utterance Boundary (>500ms silence)
        is_speech = self.vad_service.is_speech(pcm_bytes)
        boundary_detected = self.vad_service.check_utterance_boundary(
            is_speech_chunk=is_speech,
            chunk_duration_ms=100.0,
            silence_boundary_threshold_ms=500.0
        )

        if self.model_mode == "cloud" and self.deepgram_service and self.deepgram_service.is_connected:
            await self.deepgram_service.send_audio(pcm_bytes)
        else:
            # Buffer audio for local Whisper processing
            if is_speech:
                self.audio_buffer.extend(pcm_bytes)

            # Flush buffer when silence boundary >500ms is detected or max chunk size (96000 bytes ~ 3s) reached
            should_flush = (boundary_detected and len(self.audio_buffer) >= 16000) or (len(self.audio_buffer) >= 96000)

            if should_flush:
                chunk = bytes(self.audio_buffer)
                self.audio_buffer.clear()
                if self.local_whisper:
                    result = await asyncio.to_thread(self.local_whisper.transcribe_pcm, chunk, language=self.language)
                    if result:
                        await self.handle_stt_result(result)

    async def update_speaker_mapping(self, raw_name: str, custom_name: str):
        """Updates speaker mapping (e.g. Speaker 0 -> Budi) and retroactively updates history."""
        self.speaker_map[raw_name] = custom_name
        
        # Retroactively rename speaker in transcript history
        for seg in self.transcript_history:
            if seg.get("speaker_raw") == raw_name:
                seg["speaker"] = custom_name

        await self.send_event("SPEAKER_MAPPING_UPDATED", {
            "speaker_map": self.speaker_map,
            "all_segments": self.transcript_history
        })

    async def send_event(self, event_type: str, data: Dict[str, Any]):
        """Sends JSON payload over WebSocket connection."""
        try:
            payload = json.dumps({"type": event_type, "data": data})
            await self.websocket.send_text(payload)
        except Exception as e:
            logger.error(f"[Session] Error sending WebSocket payload: {e}")

    async def close(self):
        if self.deepgram_service:
            await self.deepgram_service.close()

@router.websocket("/ws/meeting")
async def meeting_websocket_endpoint(websocket: WebSocket):
    await websocket.accept()
    session = MeetingSession(websocket)
    logger.info("[WebSocket] Client connected to /ws/meeting")

    # Default initialization
    await session.initialize_stt(language=settings.PRIMARY_LANGUAGE, mode=settings.MODEL_MODE)
    await session.send_event("CONNECTED", {"status": "ready", "mode": session.model_mode})

    try:
        while True:
            # Handle incoming binary audio or JSON control commands
            message = await websocket.receive()
            
            if "bytes" in message and message["bytes"]:
                pcm_bytes = message["bytes"]
                await session.process_audio_chunk(pcm_bytes)
                
            elif "text" in message and message["text"]:
                try:
                    payload = json.loads(message["text"])
                    cmd_type = payload.get("type")
                    data = payload.get("data", {})

                    if cmd_type == "PING":
                        await session.send_event("PONG", {})
                        
                    elif cmd_type == "RENAME_SPEAKER":
                        raw_name = data.get("raw_name")
                        custom_name = data.get("custom_name")
                        if raw_name and custom_name:
                            await session.update_speaker_mapping(raw_name, custom_name)
                            
                    elif cmd_type == "UPDATE_CONFIG":
                        mode = data.get("mode", settings.MODEL_MODE)
                        lang = data.get("language", settings.PRIMARY_LANGUAGE)
                        api_key = data.get("deepgram_api_key")

                        if api_key:
                            settings.DEEPGRAM_API_KEY = api_key

                        await session.initialize_stt(language=lang, mode=mode)
                        await session.send_event("CONFIG_UPDATED", {"mode": session.model_mode, "language": lang})

                except json.JSONDecodeError:
                    pass

    except WebSocketDisconnect:
        logger.info("[WebSocket] Client disconnected.")
    except Exception as e:
        logger.error(f"[WebSocket] Error: {e}")
    finally:
        await session.close()
