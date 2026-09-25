import os
import tempfile
import wave
import numpy as np
import logging
from typing import Optional, Dict, Any

logger = logging.getLogger("stt_local")

class NeuralSpeakerEmbedding:
    """Extracts 192-dimensional ECAPA-TDNN voice embeddings using PyTorch / SpeechBrain."""
    def __init__(self):
        self.model = None
        self.is_loaded = False
        self.load_attempted = False

    def load_model(self):
        if not self.load_attempted:
            self.load_attempted = True
            try:
                import torch
                from speechbrain.inference.speaker import EncoderClassifier
                save_dir = os.path.join(tempfile.gettempdir(), "speechbrain_ecapa")
                self.model = EncoderClassifier.from_hparams(
                    source="speechbrain/spkrec-ecapa-voxceleb",
                    savedir=save_dir
                )
                self.is_loaded = True
                logger.info("[NeuralDiarizer] Loaded ECAPA-TDNN 192-d speaker embedding model successfully.")
            except Exception as e:
                logger.warning(f"[NeuralDiarizer] ECAPA-TDNN model load skipped ({e}). Falling back to Mel-filterbank vector.")
                self.is_loaded = False

    def encode_pcm(self, pcm_bytes: bytes) -> Optional[np.ndarray]:
        """Encodes PCM bytes to L2-normalized voice vector."""
        if not pcm_bytes or len(pcm_bytes) < 320:
            return None
        try:
            audio_samples = np.frombuffer(pcm_bytes, dtype=np.int16).astype(np.float32) / 32768.0
            if np.max(np.abs(audio_samples)) < 1e-4:
                return None

            if not self.is_loaded and not self.load_attempted:
                self.load_model()

            if self.model and self.is_loaded:
                import torch
                wav_tensor = torch.from_numpy(audio_samples).unsqueeze(0)
                with torch.no_grad():
                    embeddings = self.model.encode_batch(wav_tensor)
                    emb_vec = embeddings.squeeze().cpu().numpy()
                    norm = np.linalg.norm(emb_vec)
                    if norm > 1e-6:
                        emb_vec = emb_vec / norm
                    return emb_vec
            
            # Mel-Filterbank fallback vector if SpeechBrain is not loaded
            return self._extract_mel_vector(audio_samples)
        except Exception as e:
            logger.debug(f"[NeuralDiarizer] Encoding error: {e}")
            return None

    def _extract_mel_vector(self, audio_samples: np.ndarray, num_bands: int = 40) -> Optional[np.ndarray]:
        try:
            fft_mag = np.abs(np.fft.rfft(audio_samples))
            if len(fft_mag) == 0:
                return None
            bins = np.logspace(0, np.log10(len(fft_mag)), num=num_bands + 1, dtype=int)
            bins = np.clip(bins, 0, len(fft_mag))
            bins = np.unique(bins)
            features = []
            for i in range(len(bins) - 1):
                start, end = bins[i], bins[i+1]
                if start >= end:
                    end = start + 1
                band_energy = np.mean(fft_mag[start:end]) if start < len(fft_mag) else 0.0
                features.append(np.log1p(band_energy))
            feat_vec = np.array(features, dtype=np.float32)
            norm = np.linalg.norm(feat_vec)
            if norm > 1e-6:
                feat_vec = feat_vec / norm
            return feat_vec
        except Exception:
            return None

class LocalSpeakerDiarizer:
    """Incremental Online Speaker Diarization using ECAPA-TDNN Neural Voice Embeddings & Cosine Distance clustering."""
    def __init__(self, delta_new: float = 0.35, alpha: float = 0.85):
        self.delta_new = delta_new  # Cosine distance ambiguity threshold for new speaker discovery
        self.alpha = alpha          # Exponential moving average factor for centroid update
        self.speaker_centroids: Dict[int, np.ndarray] = {}
        self.next_speaker_id: int = 0
        self.encoder = NeuralSpeakerEmbedding()

    def extract_feature_vector(self, pcm_bytes: bytes) -> Optional[np.ndarray]:
        """Extracts 192-dimensional ECAPA-TDNN deep voice embedding from 16kHz mono PCM bytes."""
        return self.encoder.encode_pcm(pcm_bytes)

    def identify_speaker(self, pcm_bytes: bytes) -> tuple:
        """Identifies speaker ID and display name via cosine distance against running centroids."""
        feat_vec = self.extract_feature_vector(pcm_bytes)
        if feat_vec is None:
            return 0, "Speaker 0"

        if not self.speaker_centroids:
            spk_id = self.next_speaker_id
            self.speaker_centroids[spk_id] = feat_vec
            self.next_speaker_id += 1
            return spk_id, f"Speaker {spk_id}"

        # Calculate cosine distance (1 - dot product of unit vectors) against each centroid
        best_id = -1
        min_distance = 1.0

        for spk_id, centroid in self.speaker_centroids.items():
            cosine_sim = float(np.dot(feat_vec, centroid))
            cosine_dist = 1.0 - cosine_sim
            if cosine_dist < min_distance:
                min_distance = cosine_dist
                best_id = spk_id

        # If min distance exceeds delta_new threshold, register new speaker N+1
        if min_distance > self.delta_new:
            spk_id = self.next_speaker_id
            self.speaker_centroids[spk_id] = feat_vec
            self.next_speaker_id += 1
            logger.info(f"[LocalDiarizer] New speaker detected: Speaker {spk_id} (cosine dist: {min_distance:.3f} > {self.delta_new})")
            return spk_id, f"Speaker {spk_id}"
        else:
            # Update running centroid with exponential moving average
            updated = self.alpha * self.speaker_centroids[best_id] + (1.0 - self.alpha) * feat_vec
            norm = np.linalg.norm(updated)
            if norm > 1e-6:
                updated = updated / norm
            self.speaker_centroids[best_id] = updated
            return best_id, f"Speaker {best_id}"

    def reset(self):
        """Resets speaker centroids state."""
        self.speaker_centroids.clear()
        self.next_speaker_id = 0


class LocalWhisperService:
    def __init__(self, model_size: str = "base"):
        self.model_size = model_size
        self.model = None
        self.is_loaded = False
        self.diarizer = LocalSpeakerDiarizer()

    def load_model(self):
        """Lazy loads Faster-Whisper model with float32 precision for maximum accuracy."""
        if not self.is_loaded:
            try:
                from faster_whisper import WhisperModel
                from backend.app.config import settings
                device = os.getenv("WHISPER_DEVICE", "cpu")
                compute_type = settings.WHISPER_COMPUTE_TYPE  # Default: float32
                self.model = WhisperModel(self.model_size, device=device, compute_type=compute_type)
                self.is_loaded = True
                logger.info(f"[LocalWhisper] Loaded model '{self.model_size}' with compute_type '{compute_type}' successfully.")
            except Exception as e:
                logger.error(f"[LocalWhisper] Failed to load model: {e}")
                self.is_loaded = False

    def _transcribe_via_http(self, wav_path: str, language: str = "id") -> Optional[str]:
        """Tries transcribing via remote HTTP STT server (tunneled port 9000/8000)."""
        stt_url = os.getenv("STT_SERVER_URL", "http://localhost:9000/v1/audio/transcriptions")
        try:
            import httpx
            with open(wav_path, "rb") as f:
                files = {"file": ("audio.wav", f, "audio/wav")}
                data = {
                    "language": language if language in ["id", "en"] else "id",
                    "model": "large-v3-turbo"
                }
                response = httpx.post(stt_url, files=files, data=data, timeout=5.0)
                if response.status_code == 200:
                    res_json = response.json()
                    text = res_json.get("text", "").strip()
                    if text:
                        logger.info(f"[LocalWhisper] Transcribed via tunneled STT server ({stt_url}): {text[:50]}...")
                        return text
                else:
                    logger.warning(f"[LocalWhisper] Tunneled STT server returned status {response.status_code}: {response.text}")
        except Exception as e:
            logger.debug(f"[LocalWhisper] Tunneled STT server ({stt_url}) not reachable or timed out: {e}")
        return None

    def transcribe_pcm(self, pcm_bytes: bytes, sample_rate: int = 16000, language: str = "id") -> Optional[Dict[str, Any]]:
        """Transcribes PCM audio buffer using tunneled STT server or local Faster-Whisper model, with dynamic diarization."""
        if not pcm_bytes or len(pcm_bytes) == 0:
            return None

        # Perform local incremental speaker diarization via cosine similarity
        spk_id, spk_label = self.diarizer.identify_speaker(pcm_bytes)

        # Write PCM bytes to temporary WAV file
        with tempfile.NamedTemporaryFile(suffix=".wav", delete=False) as temp_wav:
            wav_path = temp_wav.name

        try:
            with wave.open(wav_path, "wb") as wf:
                wf.setnchannels(1)
                wf.setsampwidth(2)
                wf.setframerate(sample_rate)
                wf.writeframes(pcm_bytes)

            # Try tunneled HTTP STT server first (Port 8000 on Laptop GPU)
            full_text = self._transcribe_via_http(wav_path, language)
            detected_lang = language

            # Fallback to local in-process model if HTTP server is not active
            if full_text is None:
                if not self.is_loaded:
                    self.load_model()

                if not self.model:
                    return None

                segments, info = self.model.transcribe(
                    wav_path,
                    language=language if language in ["id", "en"] else None,
                    beam_size=5,
                    initial_prompt="Rapat dalam Bahasa Indonesia dan English. Rangkuman dan pencatatan live meeting."
                )

                text_list = [segment.text for segment in segments]
                full_text = " ".join(text_list).strip()
                detected_lang = info.language

            if not full_text:
                return None

            return {
                "transcript": full_text,
                "speaker": spk_label,
                "speaker_id": spk_id,
                "is_final": True,
                "confidence": 0.95,
                "language": detected_lang
            }
        except Exception as e:
            logger.error(f"[LocalWhisper] Transcription error: {e}")
            return None
        finally:
            if os.path.exists(wav_path):
                os.remove(wav_path)

