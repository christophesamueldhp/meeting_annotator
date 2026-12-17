"""Compares notes models on the synthetic transcripts in eval/notes."""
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
OPENROUTER_BASE_URL = "https://openrouter.ai/api/v1"
OPENAI_BASE_URL = "https://api.openai.com/v1"
OPENAI_MODELS = (
    "gpt-6-luna",
    "gpt-5.6-luna",
)
MODELS = (
    *OPENAI_MODELS,
    "deepseek/deepseek-v3.2",
    "google/gemma-4-31b-it",
)
USAGE = re.compile(r"(?:OpenRouter|API) usage: (\d+) prompt \+ (\d+) completion tokens .* in ([\d.]+) s")


def provider_base_url(model: str) -> str | None:
    if "/" in model:
        return OPENROUTER_BASE_URL
    if model in OPENAI_MODELS:
        return OPENAI_BASE_URL
    return None


def found(keywords: list[str], text: str) -> bool:
    norm = normalize_text(text)
    return all(normalize_text(k) in norm for k in keywords)


def action_text(item: dict) -> str:
    return " ".join(filter(None, [item["task"], item.get("assignee"), item.get("due")]))


def recall(notes: dict, expected: dict) -> dict:
    decisions = notes["decisions"]
    actions = [action_text(a) for a in notes["action_items"]]
    hit = lambda item, entries: any(found(item["keywords"], e) for e in entries)  # noqa: E731
    return {
        "decisions": (sum(hit(d, decisions) for d in expected["decisions"]), len(expected["decisions"])),
        "actions": (sum(hit(a, actions) for a in expected["action_items"]), len(expected["action_items"])),
    }


def invented_assignees(notes: dict, transcript: dict) -> list[str]:
    corpus = set(normalize_text(" ".join(f"{s['speaker']} {s['text']}" for s in transcript["segments"])).split())
    assignees = [a["assignee"] for a in notes["action_items"] if a.get("assignee")]
    return [o for o in assignees if not set(normalize_text(o).split()) <= corpus]


def parse_usage(stderr: str) -> tuple[int, int, float]:
    m = USAGE.search(stderr)
    if not m:
        raise ValueError(f"no usage line in CLI output: {stderr[-500:]}")
    return int(m.group(1)), int(m.group(2)), float(m.group(3))


def prices(models: tuple[str, ...]) -> dict[str, tuple[float, float]]:
    r = httpx.get("https://openrouter.ai/api/v1/models", timeout=30)
    r.raise_for_status()
    data = r.json()["data"]
    by_id = {m["id"]: m["pricing"] for m in data}
    return {m: (float(by_id[m]["prompt"]), float(by_id[m]["completion"])) for m in models if m in by_id}


def run(
    cli: Path,
    transcript: Path,
    model: str,
    lang: str,
    out: Path,
    reasoning: bool = True,
    base_url: str | None = None,
) -> tuple[dict, tuple[int, int, float]]:
    out.mkdir(parents=True, exist_ok=True)
    cmd = [
        str(cli), "notes", str(transcript), "--lang", lang, "--model", model, "--out", str(out),
        "--reasoning", "true" if reasoning else "false",
    ]
    resolved_base_url = base_url if base_url is not None else provider_base_url(model)
    if resolved_base_url:
        cmd += ["--base-url", resolved_base_url]
    p = subprocess.run(cmd, capture_output=True, text=True)
    if p.returncode != 0:
        raise RuntimeError(f"{model} on {transcript.name}: {p.stderr.strip()[-500:]}")
    notes = json.loads((out / f"{transcript.stem}.notes.json").read_text(encoding="utf-8"))
    return notes, parse_usage(p.stderr)


def to_markdown(notes: dict) -> str:
    lines = [notes["summary"], "", "**Decisions**"]
    lines += [f"- {d}" for d in notes["decisions"]]
    lines += ["", "**Action items**"]
    lines += [f"- {a['task']} — {a.get('assignee') or '?'}, {a.get('due') or '?'}" for a in notes["action_items"]]
    lines += ["", "**Topics**"]
    for t in notes["topics"]:
        lines.append(f"- {t['title']}: " + "; ".join(t["points"]))
    return "\n".join(lines)


def blind(results: dict, seed: int = 0) -> tuple[str, dict]:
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
                inv = len(invented_assignees(notes, transcript))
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
