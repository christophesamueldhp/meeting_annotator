import hashlib
import io
import json
import tarfile

import pytest

from meeting_eval.models import MODELS, ChecksumError, ModelFile, ensure_model, model_root

URL = "https://example.invalid/a.bin"


def _writer(payload: bytes, calls: list):
    def download(url, dest):
        calls.append(url)
        dest.parent.mkdir(parents=True, exist_ok=True)
        dest.write_bytes(payload)
    return download


def test_first_download_pins_then_verifies_without_redownload(tmp_path, monkeypatch):
    monkeypatch.setitem(MODELS, "fake", [ModelFile(URL, "a.bin")])
    calls, lock = [], tmp_path / "lock.json"
    for _ in range(2):
        ensure_model("fake", models_dir=tmp_path / "m", lock_path=lock, download=_writer(b"hello", calls))
    assert json.loads(lock.read_text()) == {URL: hashlib.sha256(b"hello").hexdigest()}
    assert calls == [URL]


def test_checksum_mismatch_raises_and_deletes(tmp_path, monkeypatch):
    monkeypatch.setitem(MODELS, "fake", [ModelFile(URL, "a.bin")])
    lock = tmp_path / "lock.json"
    lock.write_text(json.dumps({URL: "0" * 64}))
    with pytest.raises(ChecksumError):
        ensure_model("fake", models_dir=tmp_path / "m", lock_path=lock, download=_writer(b"tampered", []))
    assert not (tmp_path / "m" / "a.bin").exists()


def test_archive_is_extracted(tmp_path, monkeypatch):
    buf = io.BytesIO()
    with tarfile.open(fileobj=buf, mode="w:bz2") as tar:
        info = tarfile.TarInfo("pkg/model.onnx")
        info.size = 3
        tar.addfile(info, io.BytesIO(b"abc"))
    monkeypatch.setitem(MODELS, "fake", [ModelFile(URL, "pkg.tar.bz2", extract_to="pkg")])
    ensure_model("fake", models_dir=tmp_path / "m", lock_path=tmp_path / "lock.json",
                 download=_writer(buf.getvalue(), []))
    assert (tmp_path / "m" / "pkg" / "model.onnx").read_bytes() == b"abc"
    assert model_root("fake", tmp_path / "m") == tmp_path / "m" / "pkg"


def test_model_root_for_single_and_multi_file(tmp_path):
    assert model_root("silero-vad", tmp_path) == tmp_path / "silero_vad.onnx"
    assert model_root("qwen3-asr-1.7b-int8", tmp_path) == tmp_path / "qwen3-asr-1.7b-int8"
