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

    assert done == {("asr", "a", "s"): None}
    assert "box.jsonl" in capsys.readouterr().err


def test_run_all_reruns_job_when_set_gained_a_recording(tmp_path):
    calls = []

    def asr_runner(cand, rset, threads):
        calls.append(cand.id)
        return {"kind": "asr", "candidate": cand.id, "set": rset.name, "status": "ok",
                "recording_ids": sorted(r.id for r in rset.recordings)}

    only = {"qwen3-0.6b-int8"}
    small = RecordingSet("fleurs-id", [Recording("r1", None, "id", [])], [])
    run_all(["fleurs-id"], {"asr"}, only, 2, PROFILE, tmp_path, asr_runner=asr_runner, loader=lambda name: small)
    assert calls == ["qwen3-0.6b-int8"]

    calls.clear()
    grown = RecordingSet("fleurs-id", [Recording("r1", None, "id", []), Recording("r2", None, "id", [])], [])
    run_all(["fleurs-id"], {"asr"}, only, 2, PROFILE, tmp_path, asr_runner=asr_runner, loader=lambda name: grown)
    assert calls == ["qwen3-0.6b-int8"]  # reran because the recording ids changed


def test_run_all_skips_record_without_recording_ids(tmp_path):
    calls = []

    def asr_runner(cand, rset, threads):
        calls.append(cand.id)
        return {"kind": "asr", "candidate": cand.id, "set": rset.name, "status": "ok"}  # no recording_ids

    only = {"qwen3-0.6b-int8"}
    rset = RecordingSet("fleurs-id", [Recording("r1", None, "id", [])], [])
    run_all(["fleurs-id"], {"asr"}, only, 2, PROFILE, tmp_path, asr_runner=asr_runner, loader=lambda name: rset)
    assert calls == ["qwen3-0.6b-int8"]

    calls.clear()
    run_all(["fleurs-id"], {"asr"}, only, 2, PROFILE, tmp_path, asr_runner=asr_runner, loader=lambda name: rset)
    assert calls == []  # still considered done: older records without the field are never rerun


def test_cloud_candidates_are_skipped_without_api_key(tmp_path, monkeypatch):
    monkeypatch.delenv("OPENROUTER_API_KEY", raising=False)
    seen = []

    def asr_runner(cand, rset, threads):
        seen.append(cand.id)
        return {"kind": "asr", "candidate": cand.id, "set": rset.name, "status": "ok"}

    run_all(["fleurs-id"], {"asr"}, set(), 2, PROFILE, tmp_path, asr_runner=asr_runner,
            loader=lambda name: RecordingSet(name, [], []))
    assert seen and not any(i.startswith("openrouter-") for i in seen)


def test_cloud_candidates_run_only_when_named_in_only(tmp_path, monkeypatch, capsys):
    monkeypatch.setenv("OPENROUTER_API_KEY", "fake-key")
    seen = []

    def asr_runner(cand, rset, threads):
        seen.append(cand.id)
        return {"kind": "asr", "candidate": cand.id, "set": rset.name, "status": "ok"}

    run_all(["fleurs-id"], {"asr"}, set(), 2, PROFILE, tmp_path, asr_runner=asr_runner,
            loader=lambda name: RecordingSet(name, [], []))
    assert not any(i.startswith("openrouter-") for i in seen)
    assert "must be named with --only" in capsys.readouterr().err

    seen.clear()
    run_all(["fleurs-id"], {"asr"}, {"openrouter-voxtral-small"}, 2, PROFILE, tmp_path, asr_runner=asr_runner,
            loader=lambda name: RecordingSet(name, [], []))
    assert seen == ["openrouter-voxtral-small"]


def test_cloud_candidate_named_in_only_still_needs_a_non_blank_key(tmp_path, monkeypatch, capsys):
    monkeypatch.setenv("OPENROUTER_API_KEY", "   ")  # blank after stripping
    seen = []

    def asr_runner(cand, rset, threads):
        seen.append(cand.id)
        return {"kind": "asr", "candidate": cand.id, "set": rset.name, "status": "ok"}

    run_all(["fleurs-id"], {"asr"}, {"openrouter-voxtral-small"}, 2, PROFILE, tmp_path, asr_runner=asr_runner,
            loader=lambda name: RecordingSet(name, [], []))
    assert seen == []
    assert "OPENROUTER_API_KEY missing or blank" in capsys.readouterr().err


def test_glossary_variants_need_a_glossary(tmp_path):
    seen = []

    def asr_runner(cand, rset, threads):
        seen.append(cand.id)
        return {"kind": "asr", "candidate": cand.id, "set": rset.name, "status": "ok"}

    run_all(["internal"], {"asr"}, set(), 2, PROFILE, tmp_path, asr_runner=asr_runner,
            loader=lambda name: RecordingSet(name, [], []))
    assert "whisper-turbo-q5-auto" in seen
    assert not any(i.endswith("-glossary") for i in seen)
