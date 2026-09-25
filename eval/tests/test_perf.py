import time

import psutil

from meeting_eval.perf import PeakRss, machine_profile


def test_machine_profile_fields(monkeypatch):
    monkeypatch.setenv("EVAL_MACHINE_ID", "test-box")
    p = machine_profile()
    assert p["machine_id"] == "test-box"
    assert p["tier"] in ("apple-silicon", "x86-cpu")
    assert p["physical_cores"] >= 1
    assert p["ram_gb"] > 0
    assert p["accelerator"] == ("metal (whisper.cpp); cpu (sherpa-onnx)" if p["tier"] == "apple-silicon" else "cpu")


def test_peak_rss_sees_allocation():
    baseline_mb = psutil.Process().memory_info().rss / 2**20
    with PeakRss(interval=0.05) as mem:
        block = b"x" * (64 * 2**20)
        time.sleep(0.3)
    assert len(block) == 64 * 2**20
    assert mem.peak_mb - baseline_mb > 50
