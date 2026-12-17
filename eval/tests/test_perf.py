import time

import psutil

from meeting_eval.perf import PeakRss, machine_id, machine_profile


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


def test_machine_id_sanitizes_eval_machine_id_env(monkeypatch):
    monkeypatch.setenv("EVAL_MACHINE_ID", "../../evil")
    assert machine_id() == "evil"
    monkeypatch.setenv("EVAL_MACHINE_ID", "../foo/bar..baz")
    assert machine_id() == "foo-bar-baz"
    monkeypatch.setenv("EVAL_MACHINE_ID", "../../")
    assert machine_id() == "machine"


def test_default_threads_uses_performance_cores_on_apple_silicon():
    import psutil

    from meeting_eval.perf import default_threads, tier

    n = default_threads()
    assert 1 <= n <= (psutil.cpu_count(logical=False) or 1)
    if tier() == "apple-silicon":
        import subprocess
        perf = int(subprocess.run(["sysctl", "-n", "hw.perflevel0.physicalcpu"], capture_output=True, text=True).stdout)
        assert n == perf
