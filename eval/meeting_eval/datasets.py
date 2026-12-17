import json
import random
import re
import tarfile
import xml.etree.ElementTree as ET
import zipfile
from dataclasses import dataclass
from pathlib import Path

from meeting_eval.audio import audio_duration, load_audio, mix_tracks, write_wav16k
from meeting_eval.models import download_file
from meeting_eval.paths import DATA_DIR
from meeting_eval.reference import Recording, Segment, load_recording, save_recording

FLEURS_REPO = "google/fleurs"
FLEURS_REVISION = "70bb2e84b976b7e960aa89f1c648e09c59f894dd"
FLEURS_LANGS = {"id": "id_id", "en": "en_us"}

AMI_MEETINGS = ("ES2004a", "IS1009a", "TS3003a", "EN2002a")
AMI_AUDIO_URL = "https://groups.inf.ed.ac.uk/ami/AMICorpusMirror/amicorpus/{m}/audio/{m}.Array1-01.wav"
AMI_ANNOTATIONS_URL = "https://groups.inf.ed.ac.uk/ami/AMICorpusAnnotations/ami_public_manual_1.6.2.zip"
AMI_RTTM_URL = ("https://raw.githubusercontent.com/pyannote/AMI-diarization-setup/"
                "67c2d539286e89f68952d5dcf83912bd9f01dfae/only_words/rttms/test/{m}.rttm")


@dataclass
class RecordingSet:
    name: str
    recordings: list[Recording]
    glossary: list[str]


def load_set(name: str, data_dir: Path = DATA_DIR) -> RecordingSet:
    set_dir = data_dir / name
    if not set_dir.exists():
        raise FileNotFoundError(f"{set_dir} is missing: run `prepare` (or create internal/ by hand)")
    recordings = []
    for d in sorted(p for p in set_dir.iterdir() if p.is_dir() and not p.name.startswith("_")):
        if not (d / "reference.json").exists():
            continue
        if not (d / "audio.wav").exists():
            if (d / "mic.wav").exists() and (d / "system.wav").exists():
                write_wav16k(d / "audio.wav", mix_tracks([d / "mic.wav", d / "system.wav"]))
            else:
                raise FileNotFoundError(f"{d}: needs audio.wav, or mic.wav + system.wav")
        recordings.append(load_recording(d))
    glossary_file = set_dir / "glossary.txt"
    glossary = []
    if glossary_file.exists():
        # sherpa-onnx hotwords are comma-separated, so commas inside a term are replaced
        glossary = [t.strip().replace(",", " ") for t in glossary_file.read_text(encoding="utf-8").splitlines()
                    if t.strip()]
    return RecordingSet(name, recordings, glossary)


def parse_fleurs_tsv(text: str) -> list[tuple[str, str]]:
    """FLEURS TSV columns: id, filename, raw transcription, normalized transcription, ..."""
    rows = []
    for line in text.splitlines():
        cols = line.split("\t")
        if len(cols) >= 3:
            rows.append((cols[1], cols[2]))
    return rows


def select_subset(rows: list[tuple[str, str]], n: int, seed: int) -> list[tuple[str, str]]:
    unique = sorted(dict(rows).items())
    return sorted(random.Random(seed).sample(unique, min(n, len(unique))))


def _hf_fleurs(filename: str) -> str:
    from huggingface_hub import hf_hub_download

    return hf_hub_download(FLEURS_REPO, filename, repo_type="dataset", revision=FLEURS_REVISION)


def prepare_fleurs(lang: str, data_dir: Path = DATA_DIR, n: int = 200, seed: int = 13,
                   fetch=_hf_fleurs) -> Path:
    set_dir = data_dir / f"fleurs-{lang}"
    if (set_dir / ".complete").exists():
        return set_dir
    code = FLEURS_LANGS[lang]
    rows = select_subset(parse_fleurs_tsv(Path(fetch(f"data/{code}/test.tsv")).read_text(encoding="utf-8")),
                         n, seed)
    wanted = dict(rows)
    with tarfile.open(fetch(f"data/{code}/audio/test.tar.gz")) as tar:
        for member in tar:
            name = Path(member.name).name
            if not (member.isfile() and name in wanted):
                continue
            rec_dir = set_dir / Path(name).stem
            rec_dir.mkdir(parents=True, exist_ok=True)
            source = rec_dir / "source.wav"
            source.write_bytes(tar.extractfile(member).read())
            write_wav16k(rec_dir / "audio.wav", load_audio(source))
            source.unlink()
            duration = round(audio_duration(rec_dir / "audio.wav"), 3)
            save_recording(Recording(Path(name).stem, rec_dir, lang,
                                     [Segment("S", 0.0, duration, wanted[name], lang)]))
    wanted_stems = {Path(name).stem for name in wanted}
    extracted = (
        {d.name for d in set_dir.iterdir()
         if d.is_dir() and d.name in wanted_stems and (d / "reference.json").exists()}
        if set_dir.exists() else set()
    )
    if len(extracted) != len(wanted_stems):
        raise RuntimeError(f"fleurs-{lang}: expected {len(wanted_stems)} files, extracted {len(extracted)}")
    (set_dir / "subset.json").write_text(json.dumps({"seed": seed, "n": n, "files": sorted(wanted)}, indent=1))
    (set_dir / ".complete").write_text("")
    return set_dir


def _ami_segment(words: list[tuple[float, float, str]], speaker: str) -> Segment:
    return Segment(speaker, words[0][0], words[-1][1], " ".join(w[2] for w in words), "en")


def parse_ami_words(xml_bytes: bytes, speaker: str, max_gap: float = 1.0) -> list[Segment]:
    words = []
    for w in ET.fromstring(xml_bytes).iter("w"):
        text = (w.text or "").strip()
        if w.get("punc") == "true" or not text or w.get("starttime") is None or w.get("endtime") is None:
            continue
        words.append((float(w.get("starttime")), float(w.get("endtime")), text))
    segments, current = [], []
    for word in words:
        if current and word[0] - current[-1][1] > max_gap:
            segments.append(_ami_segment(current, speaker))
            current = []
        current.append(word)
    if current:
        segments.append(_ami_segment(current, speaker))
    return segments


def prepare_ami(data_dir: Path = DATA_DIR, meetings: tuple[str, ...] = AMI_MEETINGS,
                fetch_url=download_file) -> Path:
    set_dir = data_dir / "ami"
    if (set_dir / ".complete").exists():
        return set_dir
    downloads = set_dir / "_downloads"
    zip_path = downloads / "ami_public_manual_1.6.2.zip"
    if not zip_path.exists():
        fetch_url(AMI_ANNOTATIONS_URL, zip_path)
    with zipfile.ZipFile(zip_path) as zf:
        names = zf.namelist()
        for m in meetings:
            rec_dir = set_dir / m
            raw = downloads / f"{m}.Array1-01.wav"
            if not raw.exists():
                fetch_url(AMI_AUDIO_URL.format(m=m), raw)
            write_wav16k(rec_dir / "audio.wav", load_audio(raw))
            fetch_url(AMI_RTTM_URL.format(m=m), rec_dir / "reference.rttm")
            segments = []
            for name in sorted(n for n in names if re.fullmatch(rf"words/{m}\.[A-Z]\.words\.xml", n)):
                segments += parse_ami_words(zf.read(name), name.split(".")[1])
            segments.sort(key=lambda s: s.start)
            save_recording(Recording(m, rec_dir, "en", segments))
    (set_dir / ".complete").write_text("")
    return set_dir


PREPARERS = {
    "fleurs-id": lambda data_dir: prepare_fleurs("id", data_dir),
    "fleurs-en": lambda data_dir: prepare_fleurs("en", data_dir),
    "ami": prepare_ami,
}
