import json
from pathlib import Path

import httpx
import pytest

import meeting_eval.engines as engines
from meeting_eval.align import AsrSegment
from meeting_eval.engines import (OpenRouterEngine, WhisperCliEngine, build_whisper_command,
                                  clean_openrouter_text, openrouter_instruction, openrouter_request,
                                  parse_whisper_json)


def test_build_whisper_command_forced_language_with_prompt():
    cmd = build_whisper_command("whisper-cli", Path("m.bin"), Path("vad.bin"), 4, "id", "Qwen, Tauri",
                                [(Path("a.wav"), Path("out/0")), (Path("b.wav"), Path("out/1"))])
    assert cmd[:3] == ["whisper-cli", "-m", "m.bin"]
    assert cmd[cmd.index("-l") + 1] == "id"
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
        for idx, tok in enumerate(cmd):
            if tok == "-of":
                Path(cmd[idx + 1] + ".json").write_text(json.dumps({"transcription": []}))

    monkeypatch.setattr(engine, "_run", fake_run)
    engine.transcribe_many([Path("a.wav")], "en")
    assert seen_timeouts == [1000.0]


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


def test_openrouter_request_shape_and_instruction():
    body = openrouter_request("mistralai/voxtral-small-24b-2507", "Transcribe", b"abc")
    part = body["messages"][0]["content"][1]
    assert part == {"type": "input_audio", "input_audio": {"data": "YWJj", "format": "wav"}}
    assert body["reasoning"] == {"enabled": False}
    assert "Do not translate" in openrouter_instruction("id", ["Tauri"])
    assert "Tauri" in openrouter_instruction("id", ["Tauri"])
    assert clean_openrouter_text('Transcript: "halo semua"') == "halo semua"
    assert clean_openrouter_text('<think>reasoning\nmore</think>Transcript: "halo semua"') == "halo semua"


def test_openrouter_engine_rejects_models_off_the_allowlist(tmp_path):
    with pytest.raises(ValueError):
        OpenRouterEngine("google/gemini-2.5-flash", tmp_path / "vad.onnx", "key")


def test_openrouter_engine_retries_rate_limits(tmp_path):
    calls = []

    def handler(request: httpx.Request) -> httpx.Response:
        calls.append(request)
        if len(calls) == 1:
            return httpx.Response(429, json={"error": {"message": "slow down"}})
        return httpx.Response(200, json={"choices": [{"message": {"content": "halo"}}]})

    client = httpx.Client(transport=httpx.MockTransport(handler))
    engine = OpenRouterEngine("mistralai/voxtral-small-24b-2507", tmp_path / "vad.onnx", "key", client=client, backoff=0)
    assert engine.request_text(b"wav", "id") == "halo"
    assert len(calls) == 2
    assert calls[0].headers["authorization"] == "Bearer key"


def test_openrouter_engine_treats_a_null_error_field_as_absent(tmp_path):
    def handler(request: httpx.Request) -> httpx.Response:
        return httpx.Response(200, json={"error": None, "choices": [{"message": {"content": "halo"}}]})

    client = httpx.Client(transport=httpx.MockTransport(handler))
    engine = OpenRouterEngine("mistralai/voxtral-small-24b-2507", tmp_path / "vad.onnx", "key", client=client, backoff=0)
    assert engine.request_text(b"wav", "id") == "halo"


def test_openrouter_engine_retries_a_200_with_an_error_body(tmp_path):
    calls = []

    def handler(request: httpx.Request) -> httpx.Response:
        calls.append(request)
        if len(calls) == 1:
            return httpx.Response(200, json={"error": {"message": "provider failed"}})
        return httpx.Response(200, json={"choices": [{"message": {"content": "halo"}}]})

    client = httpx.Client(transport=httpx.MockTransport(handler))
    engine = OpenRouterEngine("mistralai/voxtral-small-24b-2507", tmp_path / "vad.onnx", "key", client=client, backoff=0)
    assert engine.request_text(b"wav", "id") == "halo"
    assert len(calls) == 2


def test_openrouter_engine_does_not_retry_auth_errors(tmp_path):
    calls = []

    def handler(request: httpx.Request) -> httpx.Response:
        calls.append(request)
        return httpx.Response(401, json={"error": {"message": "No auth credentials found"}})

    client = httpx.Client(transport=httpx.MockTransport(handler))
    engine = OpenRouterEngine("mistralai/voxtral-small-24b-2507", tmp_path / "vad.onnx", "key", client=client, backoff=0)
    with pytest.raises(RuntimeError):
        engine.request_text(b"wav", "id")
    assert len(calls) == 1


def test_openrouter_engine_honours_retry_after_over_the_default_backoff(tmp_path, monkeypatch):
    calls = []
    sleeps = []
    monkeypatch.setattr(engines.time, "sleep", lambda s: sleeps.append(s))

    def handler(request: httpx.Request) -> httpx.Response:
        calls.append(request)
        if len(calls) == 1:
            return httpx.Response(429, headers={"retry-after": "1"}, json={"error": {"message": "slow down"}})
        return httpx.Response(200, json={"choices": [{"message": {"content": "ok"}}]})

    client = httpx.Client(transport=httpx.MockTransport(handler))
    engine = OpenRouterEngine("mistralai/voxtral-small-24b-2507", tmp_path / "vad.onnx", "key", client=client,
                             backoff=100)
    assert engine.request_text(b"wav", "id") == "ok"
    assert sleeps == [1.0]


def test_openrouter_engine_retries_408(tmp_path):
    calls = []

    def handler(request: httpx.Request) -> httpx.Response:
        calls.append(request)
        if len(calls) == 1:
            return httpx.Response(408, json={"error": {"message": "request timed out"}})
        return httpx.Response(200, json={"choices": [{"message": {"content": "halo"}}]})

    client = httpx.Client(transport=httpx.MockTransport(handler))
    engine = OpenRouterEngine("mistralai/voxtral-small-24b-2507", tmp_path / "vad.onnx", "key", client=client, backoff=0)
    assert engine.request_text(b"wav", "id") == "halo"
    assert len(calls) == 2


def test_openrouter_engine_raises_on_null_content(tmp_path):
    def handler(request: httpx.Request) -> httpx.Response:
        return httpx.Response(200, json={"choices": [{"message": {"content": None}}]})

    client = httpx.Client(transport=httpx.MockTransport(handler))
    engine = OpenRouterEngine("mistralai/voxtral-small-24b-2507", tmp_path / "vad.onnx", "key", client=client, backoff=0)
    with pytest.raises(RuntimeError):
        engine.request_text(b"wav", "id")


@pytest.mark.parametrize("payload", [[], {}, {"choices": []}, {"choices": [{}]}, {"choices": [{"message": {}}]}])
def test_openrouter_engine_raises_runtime_error_on_malformed_response(tmp_path, payload):
    client = httpx.Client(transport=httpx.MockTransport(lambda req: httpx.Response(200, json=payload)))
    engine = OpenRouterEngine("mistralai/voxtral-small-24b-2507", tmp_path / "vad.onnx", "key", client=client, backoff=0)
    with pytest.raises(RuntimeError, match="malformed OpenRouter response"):
        engine.request_text(b"wav", "id")


def test_openrouter_engine_http_error_does_not_leak_raw_body_or_key(tmp_path):
    secret = "sk-or-secret-token"

    def handler(request: httpx.Request) -> httpx.Response:
        return httpx.Response(
            401,
            json={"error": {"type": "authentication_error", "message": f"Rejected bearer {secret}"}},
        )

    client = httpx.Client(transport=httpx.MockTransport(handler))
    engine = OpenRouterEngine("mistralai/voxtral-small-24b-2507", tmp_path / "vad.onnx", secret, client=client, backoff=0)
    with pytest.raises(RuntimeError) as exc:
        engine.request_text(b"wav", "id")
    assert "401" in str(exc.value)
    assert "authentication_error" in str(exc.value)
    assert secret not in str(exc.value)


def test_openrouter_engine_closes_owned_client(tmp_path):
    with OpenRouterEngine("mistralai/voxtral-small-24b-2507", tmp_path / "vad.onnx", "key") as engine:
        assert not engine.client.is_closed
    assert engine.client.is_closed


def test_transcribe_many_sends_a_short_recording_as_one_whole_request(tmp_path):
    import numpy as np

    from meeting_eval.audio import SR, write_wav16k

    calls = []

    def handler(request: httpx.Request) -> httpx.Response:
        calls.append(request)
        return httpx.Response(200, json={"choices": [{"message": {"content": "halo"}}]})

    client = httpx.Client(transport=httpx.MockTransport(handler))
    engine = OpenRouterEngine("mistralai/voxtral-small-24b-2507", tmp_path / "vad.onnx", "key", client=client, backoff=0)
    wav = tmp_path / "rec.wav"
    write_wav16k(wav, np.zeros(3 * SR, dtype=np.float32))

    (segments,), _ = engine.transcribe_many([wav], "id")

    assert len(calls) == 1
    assert segments == [AsrSegment(0.0, 3.0, "halo")]
