import json

import numpy as np
import pytest

from meeting_eval.audio import SR, write_wav16k
from meeting_eval.reference import Recording, Segment, save_recording
from meeting_eval.report import Option, build_report, choose, choose_diarization


def test_choose_prefers_accuracy_within_budget():
    opts = [Option("fast", 0.20, 0.10, 0.1), Option("best", 0.10, 0.05, 0.6), Option("mid", 0.15, 0.07, 0.4)]
    assert choose(opts, 0.5).candidate == "mid"
    assert choose(opts, 0.05) is None


def test_choose_breaks_ties_on_cer():
    assert choose([Option("a", 0.1, 0.09, 0.1), Option("b", 0.1, 0.05, 0.1)], 0.5).candidate == "b"


def test_choose_diarization_budget_and_fallback():
    opts = [Option("good", 0.10, 0.0, 0.30), Option("fast", 0.20, 0.0, 0.05)]
    assert choose_diarization(opts, asr_rtf=0.1, budget=0.5) == (opts[0], True)
    assert choose_diarization(opts, asr_rtf=0.3, budget=0.5) == (opts[1], True)
    assert choose_diarization(opts, asr_rtf=0.6, budget=0.5) == (opts[1], False)


def test_load_results_skips_truncated_line(tmp_path, capsys):
    results = tmp_path / "results"
    results.mkdir()
    lines = [
        json.dumps({"kind": "profile", "machine_id": "box", "tier": "x86-cpu", "os": "t", "arch": "x",
                    "cpu": "c", "physical_cores": 2, "ram_gb": 8.0}),
        '{"kind": "asr", "cand',
    ]
    (results / "box.jsonl").write_text("\n".join(lines))

    report = build_report(results, tmp_path / "data")

    assert "box.jsonl" in capsys.readouterr().err
    assert "Model selection report" in report


def _asr(cand, set_name, process, segments_by_rec):
    return {"kind": "asr", "candidate": cand, "set": set_name, "status": "ok", "machine": "box",
            "load_sec": 1.0, "process_sec": process, "audio_sec": 10.0, "rtf": process / 10, "peak_rss_mb": 500.0,
            "recordings": [{"id": rid, "segments": segs} for rid, segs in segments_by_rec.items()]}


def test_machines_table_has_accelerator_column(tmp_path):
    data, results = tmp_path / "data", tmp_path / "results"
    results.mkdir()
    lines = [
        {"kind": "profile", "machine_id": "box", "tier": "x86-cpu", "os": "t", "arch": "x", "cpu": "c",
         "physical_cores": 4, "ram_gb": 16.0, "accelerator": "cpu"},
        {"kind": "profile", "machine_id": "old-box", "tier": "x86-cpu", "os": "t", "arch": "x", "cpu": "c",
         "physical_cores": 4, "ram_gb": 16.0},  # older profile, no accelerator field
    ]
    (results / "box.jsonl").write_text("\n".join(json.dumps(l) for l in lines) + "\n")

    report = build_report(results, data)
    machines_table = report.split("## Machines", 1)[1].split("##", 1)[0]

    assert "accelerator" in machines_table
    header, _sep, box_row, old_box_row = [l for l in machines_table.splitlines() if l.startswith("|")][0:4]
    assert box_row.rstrip("|").split("|")[-1].strip() == "cpu"
    assert old_box_row.rstrip("|").split("|")[-1].strip() == "–"


def test_build_report_skips_sets_missing_from_data_dir(tmp_path):
    data, results = tmp_path / "data", tmp_path / "results"
    results.mkdir()
    lines = [
        {"kind": "profile", "machine_id": "box", "tier": "x86-cpu", "os": "t", "arch": "x", "cpu": "c",
         "physical_cores": 4, "ram_gb": 16.0},
        _asr("qwen3-0.6b-int8", "internal", 1.0, {"i1": [{"start": 0.0, "end": 1.0, "text": "halo"}]}),
    ]
    (results / "box.jsonl").write_text("\n".join(json.dumps(l) for l in lines) + "\n")

    report = build_report(results, data)

    assert "results for sets not present in data/ were skipped: internal" in report


def test_build_report_flags_records_scored_on_a_different_recording_subset(tmp_path):
    data, results = tmp_path / "data", tmp_path / "results"
    fleurs = Recording("u1", data / "fleurs-id" / "u1", "id", [Segment("S", 0.0, 1.0, "halo apa kabar", "id")])
    save_recording(fleurs)
    write_wav16k(fleurs.audio, np.zeros(SR, dtype=np.float32))
    seg = lambda s, e, t: {"start": s, "end": e, "text": t}
    record = _asr("qwen3-0.6b-int8", "fleurs-id", 1.0, {"u1": [seg(0.0, 1.0, "halo apa kabar")]})
    record["recording_ids"] = ["u1", "u2"]  # current set only has u1
    lines = [
        {"kind": "profile", "machine_id": "box", "tier": "x86-cpu", "os": "t", "arch": "x", "cpu": "c",
         "physical_cores": 4, "ram_gb": 16.0},
        record,
    ]
    results.mkdir()
    (results / "box.jsonl").write_text("\n".join(json.dumps(l) for l in lines) + "\n")

    report = build_report(results, data)

    assert ("scored on a different recording subset than the current data: "
           "qwen3-0.6b-int8/fleurs-id@box") in report
    assert "Live RTF is measured on FLEURS" in report
    assert "inflates Qwen cpWER" in report
    assert "--carry-initial-prompt with a prompt-sized -mc" in report


def test_diar_note_uses_fastest_asr_rtf_when_none_qualifies(tmp_path):
    pytest.importorskip("meeteval")
    data, results = tmp_path / "data", tmp_path / "results"
    fleurs = Recording("u1", data / "fleurs-id" / "u1", "id", [Segment("S", 0.0, 1.0, "halo apa kabar", "id")])
    ami = Recording("m1", data / "ami" / "m1", "en", [Segment("A", 0.0, 2.0, "good morning", "en"),
                                                     Segment("B", 3.0, 5.0, "hello there", "en")])
    for rec in (fleurs, ami):
        save_recording(rec)
        write_wav16k(rec.audio, np.zeros(SR, dtype=np.float32))
    seg = lambda s, e, t: {"start": s, "end": e, "text": t}
    ami_hyp = {"m1": [seg(0.0, 2.0, "good morning"), seg(3.0, 5.0, "hello there")]}
    lines = [
        {"kind": "profile", "machine_id": "box", "tier": "x86-cpu", "os": "t", "arch": "x", "cpu": "c",
         "physical_cores": 4, "ram_gb": 16.0},
        _asr("qwen3-0.6b-int8", "fleurs-id", 1.0, {"u1": [seg(0.0, 1.0, "halo apa kabar")]}),
        _asr("qwen3-0.6b-int8", "ami", 8.0, ami_hyp),  # rtf 0.8, over budget
        _asr("whisper-turbo-q5", "fleurs-id", 2.0, {"u1": [seg(0.0, 1.0, "halo apa")]}),
        _asr("whisper-turbo-q5", "ami", 6.0, ami_hyp),  # rtf 0.6, over budget but fastest
        {"kind": "diar", "candidate": "seg30-campplus-zh-en-auto", "set": "ami", "status": "ok", "machine": "box",
         "load_sec": 0.2, "process_sec": 1.0, "audio_sec": 10.0, "rtf": 0.1, "peak_rss_mb": 300.0,
         "recordings": [{"id": "m1", "turns": [{"speaker": "spk0", "start": 0.0, "end": 2.0},
                                               {"speaker": "spk1", "start": 3.0, "end": 5.0}]}]},
    ]
    results.mkdir()
    (results / "box.jsonl").write_text("\n".join(json.dumps(l) for l in lines) + "\n")

    report = build_report(results, data)
    final_line = next(l for l in report.splitlines() if l.startswith("- Final-pass ASR"))
    diar_line = next(l for l in report.splitlines() if l.startswith("- Diarization"))

    assert "none qualifies" in final_line
    assert "nothing fits" in diar_line
    assert "42 min" in diar_line  # (0.6 fastest-ASR RTF + 0.1 diar RTF) * 60


def test_ranking_stays_on_fleurs_when_internal_incomplete(tmp_path):
    data, results = tmp_path / "data", tmp_path / "results"
    fleurs = Recording("u1", data / "fleurs-id" / "u1", "id", [Segment("S", 0.0, 1.0, "halo apa kabar", "id")])
    internal = Recording("i1", data / "internal" / "i1", "id", [Segment("S", 0.0, 1.0, "halo apa kabar", "id")])
    for rec in (fleurs, internal):
        save_recording(rec)
        write_wav16k(rec.audio, np.zeros(SR, dtype=np.float32))
    seg = lambda s, e, t: {"start": s, "end": e, "text": t}
    lines = [
        {"kind": "profile", "machine_id": "box", "tier": "x86-cpu", "os": "t", "arch": "x", "cpu": "c",
         "physical_cores": 4, "ram_gb": 16.0},
        _asr("qwen3-0.6b-int8", "fleurs-id", 1.0, {"u1": [seg(0.0, 1.0, "halo apa kabar")]}),
        _asr("qwen3-0.6b-int8", "internal", 1.0, {"i1": [seg(0.0, 1.0, "halo apa kabar")]}),
        _asr("whisper-turbo-q5", "fleurs-id", 2.0, {"u1": [seg(0.0, 1.0, "halo apa")]}),
    ]
    results.mkdir()
    (results / "box.jsonl").write_text("\n".join(json.dumps(l) for l in lines) + "\n")

    report = build_report(results, data)
    final_line = next(l for l in report.splitlines() if l.startswith("- Final-pass ASR"))
    decisions = report.split("## Decisions", 1)[1]
    missing_line = next(l for l in decisions.splitlines() if "missing" in l.lower())

    assert "fleurs-id" in final_line
    assert "whisper-turbo-q5" in missing_line
    assert "qwen3-0.6b-int8" not in missing_line


def test_final_pass_rtf_is_max_across_tier_machines(tmp_path):
    data, results = tmp_path / "data", tmp_path / "results"
    fleurs = Recording("u1", data / "fleurs-id" / "u1", "id", [Segment("S", 0.0, 1.0, "halo apa kabar", "id")])
    ami = Recording("m1", data / "ami" / "m1", "en", [Segment("A", 0.0, 2.0, "good morning", "en")])
    for rec in (fleurs, ami):
        save_recording(rec)
        write_wav16k(rec.audio, np.zeros(SR, dtype=np.float32))
    seg = lambda s, e, t: {"start": s, "end": e, "text": t}
    fleurs_hyp = {"u1": [seg(0.0, 1.0, "halo apa kabar")]}
    ami_hyp = {"m1": [seg(0.0, 2.0, "good morning")]}

    def asr(cand, set_name, process, hyp, machine):
        r = _asr(cand, set_name, process, hyp)
        r["machine"] = machine
        return r

    def profile(mid):
        return {"kind": "profile", "machine_id": mid, "tier": "apple-silicon", "os": "t", "arch": "arm64",
                "cpu": "m", "physical_cores": 4, "ram_gb": 16.0}

    results.mkdir()
    (results / "mac-a.jsonl").write_text("\n".join(json.dumps(l) for l in [
        profile("mac-a"),
        asr("whisper-turbo-q5", "fleurs-id", 2.0, fleurs_hyp, "mac-a"),
        asr("whisper-turbo-q5", "ami", 2.0, ami_hyp, "mac-a"),  # rtf 0.2
    ]) + "\n")
    (results / "mac-b.jsonl").write_text("\n".join(json.dumps(l) for l in [
        profile("mac-b"),
        asr("whisper-turbo-q5", "ami", 6.0, ami_hyp, "mac-b"),  # rtf 0.6
    ]) + "\n")

    report = build_report(results, data)
    final_line = next(l for l in report.splitlines() if l.startswith("- Final-pass ASR"))

    assert "none qualifies" in final_line  # tier RTF = max(0.2, 0.6) = 0.6 > 0.5 budget


def test_build_report_end_to_end(tmp_path):
    pytest.importorskip("meeteval")
    data, results = tmp_path / "data", tmp_path / "results"
    fleurs = Recording("u1", data / "fleurs-id" / "u1", "id", [Segment("S", 0.0, 1.0, "halo apa kabar", "id")])
    ami = Recording("m1", data / "ami" / "m1", "en", [Segment("A", 0.0, 2.0, "good morning", "en"),
                                                     Segment("B", 3.0, 5.0, "hello there", "en")])
    for rec in (fleurs, ami):
        save_recording(rec)
        write_wav16k(rec.audio, np.zeros(SR, dtype=np.float32))
    seg = lambda s, e, t: {"start": s, "end": e, "text": t}
    ami_hyp = {"m1": [seg(0.0, 2.0, "good morning"), seg(3.0, 5.0, "hello there")]}
    lines = [
        {"kind": "profile", "machine_id": "box", "tier": "x86-cpu", "os": "t", "arch": "x", "cpu": "c",
         "physical_cores": 4, "ram_gb": 16.0},
        _asr("qwen3-0.6b-int8", "fleurs-id", 1.0, {"u1": [seg(0.0, 1.0, "halo apa kabar")]}),
        _asr("qwen3-0.6b-int8", "ami", 6.0, ami_hyp),
        _asr("whisper-turbo-q5", "fleurs-id", 2.0, {"u1": [seg(0.0, 1.0, "halo apa")]}),
        _asr("whisper-turbo-q5", "ami", 2.0, ami_hyp),
        {"kind": "diar", "candidate": "seg30-campplus-zh-en-auto", "set": "ami", "status": "ok", "machine": "box",
         "load_sec": 0.2, "process_sec": 1.0, "audio_sec": 10.0, "rtf": 0.1, "peak_rss_mb": 300.0,
         "recordings": [{"id": "m1", "turns": [{"speaker": "spk0", "start": 0.0, "end": 2.0},
                                               {"speaker": "spk1", "start": 3.0, "end": 5.0}]}]},
    ]
    results.mkdir()
    (results / "box.jsonl").write_text("\n".join(json.dumps(l) for l in lines) + "\n")

    report = build_report(results, data)
    final_line = next(l for l in report.splitlines() if l.startswith("- Final-pass ASR"))
    live_line = next(l for l in report.splitlines() if l.startswith("- Live ASR"))
    diar_line = next(l for l in report.splitlines() if l.startswith("- Diarization"))
    assert "**whisper-turbo-q5**" in final_line
    assert "**qwen3-0.6b-int8**" in live_line
    assert "**seg30-campplus-zh-en-auto**" in diar_line
    assert "provisional" in report  # no internal recordings
