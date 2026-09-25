import numpy as np
import math

def pcm_to_float32(pcm_bytes: bytes) -> np.ndarray:
    """Converts 16-bit PCM byte stream into float32 array in range [-1.0, 1.0]."""
    if not pcm_bytes:
        return np.array([], dtype=np.float32)
    int16_data = np.frombuffer(pcm_bytes, dtype=np.int16)
    return int16_data.astype(np.float32) / 32768.0

def float32_to_pcm(float32_array: np.ndarray) -> bytes:
    """Converts float32 array [-1.0, 1.0] back to 16-bit PCM bytes."""
    int16_data = (np.clip(float32_array, -1.0, 1.0) * 32767.0).astype(np.int16)
    return int16_data.tobytes()

def calculate_rms_db(pcm_bytes: bytes) -> float:
    """Calculates Root Mean Square (RMS) decibel level of 16-bit PCM audio."""
    if not pcm_bytes:
        return -100.0
    samples = np.frombuffer(pcm_bytes, dtype=np.int16).astype(np.float64)
    if len(samples) == 0:
        return -100.0
    rms = math.sqrt(np.mean(samples ** 2))
    if rms <= 0:
        return -100.0
    db = 20 * math.log10(rms / 32768.0)
    return round(db, 2)
