"""Compares notes models on the synthetic transcripts in eval/notes (meeting-notes spec §6).

Usage (from eval/, with OPENROUTER_API_KEY in the environment):
    uv run python -m meeting_eval.notes --cli ../target/release/annotator --out <dir>

Prints recall, invented owners, latency and cost per run, and writes <dir>/blind.md (models as
A-D) and <dir>/mapping.json (which label is which model).
"""
import argparse
import json
import random
import re
import subprocess
import time
from pathlib import Path

import httpx

from meeting_eval.metrics import normalize_text

NOTES_DIR = Path(__file__).resolve().parent.parent / "notes"
TRANSCRIPTS = ("sales-weekly", "standup", "messy")
MODELS = (
    "qwen/qwen3-235b-a22b-2507",
    "deepseek/deepseek-v3.2",
    "google/gemma-4-31b-it",
    "openai/gpt-oss-120b",
)
USAGE = re.compile(r"OpenRouter usage: (\d+) prompt \+ (\d+) completion tokens .* in ([\d.]+) s")


def found(keywords: list[str], text: str) -> bool:
    norm = normalize_text(text)
    return all(normalize_text(k) in norm for k in keywords)


def action_text(item: dict) -> str:
    return " ".join(filter(None, [item["task"], item.get("owner"), item.get("due")]))


def recall(notes: dict, expected: dict) -> dict:
    """(found, total) per section; an item is found when one entry holds all its keywords."""
    decisions = notes["decisions"]
    actions = [action_text(a) for a in notes["action_items"]]
    hit = lambda item, entries: any(found(item["keywords"], e) for e in entries)  # noqa: E731
    return {
        "decisions": (sum(hit(d, decisions) for d in expected["decisions"]), len(expected["decisions"])),
        "actions": (sum(hit(a, actions) for a in expected["action_items"]), len(expected["action_items"])),
    }


def invented_owners(notes: dict, transcript: dict) -> list[str]:
    """Owners with a word that appears nowhere in the transcript (speaker names or text)."""
    corpus = set(normalize_text(" ".join(f"{s['speaker']} {s['text']}" for s in transcript["segments"])).split())
    owners = [a["owner"] for a in notes["action_items"] if a.get("owner")]
    return [o for o in owners if not set(normalize_text(o).split()) <= corpus]


def parse_usage(stderr: str) -> tuple[int, int, float]:
    m = USAGE.search(stderr)
    if not m:
        raise ValueError(f"no usage line in CLI output: {stderr[-500:]}")
    return int(m.group(1)), int(m.group(2)), float(m.group(3))


def prices(models: tuple[str, ...]) -> dict[str, tuple[float, float]]:
    """USD per prompt and per completion token, from OpenRouter's public model list."""
    data = httpx.get("https://openrouter.ai/api/v1/models", timeout=30).json()["data"]
    by_id = {m["id"]: m["pricing"] for m in data}
    return {m: (float(by_id[m]["prompt"]), float(by_id[m]["completion"])) for m in models if m in by_id}


def run(
    cli: Path, transcript: Path, model: str, lang: str, out: Path, reasoning: bool = True
) -> tuple[dict, tuple[int, int, float]]:
    out.mkdir(parents=True, exist_ok=True)
    p = subprocess.run(
        [str(cli), "notes", str(transcript), "--lang", lang, "--model", model, "--out", str(out)]
        + ["--reasoning", "true" if reasoning else "false"],
        capture_output=True, text=True,
    )
    if p.returncode != 0:
        raise RuntimeError(f"{model} on {transcript.name}: {p.stderr.strip()[-500:]}")
    notes = json.loads((out / f"{transcript.stem}.notes.json").read_text(encoding="utf-8"))
    return notes, parse_usage(p.stderr)


def to_markdown(notes: dict) -> str:
    lines = [notes["summary"], "", "**Decisions**"]
    lines += [f"- {d}" for d in notes["decisions"]]
    lines += ["", "**Action items**"]
    lines += [f"- {a['task']} — {a.get('owner') or '?'}, {a.get('due') or '?'}" for a in notes["action_items"]]
    lines += ["", "**Topics**"]
    for t in notes["topics"]:
        lines.append(f"- {t['title']}: " + "; ".join(t["points"]))
    return "\n".join(lines)


def blind(results: dict, seed: int = 0) -> tuple[str, dict]:
    """Markdown with each transcript's notes under shuffled labels A, B, ..., plus the mapping."""
    rng = random.Random(seed)
    parts, mapping = [], {}
    for (name, lang), by_model in results.items():
        models = sorted(by_model)
        rng.shuffle(models)
        labels = {chr(ord("A") + i): m for i, m in enumerate(models)}
        mapping[f"{name}/{lang}"] = labels
        parts.append(f"## {name} ({lang})\n")
        for label, model in labels.items():
            parts.append(f"### {label}\n\n{to_markdown(by_model[model])}\n")
    return "\n".join(parts), mapping


def main() -> None:
    p = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    p.add_argument("--cli", type=Path, required=True)
    p.add_argument("--out", type=Path, required=True)
    p.add_argument("--models", nargs="+", default=list(MODELS))
    args = p.parse_args()
    price = prices(tuple(args.models))
    results: dict = {}
    print(f"{'transcript':<13} {'lang':<4} {'model':<28} {'dec':>5} {'act':>5} {'inv':>3} {'sec':>6} {'cost $':>8}")
    for name in TRANSCRIPTS:
        transcript = json.loads((NOTES_DIR / f"{name}.json").read_text(encoding="utf-8"))
        expected = json.loads((NOTES_DIR / f"{name}.expected.json").read_text(encoding="utf-8"))
        for lang in expected["langs"]:
            for model in args.models:
                out = args.out / name / lang / model.replace("/", "_")
                started = time.monotonic()
                try:
                    notes, (pt, ct, _) = run(args.cli, NOTES_DIR / f"{name}.json", model, lang, out)
                except RuntimeError as e:
                    print(f"{name:<13} {lang:<4} {model:<28} FAILED: {e}")
                    continue
                seconds = time.monotonic() - started
                results.setdefault((name, lang), {})[model] = notes
                r = recall(notes, expected)
                inv = len(invented_owners(notes, transcript))
                pin, pout = price.get(model, (0.0, 0.0))
                print(
                    f"{name:<13} {lang:<4} {model:<28} {r['decisions'][0]}/{r['decisions'][1]:<3} "
                    f"{r['actions'][0]}/{r['actions'][1]:<3} {inv:>3} {seconds:6.1f} {pt * pin + ct * pout:8.4f}",
                    flush=True,
                )
    page, mapping = blind(results)
    (args.out / "blind.md").write_text(page, encoding="utf-8")
    (args.out / "mapping.json").write_text(json.dumps(mapping, indent=2), encoding="utf-8")
    print(f"wrote {args.out / 'blind.md'} and {args.out / 'mapping.json'}")


if __name__ == "__main__":
    main()
