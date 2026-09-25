import json
from pathlib import Path

from meeting_eval.align import AsrSegment
from meeting_eval.engines import build_whisper_command, parse_whisper_json


def test_build_whisper_command_forced_language_with_prompt():
    cmd = build_whisper_command("whisper-cli", Path("m.bin"), Path("vad.bin"), 4, "id", "Qwen, Tauri",
                                [(Path("a.wav"), Path("out/0")), (Path("b.wav"), Path("out/1"))])
    assert cmd[:3] == ["whisper-cli", "-m", "m.bin"]
    assert cmd[cmd.index("-l") + 1] == "id"
    assert cmd[cmd.index("-mc") + 1] == "0"
    assert "--vad" in cmd and cmd[cmd.index("-vm") + 1] == "vad.bin"
    assert cmd[cmd.index("--prompt") + 1] == "Qwen, Tauri"
    assert cmd[-8:] == ["-f", "a.wav", "-of", str(Path("out/0")), "-f", "b.wav", "-of", str(Path("out/1"))]


def test_build_whisper_command_auto_language_without_prompt():
    cmd = build_whisper_command("w", Path("m"), Path("v"), 2, None, None, [(Path("a.wav"), Path("o"))])
    assert cmd[cmd.index("-l") + 1] == "auto"
    assert "--prompt" not in cmd


def test_parse_whisper_json_uses_ms_offsets_and_skips_empty_text():
    text = json.dumps({"result": {"language": "id"}, "transcription": [
        {"offsets": {"from": 0, "to": 2500}, "text": " Halo semua."},
        {"offsets": {"from": 2500, "to": 3000}, "text": "  "},
        {"offsets": {"from": 3000, "to": 4200}, "text": " Oke."},
    ]})
    assert parse_whisper_json(text) == [AsrSegment(0.0, 2.5, "Halo semua."), AsrSegment(3.0, 4.2, "Oke.")]
