"""Scores the owner's ("Saya") words of a scripted dual-track recording (see docs/adr/0006)."""
import argparse
import json
import subprocess
import tempfile
from pathlib import Path

from meeting_eval.metrics import normalize_text

OWNER = "Saya"
ECHO_MODES = ("off", "aec", "full")
LANGS = ("id", "auto")
SCRIPT = Path(__file__).resolve().parent.parent / "echo" / "script.txt"


def load_script(path: Path) -> list[tuple[str, str]]:
    sentences = []
    for line in path.read_text(encoding="utf-8").splitlines():
        if line.strip():
            cls, text = line.split(":", 1)
            sentences.append((cls.strip(), text.strip()))
    return sentences


def owner_text(transcript: dict) -> str:
    segments = sorted((s for s in transcript["segments"] if s["speaker"] == OWNER), key=lambda s: s["start"])
    return " ".join(s["text"] for s in segments)


def align(ref: list[str], hyp: list[str]) -> list[tuple[int | None, int | None]]:
    d = [[i + j if i == 0 or j == 0 else 0 for j in range(len(hyp) + 1)] for i in range(len(ref) + 1)]
    for i in range(1, len(ref) + 1):
        for j in range(1, len(hyp) + 1):
            d[i][j] = min(d[i - 1][j] + 1, d[i][j - 1] + 1, d[i - 1][j - 1] + (ref[i - 1] != hyp[j - 1]))
    pairs = []
    i, j = len(ref), len(hyp)
    while i or j:
        if i and j and d[i][j] == d[i - 1][j - 1] + (ref[i - 1] != hyp[j - 1]):
            pairs.append((i - 1, j - 1))
            i, j = i - 1, j - 1
        elif i and d[i][j] == d[i - 1][j] + 1:
            pairs.append((i - 1, None))
            i -= 1
        else:
            pairs.append((None, j - 1))
            j -= 1
    return pairs[::-1]


def score(script: list[tuple[str, str]], hyp: str) -> dict:
    ref, classes = [], []
    for cls, text in script:
        words = normalize_text(text).split()
        ref += words
        classes += [cls] * len(words)
    if not classes:
        raise ValueError("script contains no reference words")
    words = normalize_text(hyp).split()
    errors = dict.fromkeys(classes, 0)
    insertions = 0
    current = classes[0]
    for r, h in align(ref, words):
        if r is None:
            insertions += 1
            errors[current] += 1
            continue
        current = classes[r]
        if h is None or ref[r] != words[h]:
            errors[current] += 1
    result = {"wer": sum(errors.values()) / len(ref)}
    result.update({f"wer_{c}": errors[c] / classes.count(c) for c in errors})
    result["insertions"] = insertions
    return result


def transcribe(cli: Path, meeting: Path, echo: str, lang: str, out: Path, engine: str = "openrouter") -> dict:
    subprocess.run(
        [str(cli), "transcribe", str(meeting / "audio.wav"), "--system", str(meeting / "system.wav"),
         "--engine", engine, "--echo-cancel", echo, "--lang", lang, "--out", str(out)],
        check=True, capture_output=True, text=True,
    )
    return json.loads((out / "audio.json").read_text(encoding="utf-8"))


def main() -> None:
    p = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    p.add_argument("--cli", type=Path, required=True)
    p.add_argument("--meeting", type=Path, required=True)
    p.add_argument("--script", type=Path, default=SCRIPT)
    p.add_argument("--engine", default="openrouter", choices=("local", "openai", "openrouter"))
    args = p.parse_args()
    script = load_script(args.script)
    print(f"{'echo':<5} {'lang':<5} {'WER':>6} {'id':>6} {'mix':>6} {'ins':>4}")
    for echo in ECHO_MODES:
        for lang in LANGS:
            with tempfile.TemporaryDirectory() as tmp:
                s = score(script, owner_text(transcribe(args.cli, args.meeting, echo, lang, Path(tmp), args.engine)))
            print(f"{echo:<5} {lang:<5} {s['wer']:6.1%} {s['wer_id']:6.1%} {s['wer_mix']:6.1%} {s['insertions']:4d}")


if __name__ == "__main__":
    main()
