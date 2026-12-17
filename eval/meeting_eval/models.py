import hashlib
import json
import shutil
import subprocess
import tarfile
import tempfile
from dataclasses import dataclass
from pathlib import Path

from meeting_eval.paths import MODELS_DIR, MODELS_LOCK


class ChecksumError(RuntimeError):
    pass


@dataclass(frozen=True)
class ModelFile:
    url: str
    dest: str
    extract_to: str | None = None


GH = "https://github.com/k2-fsa/sherpa-onnx/releases/download"
HF_WHISPER = "https://huggingface.co/ggerganov/whisper.cpp/resolve/5359861c739e955e79d9a303bcbc70fb988958b1"
HF_WHISPER_VAD = "https://huggingface.co/ggml-org/whisper-vad/resolve/9ffd54a1e1ee413ddf265af9913beaf518d1639b"
HF_QWEN_17 = "https://huggingface.co/solavr/sherpa-onnx-qwen3-asr-1.7B-int8/resolve/455608654fe097e55cc9ecac65fd83e53d2347c1"
QWEN_17_FILES = (
    "conv_frontend.onnx", "encoder.int8.onnx", "decoder.int8.onnx", "decoder.int8.onnx.data",
    "tokenizer/merges.txt", "tokenizer/tokenizer_config.json", "tokenizer/vocab.json",
)


def _single(url: str) -> list[ModelFile]:
    return [ModelFile(url, url.rsplit("/", 1)[1])]


def _archive(url: str) -> list[ModelFile]:
    name = url.rsplit("/", 1)[1]
    return [ModelFile(url, name, extract_to=name.removesuffix(".tar.bz2"))]


MODELS: dict[str, list[ModelFile]] = {
    "silero-vad": _single(f"{GH}/asr-models/silero_vad.onnx"),
    "qwen3-asr-0.6b-int8": _archive(f"{GH}/asr-models/sherpa-onnx-qwen3-asr-0.6B-int8-2026-03-25.tar.bz2"),
    "qwen3-asr-1.7b-int8": [ModelFile(f"{HF_QWEN_17}/{f}", f"qwen3-asr-1.7b-int8/{f}") for f in QWEN_17_FILES],
    "whisper-large-v3-turbo-q5_0": _single(f"{HF_WHISPER}/ggml-large-v3-turbo-q5_0.bin"),
    "whisper-large-v3-turbo-q8_0": _single(f"{HF_WHISPER}/ggml-large-v3-turbo-q8_0.bin"),
    "whisper-large-v3-q5_0": _single(f"{HF_WHISPER}/ggml-large-v3-q5_0.bin"),
    "whisper-silero-vad": _single(f"{HF_WHISPER_VAD}/ggml-silero-v5.1.2.bin"),
    "pyannote-seg-3.0": _archive(f"{GH}/speaker-segmentation-models/sherpa-onnx-pyannote-segmentation-3-0.tar.bz2"),
    "campplus-zh-en": _single(f"{GH}/speaker-recongition-models/3dspeaker_speech_campplus_sv_zh_en_16k-common_advanced.onnx"),
    "wespeaker-resnet34": _single(f"{GH}/speaker-recongition-models/wespeaker_en_voxceleb_resnet34.onnx"),
}


DOWNLOAD_ATTEMPTS = 5


def download_file(url: str, dest: Path) -> None:
    dest.parent.mkdir(parents=True, exist_ok=True)
    part = dest.with_name(dest.name + ".part")
    cmd = ["curl", "--location", "--fail", "--silent", "--show-error", "--http1.1",
           "--retry", "10", "--retry-delay", "5",
           "--speed-limit", "10240", "--speed-time", "60",
           "--continue-at", "-", "--output", str(part), "--", url]
    for attempt in range(DOWNLOAD_ATTEMPTS):
        prev_size = part.stat().st_size if part.exists() else -1
        if subprocess.run(cmd).returncode == 0:
            part.replace(dest)
            return
        cur_size = part.stat().st_size if part.exists() else -1
        if part.exists() and (attempt >= 1 or (prev_size >= 0 and cur_size <= prev_size)):
            part.unlink()
        print(f"download interrupted (attempt {attempt + 1}/{DOWNLOAD_ATTEMPTS}), resuming", flush=True)
    raise RuntimeError(f"download failed after {DOWNLOAD_ATTEMPTS} attempts: {url}")


def sha256_file(path: Path) -> str:
    h = hashlib.sha256()
    with open(path, "rb") as f:
        for chunk in iter(lambda: f.read(1 << 20), b""):
            h.update(chunk)
    return h.hexdigest()


def ensure_model(key: str, models_dir: Path = MODELS_DIR, lock_path: Path = MODELS_LOCK,
                 download=download_file) -> None:
    lock = json.loads(lock_path.read_text()) if lock_path.exists() else {}
    for f in MODELS[key]:
        dest = models_dir / f.dest
        if not dest.exists():
            print(f"downloading {f.url}", flush=True)
            download(f.url, dest)
        digest = sha256_file(dest)
        pinned = lock.get(f.url)
        if pinned is None:
            lock[f.url] = digest
            lock_path.write_text(json.dumps(lock, indent=1, sort_keys=True) + "\n")
        elif pinned != digest:
            dest.unlink()
            raise ChecksumError(f"{f.dest}: sha256 {digest} does not match pinned {pinned}")
        if f.extract_to and not (models_dir / f.extract_to).exists():
            target = models_dir / f.extract_to
            target.parent.mkdir(parents=True, exist_ok=True)
            stage = Path(tempfile.mkdtemp(dir=target.parent, prefix=f".{target.name}."))
            try:
                with tarfile.open(dest) as tar:
                    tar.extractall(stage, filter="data")
                extracted = stage / f.extract_to
                source = extracted if extracted.exists() else stage
                source.replace(target)
            finally:
                if stage.exists():
                    shutil.rmtree(stage)


def model_root(key: str, models_dir: Path = MODELS_DIR) -> Path:
    files = MODELS[key]
    if files[0].extract_to:
        return models_dir / files[0].extract_to
    if len(files) > 1:
        return models_dir / Path(files[0].dest).parts[0]
    return models_dir / files[0].dest
