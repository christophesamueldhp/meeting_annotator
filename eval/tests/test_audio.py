import numpy as np
import soundfile as sf

from meeting_eval.audio import SR, audio_duration, load_audio, mix_tracks, write_wav16k


def test_write_and_load_16k(tmp_path):
    t = np.arange(SR) / SR
    write_wav16k(tmp_path / "a.wav", 0.5 * np.sin(2 * np.pi * 220 * t))
    samples = load_audio(tmp_path / "a.wav")
    assert samples.dtype == np.float32
    assert len(samples) == SR
    assert audio_duration(tmp_path / "a.wav") == 1.0


def test_load_resamples_stereo_to_mono_16k(tmp_path):
    sf.write(tmp_path / "s.wav", np.zeros((44100, 2), dtype=np.float32), 44100)
    assert abs(len(load_audio(tmp_path / "s.wav")) - SR) <= 1


def test_mix_tracks_pads_and_clips(tmp_path):
    write_wav16k(tmp_path / "mic.wav", np.full(SR, 0.8))
    write_wav16k(tmp_path / "sys.wav", np.full(SR // 2, 0.8))
    mixed = mix_tracks([tmp_path / "mic.wav", tmp_path / "sys.wav"])
    assert len(mixed) == SR
    assert mixed.max() <= 1.0
    assert abs(mixed[-1] - 0.8) < 1e-3
