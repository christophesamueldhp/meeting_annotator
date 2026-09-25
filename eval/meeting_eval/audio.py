from pathlib import Path

import numpy as np
import soundfile as sf
import soxr

SR = 16000


def load_audio(path: Path) -> np.ndarray:
    """Mono float32 samples at 16 kHz."""
    data, sr = sf.read(str(path), dtype="float32", always_2d=True)
    mono = data.mean(axis=1)
    if sr != SR:
        mono = soxr.resample(mono, sr, SR)
    return np.ascontiguousarray(mono, dtype=np.float32)


def write_wav16k(path: Path, samples: np.ndarray) -> None:
    path.parent.mkdir(parents=True, exist_ok=True)
    sf.write(str(path), np.clip(samples, -1.0, 1.0), SR, subtype="PCM_16")


def audio_duration(path: Path) -> float:
    info = sf.info(str(path))
    return info.frames / info.samplerate


def mix_tracks(paths: list[Path]) -> np.ndarray:
    tracks = [load_audio(p) for p in paths]
    out = np.zeros(max(len(t) for t in tracks), dtype=np.float32)
    for t in tracks:
        out[:len(t)] += t
    return np.clip(out, -1.0, 1.0)
