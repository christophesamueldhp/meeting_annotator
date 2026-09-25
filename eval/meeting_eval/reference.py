import json
from dataclasses import asdict, dataclass, field
from pathlib import Path

LANGS = ("id", "en", "mix")


@dataclass(frozen=True)
class Segment:
    speaker: str
    start: float
    end: float
    text: str
    lang: str


@dataclass(frozen=True)
class Turn:
    speaker: str
    start: float
    end: float


@dataclass
class Recording:
    id: str
    dir: Path
    lang: str
    segments: list[Segment] = field(default_factory=list)

    @property
    def audio(self) -> Path:
        return self.dir / "audio.wav"

    @property
    def num_speakers(self) -> int:
        return len({t.speaker for t in self.reference_turns()})

    def reference_text(self) -> str:
        return " ".join(s.text for s in sorted(self.segments, key=lambda s: s.start))

    def reference_turns(self) -> list[Turn]:
        rttm = self.dir / "reference.rttm"
        if rttm.exists():
            return read_rttm(rttm)
        return sorted((Turn(s.speaker, s.start, s.end) for s in self.segments), key=lambda t: t.start)


def _check_lang(lang: str, where: object) -> None:
    if lang not in LANGS:
        raise ValueError(f"{where}: lang must be one of {LANGS}, got {lang!r}")


def save_recording(rec: Recording) -> None:
    _check_lang(rec.lang, rec.dir)
    rec.dir.mkdir(parents=True, exist_ok=True)
    data = {"id": rec.id, "lang": rec.lang, "segments": [asdict(s) for s in rec.segments]}
    (rec.dir / "reference.json").write_text(json.dumps(data, ensure_ascii=False, indent=1), encoding="utf-8")


def load_recording(directory: Path) -> Recording:
    data = json.loads((directory / "reference.json").read_text(encoding="utf-8"))
    _check_lang(data["lang"], directory)
    return Recording(data["id"], directory, data["lang"], [Segment(**s) for s in data["segments"]])


def write_rttm(path: Path, rec_id: str, turns: list[Turn]) -> None:
    lines = [
        f"SPEAKER {rec_id} 1 {t.start:.3f} {t.end - t.start:.3f} <NA> <NA> {t.speaker} <NA> <NA>"
        for t in turns
    ]
    path.write_text("\n".join(lines) + "\n", encoding="utf-8")


def read_rttm(path: Path) -> list[Turn]:
    turns = []
    for line in path.read_text(encoding="utf-8").splitlines():
        f = line.split()
        if len(f) >= 8 and f[0] == "SPEAKER":
            start, dur = float(f[3]), float(f[4])
            turns.append(Turn(f[7], start, round(start + dur, 3)))
    return sorted(turns, key=lambda t: t.start)
