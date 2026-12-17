import json
import subprocess
import sys
from pathlib import Path

import pytest

import meeting_eval.parity as parity
from meeting_eval.der import DerResult
from meeting_eval.parity import run_cli, within
from meeting_eval.reference import Recording, Segment


def test_within_tolerance_in_points():
    assert within(0.061, 0.068, 1.0)
    assert not within(0.061, 0.075, 1.0)


def test_run_cli_logs_stderr_on_called_process_error(tmp_path, monkeypatch, capsys):
    def fail(*args, **kwargs):
        raise subprocess.CalledProcessError(1, args[0], stderr="model file missing\n")

    monkeypatch.setattr(parity.subprocess, "run", fail)
    with pytest.raises(subprocess.CalledProcessError):
        run_cli(tmp_path / "annotator", tmp_path / "a.wav", tmp_path / "out")
    assert "model file missing" in capsys.readouterr().err


def test_main_passes_local_engine_and_exits_nonzero_on_failure(tmp_path, monkeypatch):
    seen_args = []
    fleurs_rec = Recording("f1", tmp_path / "f1", "id", [Segment("S", 0.0, 1.0, "halo", "id")])
    ami_rec = Recording("ES2004a", tmp_path / "ES2004a", "en", [Segment("A", 0.0, 1.0, "hello", "en")])

    class FakeSet:
        def __init__(self, recordings):
            self.recordings = recordings

    monkeypatch.setattr(parity, "load_set", lambda name, data_dir: FakeSet([fleurs_rec] if name == "fleurs-id" else [ami_rec]))
    monkeypatch.setattr(parity, "harness_record", lambda kind, cand, s: {"recordings": [{"id": "f1" if kind == "asr" else "ES2004a"}]})
    monkeypatch.setattr(parity, "score_asr_record", lambda rec, s: (parity.ErrorCount(0, 1), parity.ErrorCount(0, 4)))
    monkeypatch.setattr(parity, "score_diar_record", lambda rec, s: DerResult(0.0, 0.0, 0.0, 0.0))

    def fake_run_cli(cli, audio, out, *args):
        seen_args.append(args)
        return {"segments": [{"speaker": "A", "start": 0.0, "end": 1.0, "text": "wrong"}]}

    monkeypatch.setattr(parity, "run_cli", fake_run_cli)
    monkeypatch.setattr(sys, "argv", ["parity", "--cli", str(tmp_path / "annotator"), "--limit", "1"])

    with pytest.raises(SystemExit) as exc:
        parity.main()
    assert exc.value.code == 1
    assert len(seen_args) == 2
    for call_args in seen_args:
        assert "--engine" in call_args
        assert call_args[call_args.index("--engine") + 1] == "local"
