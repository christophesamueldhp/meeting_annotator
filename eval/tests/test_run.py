import json

from meeting_eval.candidates import AsrCandidate
from meeting_eval.datasets import RecordingSet
from meeting_eval.reference import Recording
from meeting_eval.run import completed, lang_for, run_all

PROFILE = {"machine_id": "box", "tier": "x86-cpu", "os": "t", "arch": "x", "cpu": "c",
           "physical_cores": 2, "ram_gb": 8.0}


def _lines(path):
    return [json.loads(line) for line in path.read_text().splitlines()]


def test_lang_for():
    forced = AsrCandidate("a", "whisper", "m")
    auto = AsrCandidate("b", "qwen", "m", lang_mode="auto")
    rec = lambda lang: Recording("r", None, lang, [])
    assert lang_for(forced, rec("mix")) == "id"
    assert lang_for(forced, rec("en")) == "en"
    assert lang_for(auto, rec("id")) is None


def test_run_all_records_failures_and_resumes(tmp_path):
    calls, fail = [], {"whisper-turbo-q5"}

    def asr_runner(cand, rset, threads):
        calls.append(cand.id)
        if cand.id in fail:
            raise RuntimeError("boom")
        return {"kind": "asr", "candidate": cand.id, "set": rset.name, "status": "ok"}

    loader = lambda name: RecordingSet(name, [], [])
    only = {"qwen3-0.6b-int8", "whisper-turbo-q5"}
    run_all(["fleurs-id"], {"asr"}, only, 2, PROFILE, tmp_path, asr_runner=asr_runner, loader=loader)
    lines = _lines(tmp_path / "box.jsonl")
    assert [l["kind"] for l in lines] == ["profile", "asr", "asr"]
    assert {l["candidate"]: l["status"] for l in lines[1:]} == {"qwen3-0.6b-int8": "ok", "whisper-turbo-q5": "failed"}
    assert "boom" in lines[2]["error"]

    fail.clear()
    calls.clear()
    run_all(["fleurs-id"], {"asr"}, only, 2, PROFILE, tmp_path, asr_runner=asr_runner, loader=loader)
    assert calls == ["whisper-turbo-q5"]


def test_completed_skips_truncated_line(tmp_path, capsys):
    path = tmp_path / "box.jsonl"
    path.write_text('{"kind": "asr", "candidate": "a", "set": "s", "status": "ok"}\n{"kind": "asr", "cand')

    done = completed(path)

    assert done == {("asr", "a", "s")}
    assert "box.jsonl" in capsys.readouterr().err


def test_glossary_variants_need_a_glossary(tmp_path):
    seen = []

    def asr_runner(cand, rset, threads):
        seen.append(cand.id)
        return {"kind": "asr", "candidate": cand.id, "set": rset.name, "status": "ok"}

    run_all(["internal"], {"asr"}, set(), 2, PROFILE, tmp_path, asr_runner=asr_runner,
            loader=lambda name: RecordingSet(name, [], []))
    assert "whisper-turbo-q5-auto" in seen
    assert not any(i.endswith("-glossary") for i in seen)
