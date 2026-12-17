import argparse
import json
import subprocess
import sys
import tempfile
from pathlib import Path

from meeting_eval.datasets import load_set
from meeting_eval.der import DerResult, diarization_error
from meeting_eval.metrics import ErrorCount, char_errors, word_errors
from meeting_eval.paths import DATA_DIR, RESULTS_DIR
from meeting_eval.reference import Turn
from meeting_eval.report import load_results, score_asr_record, score_diar_record

WER_TOLERANCE_POINTS = 1.0
DER_TOLERANCE_POINTS = 3.0


def within(a: float, b: float, points: float) -> bool:
    return abs(a - b) * 100 <= points


def run_cli(cli: Path, audio: Path, out: Path, *args: str) -> dict:
    try:
        subprocess.run(
            [str(cli), "transcribe", str(audio), "--out", str(out), *args],
            check=True,
            capture_output=True,
            text=True,
        )
    except subprocess.CalledProcessError as e:
        if e.stderr:
            print(e.stderr, file=sys.stderr, end="" if e.stderr.endswith("\n") else "\n")
        raise
    return json.loads((out / f"{audio.stem}.json").read_text(encoding="utf-8"))


def harness_record(kind: str, candidate: str, set_name: str) -> dict:
    _, records = load_results(RESULTS_DIR)
    for key in sorted(records):
        if key[1:] == (kind, candidate, set_name):
            return records[key]
    raise SystemExit(f"no harness result for {kind}/{candidate}/{set_name}; run the benchmark first")


def main() -> None:
    p = argparse.ArgumentParser()
    p.add_argument("--cli", type=Path, required=True)
    p.add_argument("--limit", type=int, default=200)
    args = p.parse_args()

    fleurs = load_set("fleurs-id", DATA_DIR)
    recs = fleurs.recordings[:args.limit]
    wer = cer = ErrorCount(0, 0)
    with tempfile.TemporaryDirectory() as tmp:
        for i, rec in enumerate(recs, 1):
            out = run_cli(args.cli, rec.audio, Path(tmp), "--engine", "local", "--lang", "id",
                          "--model", "whisper-large-v3-q5_0")
            hyp = " ".join(s["text"] for s in out["segments"])
            wer += word_errors(rec.reference_text(), hyp)
            cer += char_errors(rec.reference_text(), hyp)
            print(f"\rfleurs-id {i}/{len(recs)}", end="", flush=True)
        print()
        harness = harness_record("asr", "whisper-large-v3-q5", "fleurs-id")
        harness_subset = dict(harness, recordings=[r for r in harness["recordings"] if r["id"] in {x.id for x in recs}])
        h_wer, h_cer = score_asr_record(harness_subset, fleurs)

        ami = load_set("ami", DATA_DIR)
        meeting = next(r for r in ami.recordings if r.id == "ES2004a")
        out = run_cli(args.cli, meeting.audio, Path(tmp), "--engine", "local", "--lang", "en", "--speakers", "4",
                      "--model", "whisper-large-v3-q5_0")
        hyp_turns = [Turn(s["speaker"], s["start"], s["end"]) for s in out["segments"]]
        rust_der = diarization_error(meeting.reference_turns(), hyp_turns)
        h_diar = harness_record("diar", "seg30-campplus-zh-en-oracle", "ami")
        h_diar_one = dict(h_diar, recordings=[r for r in h_diar["recordings"] if r["id"] == "ES2004a"])
        h_der: DerResult = score_diar_record(h_diar_one, ami)

    rows = [
        ("fleurs-id WER", wer.rate, h_wer.rate, WER_TOLERANCE_POINTS),
        ("fleurs-id CER", cer.rate, h_cer.rate, WER_TOLERANCE_POINTS),
        ("ES2004a DER (4 speakers)", rust_der.der, h_der.der, DER_TOLERANCE_POINTS),
    ]
    print(f"{'metric':28} {'rust':>7} {'harness':>8}  result")
    failed = False
    for name, rust, harness_value, tol in rows:
        ok = within(rust, harness_value, tol)
        if not ok:
            failed = True
        verdict = "PASS" if ok else f"FAIL (>{tol:g} points)"
        print(f"{name:28} {rust * 100:6.1f}% {harness_value * 100:7.1f}%  {verdict}")
    if failed:
        sys.exit(1)


if __name__ == "__main__":
    main()
