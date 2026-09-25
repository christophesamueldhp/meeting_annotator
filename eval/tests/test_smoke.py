import shutil

import pytest

from meeting_eval.audio import load_audio
from meeting_eval.engines import QwenSherpaEngine, SherpaDiarizer, WhisperCliEngine
from meeting_eval.models import model_root

QWEN = model_root("qwen3-asr-0.6b-int8")
SAMPLE = QWEN / "test_wavs" / "codeswitch.wav"  # ships inside the sherpa-onnx Qwen3-ASR archive
VAD = model_root("silero-vad")
needs_qwen = pytest.mark.skipif(not (SAMPLE.exists() and VAD.exists()), reason="models not downloaded")


@needs_qwen
def test_qwen_transcribes_sample():
    engine = QwenSherpaEngine(QWEN, VAD, 2)
    engine.load([])
    (segments,), seconds = engine.transcribe_many([SAMPLE], None)
    assert segments and segments[0].text
    assert seconds > 0


@needs_qwen
@pytest.mark.skipif(not model_root("pyannote-seg-3.0").exists() or not model_root("campplus-zh-en").exists(),
                    reason="diarization models not downloaded")
def test_diarizer_returns_turns():
    diarizer = SherpaDiarizer(model_root("pyannote-seg-3.0") / "model.onnx", model_root("campplus-zh-en"), 2)
    diarizer.load()
    turns = diarizer.diarize(load_audio(SAMPLE))
    assert turns and all(t.end > t.start for t in turns)


@needs_qwen
@pytest.mark.skipif(shutil.which("whisper-cli") is None
                    or not model_root("whisper-large-v3-turbo-q5_0").exists()
                    or not model_root("whisper-silero-vad").exists(), reason="whisper.cpp not available")
def test_whisper_cli_transcribes_sample():
    engine = WhisperCliEngine(shutil.which("whisper-cli"), model_root("whisper-large-v3-turbo-q5_0"),
                              model_root("whisper-silero-vad"), 4)
    engine.load([])
    (segments,), _ = engine.transcribe_many([SAMPLE], "en")
    assert engine.load_seconds > 0
    assert segments and segments[0].text
