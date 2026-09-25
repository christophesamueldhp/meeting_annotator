import asyncio
import json
import websockets
import logging
from typing import Callable, Optional
from backend.app.config import settings

logger = logging.getLogger("stt_deepgram")

class DeepgramStreamingService:
    def __init__(self, api_key: Optional[str] = None, on_transcript_callback: Optional[Callable] = None):
        self.api_key = api_key or settings.DEEPGRAM_API_KEY
        self.on_transcript_callback = on_transcript_callback
        self.ws: Optional[websockets.WebSocketClientProtocol] = None
        self.is_connected = False
        self.listen_task: Optional[asyncio.Task] = None
        self.keep_alive_task: Optional[asyncio.Task] = None
        self.language = "id"

    async def connect(self, language: str = "id"):
        """Establishes a WebSocket connection to Deepgram's live streaming API."""
        self.language = language
        if not self.api_key:
            logger.warning("[Deepgram] No API Key provided. Operating in mock/local mode.")
            return False

        # Stop existing background tasks before reconnecting
        if self.keep_alive_task:
            self.keep_alive_task.cancel()
        if self.listen_task:
            self.listen_task.cancel()

        # Deepgram Live WebSocket URL (nova-2 supports Indonesian & multilingual diarization)
        model_name = "nova-2" if language == "id" else "nova-2"
        lang_param = f"language={language}" if language else "multilingual=true"
        url = (
            f"wss://api.deepgram.com/v1/listen?"
            f"model={model_name}&encoding=linear16&sample_rate=16000&channels=1&"
            f"{lang_param}&diarize=true&punctuate=true&smart_format=true&"
            f"interim_results=true&utterance_end_ms=1000&vad_events=true"
        )

        headers = {
            "Authorization": f"Token {self.api_key}"
        }

        try:
            try:
                self.ws = await websockets.connect(url, additional_headers=headers)
            except TypeError:
                self.ws = await websockets.connect(url, extra_headers=headers)
            self.is_connected = True
            logger.info(f"[Deepgram] Connected to live streaming API ({model_name}).")
            self.listen_task = asyncio.create_task(self._listen_loop())
            self.keep_alive_task = asyncio.create_task(self._keep_alive_loop())
            return True
        except Exception as e:
            logger.error(f"[Deepgram] Connection error: {e}")
            self.is_connected = False
            return False

    async def _keep_alive_loop(self):
        """Sends periodic KeepAlive messages every 5s to prevent Deepgram inactivity timeout."""
        try:
            while self.is_connected and self.ws:
                await asyncio.sleep(5)
                if self.is_connected and self.ws:
                    try:
                        await self.ws.send(json.dumps({"type": "KeepAlive"}))
                    except Exception as e:
                        logger.warning(f"[Deepgram] KeepAlive send error: {e}")
                        break
        except asyncio.CancelledError:
            pass

    async def send_audio(self, pcm_bytes: bytes):
        """Sends raw 16kHz PCM audio chunk to Deepgram."""
        if not self.is_connected or not self.ws:
            # Auto-reconnect if connection was closed
            logger.info("[Deepgram] Reconnecting to Deepgram live streaming API...")
            reconnected = await self.connect(language=self.language)
            if not reconnected:
                return

        if self.ws and self.is_connected:
            try:
                await self.ws.send(pcm_bytes)
            except Exception as e:
                logger.error(f"[Deepgram] Error sending audio chunk: {e}")
                self.is_connected = False

    def group_words_by_speaker(self, words: list, alt_transcript: str, is_final: bool) -> list:
        """Groups contiguous words by speaker tag into distinct transcript segments."""
        if not words:
            return [{
                "transcript": alt_transcript.strip(),
                "speaker": "Speaker 0",
                "speaker_id": 0,
                "is_final": is_final,
                "confidence": 0.0,
                "words": []
            }]

        groups = []
        current_speaker = words[0].get("speaker", 0)
        current_words = []

        for w in words:
            spk = w.get("speaker", 0)
            if spk == current_speaker:
                current_words.append(w)
            else:
                text = " ".join([item.get("word", "") for item in current_words]).strip()
                if text:
                    groups.append({
                        "transcript": text,
                        "speaker": f"Speaker {current_speaker}",
                        "speaker_id": current_speaker,
                        "is_final": is_final,
                        "confidence": 0.95,
                        "words": current_words
                    })
                current_speaker = spk
                current_words = [w]

        if current_words:
            text = " ".join([item.get("word", "") for item in current_words]).strip()
            if text:
                groups.append({
                    "transcript": text,
                    "speaker": f"Speaker {current_speaker}",
                    "speaker_id": current_speaker,
                    "is_final": is_final,
                    "confidence": 0.95,
                    "words": current_words
                })

        return groups

    async def _listen_loop(self):
        """Receives live JSON transcript responses from Deepgram."""
        try:
            async for message in self.ws:
                data = json.loads(message)
                
                # Filter out non-transcript event types (e.g. SpeechStarted, UtteranceEnd, Metadata, KeepAlive)
                msg_type = data.get("type", "")
                if msg_type != "Results":
                    continue

                channel = data.get("channel", {})
                if not isinstance(channel, dict):
                    continue

                alternatives = channel.get("alternatives", [])
                if alternatives:
                    alt = alternatives[0]
                    transcript = alt.get("transcript", "")
                    is_final = data.get("is_final", False)
                    words = alt.get("words", [])

                    if transcript.strip():
                        sub_segments = self.group_words_by_speaker(words, transcript, is_final)
                        for result_payload in sub_segments:
                            if self.on_transcript_callback:
                                if asyncio.iscoroutinefunction(self.on_transcript_callback):
                                    await self.on_transcript_callback(result_payload)
                                else:
                                    self.on_transcript_callback(result_payload)

        except websockets.exceptions.ConnectionClosed as e:
            logger.info(f"[Deepgram] WebSocket connection closed: {e}")
        except Exception as e:
            logger.error(f"[Deepgram] Error in listen loop: {e}")
        finally:
            self.is_connected = False

    async def close(self):
        """Closes Deepgram connection gracefully."""
        self.is_connected = False
        if self.keep_alive_task:
            self.keep_alive_task.cancel()
        if self.ws:
            # Send CloseStream message to Deepgram
            try:
                await self.ws.send(json.dumps({"type": "CloseStream"}))
                await self.ws.close()
            except Exception:
                pass
        if self.listen_task:
            self.listen_task.cancel()

