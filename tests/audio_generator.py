import os
import wave
import math
import struct
from typing import List, Dict, Any

SYNTHETIC_BENCHMARK_SAMPLES = [
    {
        "id": "sample_id_01",
        "reference_text": "selamat pagi dan selamat datang di rapat evaluasi proyek real time meeting annotator",
        "language": "id",
        "source": "synthetic"
    },
    {
        "id": "sample_en_01",
        "reference_text": "good morning everyone welcome to our quarterly engineering sync and product roadmap discussion",
        "language": "en",
        "source": "synthetic"
    },
    {
        "id": "sample_bilingual_01",
        "reference_text": "kita perlu mengintegrasikan model speech to text dan speaker diarization secara real time",
        "language": "id",
        "source": "synthetic"
    }
]

def generate_synthetic_pcm_wav(file_path: str, duration_sec: float = 3.0, sample_rate: int = 16000, freq: float = 440.0):
    """Generates a 16kHz 16-bit mono PCM WAV file with a synthetic multi-frequency wave for benchmarking."""
    os.makedirs(os.path.dirname(os.path.abspath(file_path)), exist_ok=True)
    num_samples = int(sample_rate * duration_sec)
    
    with wave.open(file_path, "wb") as wf:
        wf.setnchannels(1)
        wf.setsampwidth(2)
        wf.setframerate(sample_rate)
        
        values = []
        for i in range(num_samples):
            t = float(i) / sample_rate
            sample_val = 0.5 * math.sin(2.0 * math.pi * freq * t) + 0.25 * math.sin(2.0 * math.pi * (freq * 1.5) * t)
            packed_val = struct.pack('<h', int(sample_val * 32767.0))
            values.append(packed_val)
            
        wf.writeframes(b''.join(values))

def load_benchmark_samples() -> List[Dict[str, Any]]:
    """Loads lightweight synthetic benchmark samples."""
    return SYNTHETIC_BENCHMARK_SAMPLES
