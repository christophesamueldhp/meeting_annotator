import json
import sys
from dataclasses import dataclass
from pathlib import Path

from meeting_eval import candidates as C
from meeting_eval.align import AsrSegment, assign_speakers
from meeting_eval.datasets import RecordingSet, load_set
from meeting_eval.der import DerResult, diarization_error
from meeting_eval.metrics import ErrorCount, char_errors, cpwer, word_errors
from meeting_eval.paths import DATA_DIR, RESULTS_DIR
from meeting_eval.reference import Turn

FINAL_BUDGET = 0.5
LIVE_BUDGET = 0.3
SHORT_SETS = ("fleurs-id", "fleurs-en")
LONG_SETS = ("internal", "ami")


@dataclass(frozen=True)
class Option:
    candidate: str
    error: float
    tiebreak: float
    rtf: float


def choose(options: list[Option], max_rtf: float) -> Option | None:
    within = [o for o in options if o.rtf <= max_rtf]
    return min(within, key=lambda o: (o.error, o.tiebreak), default=None)


def choose_diarization(options: list[Option], asr_rtf: float, budget: float = FINAL_BUDGET) -> tuple[Option, bool]:
    within = [o for o in options if o.rtf + asr_rtf <= budget]
    if within:
        return min(within, key=lambda o: (o.error, o.rtf)), True
    return min(options, key=lambda o: o.rtf), False


def load_results(results_dir: Path):
    """Latest profile per machine and latest successful record per (machine, kind, candidate, set)."""
    profiles, records = {}, {}
    for path in sorted(results_dir.glob("*.jsonl")):
        for line in path.read_text(encoding="utf-8").splitlines():
            try:
                r = json.loads(line)
            except json.JSONDecodeError:
                print(f"warning: skipping malformed line in {path.name}", file=sys.stderr)
                continue
            if r["kind"] == "profile":
                profiles[r["machine_id"]] = r
            elif r.get("status") == "ok":
                records[(r["machine"], r["kind"], r["candidate"], r["set"])] = r
    return profiles, records


def score_asr_record(record: dict, rset: RecordingSet) -> tuple[ErrorCount, ErrorCount]:
    recs = {r.id: r for r in rset.recordings}
    wer = cer = ErrorCount(0, 0)
    for item in record["recordings"]:
        if item["id"] not in recs:
            continue
        ref = recs[item["id"]].reference_text()
        hyp = " ".join(s["text"] for s in sorted(item["segments"], key=lambda s: s["start"]))
        wer += word_errors(ref, hyp)
        cer += char_errors(ref, hyp)
    return wer, cer


def score_diar_record(record: dict, rset: RecordingSet) -> DerResult:
    recs = {r.id: r for r in rset.recordings}
    total = DerResult(0, 0, 0, 0)
    for item in record["recordings"]:
        if item["id"] not in recs:
            continue
        total += diarization_error(recs[item["id"]].reference_turns(), [Turn(**t) for t in item["turns"]])
    return total


def score_cpwer(asr_record: dict, diar_record: dict, rset: RecordingSet) -> ErrorCount:
    recs = {r.id: r for r in rset.recordings}
    turns = {i["id"]: [Turn(**t) for t in i["turns"]] for i in diar_record["recordings"]}
    total = ErrorCount(0, 0)
    for item in asr_record["recordings"]:
        if item["id"] not in recs:
            continue
        asr = [AsrSegment(**s) for s in item["segments"]]
        total += cpwer(recs[item["id"]].segments, assign_speakers(asr, turns.get(item["id"], [])))
    return total


def _machine_rtf(records, kind, cand, sets, machine) -> float | None:
    recs = [records[(machine, kind, cand, s)] for s in sets if (machine, kind, cand, s) in records]
    audio = sum(r["audio_sec"] for r in recs)
    return sum(r["process_sec"] for r in recs) / audio if audio else None


def _tier_rtf(records, kind, cand, sets, machines) -> float | None:
    values = [v for m in machines if (v := _machine_rtf(records, kind, cand, sets, m)) is not None]
    return max(values) if values else None


def _first(records, kind, cand, set_name) -> dict | None:
    for key in sorted(records):
        if key[1:] == (kind, cand, set_name):
            return records[key]
    return None


def _pct(x: float | None) -> str:
    return "–" if x is None else f"{100 * x:.1f}"


def _num(x: float | None) -> str:
    return "–" if x is None else f"{x:.2f}"


def _table(header: list[str], rows: list[list[str]]) -> list[str]:
    return ["| " + " | ".join(header) + " |", "|" + "---|" * len(header)] + ["| " + " | ".join(r) + " |" for r in rows]


def build_report(results_dir: Path = RESULTS_DIR, data_dir: Path = DATA_DIR) -> str:
    profiles, records = load_results(results_dir)
    machines = sorted(profiles)
    sets_seen = sorted({k[3] for k in records})
    sets = [s for s in sets_seen if (data_dir / s).exists()]
    skipped_sets = [s for s in sets_seen if s not in sets]
    records = {k: r for k, r in records.items() if k[3] in sets}
    rsets = {s: load_set(s, data_dir) for s in sets}
    stale_subset = sorted(
        f"{cand}/{set_name}@{machine}"
        for (machine, kind, cand, set_name), r in records.items()
        if (ids := r.get("recording_ids")) is not None
        and ids != sorted(rec.id for rec in rsets[set_name].recordings))
    asr_ids = [c.id for c in C.ASR_CANDIDATES]
    diar_ids = [c.id for c in C.DIAR_CANDIDATES]

    acc = {}
    for cid in asr_ids:
        for s in sets:
            if r := _first(records, "asr", cid, s):
                acc[(cid, s)] = score_asr_record(r, rsets[s])
    der = {}
    for cid in diar_ids:
        for s in sets:
            if r := _first(records, "diar", cid, s):
                der[(cid, s)] = score_diar_record(r, rsets[s])
    diar_sets = [s for s in LONG_SETS if any((c, s) in der for c in diar_ids)]
    cp = {}
    for s in diar_sets:
        best = min((c for c in diar_ids if (c, s) in der), key=lambda c: der[(c, s)].der)
        for cid in asr_ids:
            a, d = _first(records, "asr", cid, s), _first(records, "diar", best, s)
            if a and d:
                cp[(cid, s)] = (score_cpwer(a, d, rsets[s]), best)

    out = ["# Model selection report", "",
           "Generated by `python -m meeting_eval.report`. Accuracy is scored from the first machine that ran a "
           "candidate; speed is reported per machine (RTF = processing time / audio duration, model load excluded).",
           "", "## Machines", ""]
    out += _table(["machine", "tier", "cpu", "cores", "RAM GB", "os", "accelerator"],
                  [[m, p["tier"], p["cpu"], str(p["physical_cores"]), str(p["ram_gb"]), p["os"],
                    p.get("accelerator", "–")]
                   for m, p in sorted(profiles.items())])

    out += ["", "## ASR accuracy (WER % / CER %)", ""]
    rows = []
    for cid in asr_ids:
        cells = [f"{_pct(acc[(cid, s)][0].rate)} / {_pct(acc[(cid, s)][1].rate)}" if (cid, s) in acc else "–"
                 for s in sets]
        if any(c != "–" for c in cells):
            rows.append([cid] + cells)
    out += _table(["candidate"] + sets, rows)

    out += ["", "## ASR speed (RTF short sets / RTF long sets; max load s; max peak MB)", ""]
    rows = []
    for cid in asr_ids:
        cells = []
        for m in machines:
            recs = [r for k, r in records.items() if k[0] == m and k[1] == "asr" and k[2] == cid]
            if not recs:
                cells.append("–")
                continue
            cells.append(f"{_num(_machine_rtf(records, 'asr', cid, SHORT_SETS, m))} / "
                         f"{_num(_machine_rtf(records, 'asr', cid, LONG_SETS, m))}; "
                         f"{max(r['load_sec'] for r in recs):.1f}; {max(r['peak_rss_mb'] for r in recs):.0f}")
        if any(c != "–" for c in cells):
            rows.append([cid] + cells)
    out += _table(["candidate"] + machines, rows)

    if diar_sets:
        out += ["", "## Diarization (DER % with 0.25 s collar; RTF per machine)", ""]
        rows = []
        for cid in diar_ids:
            if not any((cid, s) in der for s in diar_sets):
                continue
            rows.append([cid] + [_pct(der[(cid, s)].der) if (cid, s) in der else "–" for s in diar_sets]
                        + [_num(_machine_rtf(records, "diar", cid, diar_sets, m)) for m in machines])
        out += _table(["candidate"] + [f"DER {s}" for s in diar_sets] + [f"RTF {m}" for m in machines], rows)

        out += ["", "## Speaker-attributed accuracy (cpWER %, with the lowest-DER diarization per set)", ""]
        rows = [[cid] + [f"{_pct(cp[(cid, s)][0].rate)} ({cp[(cid, s)][1]})" if (cid, s) in cp else "–"
                         for s in diar_sets]
                for cid in asr_ids if any((cid, s) in cp for s in diar_sets)]
        out += _table(["candidate"] + diar_sets, rows)

    long_sets = [s for s in LONG_SETS if s in sets] or list(SHORT_SETS)
    base = [c for c in C.ASR_CANDIDATES if not c.internal_only and not c.cloud]
    has_fleurs = {c.id for c in base if (c.id, "fleurs-id") in acc}
    has_internal = {c.id for c in base if (c.id, "internal") in acc}
    missing_internal = sorted(has_fleurs - has_internal)
    accuracy_set = "internal" if has_internal and not missing_internal else "fleurs-id"
    out += ["", "## Decisions", ""]
    if has_internal and missing_internal:
        out.append(f"- ranking stays on `{accuracy_set}` because internal results are still missing for: "
                   f"{', '.join(missing_internal)}")
        out.append("")
    for tier in sorted({p["tier"] for p in profiles.values()}):
        ms = [m for m, p in profiles.items() if p["tier"] == tier]

        def options(rtf_sets):
            opts = []
            for c in base:
                rtf = _tier_rtf(records, "asr", c.id, rtf_sets, ms)
                if (c.id, accuracy_set) in acc and rtf is not None:
                    wer, cer = acc[(c.id, accuracy_set)]
                    opts.append(Option(c.id, wer.rate, cer.rate, rtf))
            return opts

        final_options = options(long_sets)
        final = choose(final_options, FINAL_BUDGET)
        live = choose(options(list(SHORT_SETS)), LIVE_BUDGET)
        out.append(f"### Tier `{tier}` (machines: {', '.join(ms)})")
        out.append(f"- Final-pass ASR (RTF ≤ {FINAL_BUDGET} on {', '.join(long_sets)}; ranked by {accuracy_set} WER): "
                   + (f"**{final.candidate}** (WER {_pct(final.error)} %, RTF {final.rtf:.2f})" if final
                      else "**none qualifies**"))
        out.append(f"- Live ASR (RTF ≤ {LIVE_BUDGET} on short utterances): "
                   + (f"**{live.candidate}** (WER {_pct(live.error)} %, RTF {live.rtf:.2f})" if live
                      else "**none qualifies → live draft disabled for this tier**"))
        diar_opts = []
        for c in C.DIAR_CANDIDATES:
            scored = [der[(c.id, s)] for s in diar_sets if (c.id, s) in der]
            rtf = _tier_rtf(records, "diar", c.id, diar_sets, ms)
            if scored and rtf is not None:
                diar_opts.append(Option(c.id, sum(scored, DerResult(0, 0, 0, 0)).der, 0.0, rtf))
        if diar_opts:
            asr_rtf = final.rtf if final else min((o.rtf for o in final_options), default=0.0)
            d, within = choose_diarization(diar_opts, asr_rtf)
            note = "" if within else (f" — nothing fits the {FINAL_BUDGET} budget; fastest chosen, post-meeting "
                                      f"processing ≈ {(d.rtf + asr_rtf) * 60:.0f} min per hour of audio")
            out.append(f"- Diarization: **{d.candidate}** (DER {_pct(d.error)} %, RTF {d.rtf:.2f}){note}")
        out.append("")

    out += ["## Limitations", "",
            *([f"- results for sets not present in data/ were skipped: {', '.join(skipped_sets)}"]
              if skipped_sets else []),
            "- FLEURS is read speech; spontaneous meeting speech typically scores about 1.5× worse.",
            "- AMI is English only; no public Indonesian–English code-switching set exists."
            + ("" if "internal" in sets else " **No internal recordings were evaluated, so these decisions are "
                                             "provisional.**"),
            "- Auto speaker counting (threshold clustering) over-splits AMI into dozens of clusters; `-oracle` configs need the true speaker count as input. Oracle DER is roughly 2× published pyannote results on AMI.",
            "- AMI WER is speaker-agnostic (time-ordered concatenation); cpWER is the speaker-attributed metric.",
            "- Qwen3-ASR (sherpa-onnx) always auto-detects the language; Whisper candidates force the recording "
            "language (mix → id).",
            "- Live RTF is measured on FLEURS utterances (≈10–12 s average), not streaming chunks.",
            "- Qwen3-ASR segments are VAD chunks of up to 15 s, so each gets one speaker; this inflates Qwen "
            "cpWER relative to Whisper's shorter segments.",
            "- Whisper glossary variants carry a small rolling context (--carry-initial-prompt with a "
            "prompt-sized -mc).",
            *([f"- scored on a different recording subset than the current data: {', '.join(stale_subset)}"]
              if stale_subset else [])]
    for s in SHORT_SETS:
        subset = data_dir / s / "subset.json"
        if s in sets and subset.exists():
            meta = json.loads(subset.read_text())
            out.append(f"- `{s}`: {len(meta['files'])} utterances, seed {meta['seed']} (see `data/{s}/subset.json`).")
    return "\n".join(out) + "\n"


def main() -> None:
    report = build_report()
    path = RESULTS_DIR / "REPORT.md"
    path.write_text(report, encoding="utf-8")
    print(path)


if __name__ == "__main__":
    main()
