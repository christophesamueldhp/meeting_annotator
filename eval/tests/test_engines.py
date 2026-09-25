import json
from pathlib import Path

import meeting_eval.engines as engines
from meeting_eval.align import AsrSegment
from meeting_eval.engines import WhisperCliEngine, build_whisper_command, parse_whisper_json


def test_build_whisper_command_forced_language_with_prompt():
    cmd = build_whisper_command("whisper-cli", Path("m.bin"), Path("vad.bin"), 4, "id", "Qwen, Tauri",
                                [(Path("a.wav"), Path("out/0")), (Path("b.wav"), Path("out/1"))])
    assert cmd[:3] == ["whisper-cli", "-m", "m.bin"]
    assert cmd[cmd.index("-l") + 1] == "id"
    # "Qwen, Tauri" has 11 chars -> min(224, 11 // 2 + 2) == 7
    assert cmd[cmd.index("-mc") + 1] == "7"
    assert "--vad" in cmd and cmd[cmd.index("-vm") + 1] == "vad.bin"
    assert cmd[cmd.index("--prompt") + 1] == "Qwen, Tauri"
    assert "--carry-initial-prompt" in cmd
    assert cmd[-8:] == ["-f", "a.wav", "-of", str(Path("out/0")), "-f", "b.wav", "-of", str(Path("out/1"))]


def test_build_whisper_command_auto_language_without_prompt():
    cmd = build_whisper_command("w", Path("m"), Path("v"), 2, None, None, [(Path("a.wav"), Path("o"))])
    assert cmd[cmd.index("-l") + 1] == "auto"
    assert cmd[cmd.index("-mc") + 1] == "0"
    assert "--prompt" not in cmd
    assert "--carry-initial-prompt" not in cmd


def test_transcribe_many_uses_timeout_factor_times_audio_seconds(monkeypatch):
    monkeypatch.setattr(engines, "audio_duration", lambda p: 100.0)
    engine = WhisperCliEngine("whisper-cli", Path("m.bin"), Path("vad.bin"), 4)
    engine.load_seconds = 0.0
    seen_timeouts = []

    def fake_run(cmd, timeout):
        seen_timeouts.append(timeout)
        # write an empty transcription for every -of output prefix in the command
        for idx, tok in enumerate(cmd):
            if tok == "-of":
                Path(cmd[idx + 1] + ".json").write_text(json.dumps({"transcription": []}))

    monkeypatch.setattr(engine, "_run", fake_run)
    engine.transcribe_many([Path("a.wav")], "en")
    assert seen_timeouts == [1000.0]  # WHISPER_TIMEOUT_FACTOR (10.0) * 100.0 audio seconds


def test_transcribe_many_timeout_factor_overridable_by_env(monkeypatch):
    monkeypatch.setenv("EVAL_WHISPER_TIMEOUT_FACTOR", "20")
    monkeypatch.setattr(engines, "audio_duration", lambda p: 100.0)
    engine = WhisperCliEngine("whisper-cli", Path("m.bin"), Path("vad.bin"), 4)
    engine.load_seconds = 0.0
    seen_timeouts = []

    def fake_run(cmd, timeout):
        seen_timeouts.append(timeout)
        for idx, tok in enumerate(cmd):
            if tok == "-of":
                Path(cmd[idx + 1] + ".json").write_text(json.dumps({"transcription": []}))

    monkeypatch.setattr(engine, "_run", fake_run)
    engine.transcribe_many([Path("a.wav")], "en")
    assert seen_timeouts == [2000.0]


def test_load_runs_silence_probe_twice_and_keeps_warm_timing(monkeypatch):
    engine = WhisperCliEngine("whisper-cli", Path("m.bin"), Path("vad.bin"), 4)
    calls = []
    monkeypatch.setattr(engine, "_run", lambda cmd, timeout: calls.append(timeout))
    times = iter([0.0, 10.0, 10.0, 11.0])
    monkeypatch.setattr(engines.time, "perf_counter", lambda: next(times))

    engine.load([])

    assert len(calls) == 2
    assert engine.load_seconds == 1.0


def test_parse_whisper_json_uses_ms_offsets_and_skips_empty_text():
    text = json.dumps({"result": {"language": "id"}, "transcription": [
        {"offsets": {"from": 0, "to": 2500}, "text": " Halo semua."},
        {"offsets": {"from": 2500, "to": 3000}, "text": "  "},
        {"offsets": {"from": 3000, "to": 4200}, "text": " Oke."},
    ]})
    assert parse_whisper_json(text) == [AsrSegment(0.0, 2.5, "Halo semua."), AsrSegment(3.0, 4.2, "Oke.")]


def test_split_long_chunks_caps_duration_and_keeps_start_times():
    import numpy as np

    from meeting_eval.audio import SR
    from meeting_eval.engines import split_long_chunks

    chunks = [(1.0, np.zeros(31 * SR, dtype=np.float32)), (40.0, np.zeros(5 * SR, dtype=np.float32))]
    out = split_long_chunks(chunks, 15.0)
    assert [round(len(c) / SR, 3) for _, c in out] == [10.333, 10.333, 10.333, 5.0]
    assert [round(s, 3) for s, _ in out] == [1.0, 11.333, 21.667, 40.0]
    assert sum(len(c) for _, c in out[:3]) == 31 * SR


def test_clean_qwen_text_strips_leaked_prompt_markers():
    from meeting_eval.engines import clean_qwen_text

    assert clean_qwen_text("language Malay<asr_text>lak hasing juga language Indonesian<asr_text>nyanyi") == \
        "lak hasing juga nyanyi"
    assert clean_qwen_text("<asr_text>wisatawan yang bepergian") == "wisatawan yang bepergian"
    assert clean_qwen_text("Halo semua.") == "Halo semua."
