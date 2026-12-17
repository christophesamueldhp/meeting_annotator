import json
import subprocess
from pathlib import Path

import pytest

import meeting_eval.echo as echo_mod
from meeting_eval.echo import load_script, owner_text, score, transcribe


def test_load_script_reads_class_and_sentence(tmp_path: Path):
    p = tmp_path / "s.txt"
    p.write_text("id: Satu dua.\n\nmix: Three empat.\n", encoding="utf-8")
    assert load_script(p) == [("id", "Satu dua."), ("mix", "Three empat.")]


def test_owner_text_joins_owner_segments_in_time_order():
    t = {"segments": [
        {"speaker": "Saya", "start": 5.0, "text": "dua"},
        {"speaker": "spk0", "start": 1.0, "text": "lain"},
        {"speaker": "Saya", "start": 2.0, "text": "satu"},
    ]}
    assert owner_text(t) == "satu dua"


def test_score_is_zero_for_a_perfect_owner_transcript():
    s = score([("id", "Satu dua."), ("mix", "tiga empat")], "satu dua tiga empat")
    assert s == {"wer": 0.0, "wer_id": 0.0, "wer_mix": 0.0, "insertions": 0}


def test_score_attributes_errors_to_sentence_classes():
    s = score([("id", "satu dua"), ("mix", "tiga empat")], "satu x tiga empat lima")
    assert s == {"wer": 0.5, "wer_id": 0.5, "wer_mix": 0.5, "insertions": 1}


def test_leading_insertions_count_for_the_first_sentence():
    s = score([("id", "satu"), ("mix", "dua")], "halo satu dua")
    assert s == {"wer": 0.5, "wer_id": 1.0, "wer_mix": 0.0, "insertions": 1}


def test_score_rejects_empty_script():
    with pytest.raises(ValueError, match="no reference words"):
        score([], "halo")
    with pytest.raises(ValueError, match="no reference words"):
        score([("id", "...")], "halo")


def test_transcribe_passes_selected_engine(tmp_path, monkeypatch):
    seen = []

    def fake_run(cmd, check=True, capture_output=True, text=True):
        seen.append(cmd)
        out = Path(cmd[cmd.index("--out") + 1])
        (out / "audio.json").write_text(json.dumps({"segments": []}), encoding="utf-8")
        return subprocess.CompletedProcess(cmd, 0)

    monkeypatch.setattr(echo_mod.subprocess, "run", fake_run)
    out_dir = tmp_path / "out"
    out_dir.mkdir()
    transcribe(tmp_path / "annotator", tmp_path / "meeting", "full", "id", out_dir, engine="local")
    assert seen[0][seen[0].index("--engine") + 1] == "local"
