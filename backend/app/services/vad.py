import numpy as np
import torch
from backend.app.utils.audio_helpers import calculate_rms_db

class VADService:
    def __init__(self, silence_threshold_db: float = -45.0):
        self.silence_threshold_db = silence_threshold_db
        self.model = None
        self.model_loaded = False

    def load_silero_model(self):
        """Lazy loads Silero VAD model if PyTorch environment supports it."""
        if not self.model_loaded:
            try:
                model, utils = torch.hub.load(
                    repo_or_dir='snakers4/silero-vad',
                    model='silero_vad',
                    force_reload=False,
                    onnx=False
                )
                self.model = model
                self.model_loaded = True
            except Exception as e:
                print(f"[VADService] Silero VAD load fallback to energy threshold: {e}")
                self.model_loaded = False

    def is_speech(self, pcm_bytes: bytes, sample_rate: int = 16000) -> bool:
        """Determines if the given PCM audio contains active speech."""
        if not pcm_bytes or len(pcm_bytes) == 0:
            return False

        # Fast RMS decibel check
        db = calculate_rms_db(pcm_bytes)
        if db < self.silence_threshold_db:
            return False

        # If energy exceeds threshold, verify with Silero if loaded
        if self.model_loaded and self.model is not None:
            try:
                int16_data = np.frombuffer(pcm_bytes, dtype=np.int16)
                tensor_data = torch.from_numpy(int16_data.astype(np.float32) / 32768.0)
                speech_prob = self.model(tensor_data, sample_rate).item()
                return speech_prob > 0.5
            except Exception:
                return True # Fall back to RMS result on tensor error

        return True

    def check_utterance_boundary(
        self, 
        is_speech_chunk: bool = True, 
        chunk_duration_ms: float = 100.0, 
        silence_boundary_threshold_ms: float = 500.0,
        **kwargs
    ) -> bool:
        """Tracks consecutive silence and returns True if silence duration exceeds threshold (>500ms) after active speech."""
        if "is_speech" in kwargs:
            is_speech_chunk = kwargs["is_speech"]

        if not hasattr(self, "_consecutive_silence_ms"):
            self._consecutive_silence_ms = 0.0
            self._had_speech = False

        if is_speech_chunk:
            self._had_speech = True
            self._consecutive_silence_ms = 0.0
            return False
        else:
            if self._had_speech:
                self._consecutive_silence_ms += chunk_duration_ms
                if self._consecutive_silence_ms >= silence_boundary_threshold_ms:
                    self._had_speech = False
                    self._consecutive_silence_ms = 0.0
                    return True
            return False
