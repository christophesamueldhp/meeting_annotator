import os
import platform
import re
import subprocess
import sys
import threading

import psutil


def tier() -> str:
    return "apple-silicon" if sys.platform == "darwin" and platform.machine() == "arm64" else "x86-cpu"


def cpu_name() -> str:
    if sys.platform == "darwin":
        out = subprocess.run(["sysctl", "-n", "machdep.cpu.brand_string"], capture_output=True, text=True)
        return out.stdout.strip() or "unknown"
    if sys.platform == "win32":
        try:
            import winreg
            key = winreg.OpenKey(winreg.HKEY_LOCAL_MACHINE, r"HARDWARE\DESCRIPTION\System\CentralProcessor\0")
            name, _ = winreg.QueryValueEx(key, "ProcessorNameString")
            return name.strip() or "unknown"
        except OSError:
            return platform.processor() or "unknown"
    return platform.processor() or "unknown"


def machine_id() -> str:
    if os.environ.get("EVAL_MACHINE_ID"):
        return os.environ["EVAL_MACHINE_ID"]
    return re.sub(r"[^A-Za-z0-9_-]+", "-", platform.node()).strip("-").lower() or "machine"


def default_threads() -> int:
    """Physical cores; on Apple Silicon only the performance cores (efficiency cores slow onnxruntime down)."""
    if tier() == "apple-silicon":
        out = subprocess.run(["sysctl", "-n", "hw.perflevel0.physicalcpu"], capture_output=True, text=True)
        if out.stdout.strip().isdigit():
            return int(out.stdout)
    return psutil.cpu_count(logical=False) or 1


def machine_profile() -> dict:
    t = tier()
    return {
        "machine_id": machine_id(),
        "tier": t,
        "os": platform.platform(),
        "arch": platform.machine(),
        "cpu": cpu_name(),
        "physical_cores": default_threads(),
        "ram_gb": round(psutil.virtual_memory().total / 2**30, 1),
        "accelerator": "metal (whisper.cpp); cpu (sherpa-onnx)" if t == "apple-silicon" else "cpu",
    }


class PeakRss:
    """Tracks the peak resident memory of this process plus its children (e.g. whisper-cli)."""

    def __init__(self, interval: float = 0.1):
        self.interval = interval
        self._peak = 0
        self._stop = threading.Event()
        self._thread: threading.Thread | None = None

    def _sample(self) -> None:
        total = 0
        try:
            proc = psutil.Process()
            total = proc.memory_info().rss
            for child in proc.children(recursive=True):
                try:
                    total += child.memory_info().rss
                except psutil.Error:
                    pass
        except psutil.Error:
            pass
        self._peak = max(self._peak, total)

    def _loop(self) -> None:
        while not self._stop.wait(self.interval):
            self._sample()

    def __enter__(self) -> "PeakRss":
        self._sample()
        self._thread = threading.Thread(target=self._loop, daemon=True)
        self._thread.start()
        return self

    def __exit__(self, *exc) -> None:
        self._stop.set()
        self._thread.join()
        self._sample()

    @property
    def peak_mb(self) -> float:
        return round(self._peak / 2**20, 1)
