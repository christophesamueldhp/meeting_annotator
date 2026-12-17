import argparse
import json
import os
import sys
import time
import traceback
from dataclasses import asdict
from pathlib import Path

from dotenv import load_dotenv

from meeting_eval import candidates as C
from meeting_eval.audio import audio_duration, load_audio
from meeting_eval.datasets import PREPARERS, RecordingSet, load_set
from meeting_eval.engines import OpenRouterEngine, QwenSherpaEngine, SherpaDiarizer, WhisperCliEngine, whisper_cli
from meeting_eval.models import ensure_model, model_root
from meeting_eval.paths import DATA_DIR, EVAL_ROOT, RESULTS_DIR
from meeting_eval.perf import PeakRss, default_threads, machine_profile
from meeting_eval.reference import Recording


def lang_for(cand: C.AsrCandidate, rec: Recording) -> str | None:
    if cand.lang_mode == "auto":
        return None
    return "id" if rec.lang == "mix" else rec.lang


def openrouter_api_key() -> str:
    return (os.environ.get("OPENROUTER_API_KEY") or "").strip()


def make_asr_engine(cand: C.AsrCandidate, threads: int):
    if cand.engine == "openrouter":
        ensure_model("silero-vad")
        return OpenRouterEngine(cand.model, model_root("silero-vad"), openrouter_api_key())
    ensure_model(cand.model)
    if cand.engine == "qwen":
        ensure_model("silero-vad")
        return QwenSherpaEngine(model_root(cand.model), model_root("silero-vad"), threads)
    ensure_model("whisper-silero-vad")
    return WhisperCliEngine(whisper_cli(), model_root(cand.model), model_root("whisper-silero-vad"), threads)


def make_diarizer(cand: C.DiarCandidate, threads: int) -> SherpaDiarizer:
    ensure_model(cand.segmentation)
    ensure_model(cand.embedding)
    return SherpaDiarizer(model_root(cand.segmentation) / "model.onnx", model_root(cand.embedding),
                          threads, cand.threshold)


def _timing(load: float, process: float, audio: float, peak_mb: float) -> dict:
    return {"load_sec": round(load, 3), "process_sec": round(process, 3), "audio_sec": round(audio, 3),
            "rtf": round(process / audio, 4) if audio else None, "peak_rss_mb": peak_mb}


def run_asr(cand: C.AsrCandidate, rset: RecordingSet, threads: int, engine_factory=make_asr_engine) -> dict:
    engine = engine_factory(cand, threads)
    by_lang: dict[str | None, list[Recording]] = {}
    for rec in rset.recordings:
        by_lang.setdefault(lang_for(cand, rec), []).append(rec)
    hyps, process = {}, 0.0
    try:
        with PeakRss() as mem:
            engine.load(rset.glossary if cand.use_glossary else [])
            for lang, recs in by_lang.items():
                segments, seconds = engine.transcribe_many([r.audio for r in recs], lang)
                process += seconds
                hyps.update({r.id: s for r, s in zip(recs, segments)})
    finally:
        if hasattr(engine, "close"):
            engine.close()
    audio = sum(audio_duration(r.audio) for r in rset.recordings)
    return {"kind": "asr", "candidate": cand.id, "set": rset.name, "status": "ok",
            **_timing(engine.load_seconds, process, audio, mem.peak_mb),
            "recordings": [{"id": r.id, "segments": [asdict(s) for s in hyps[r.id]]} for r in rset.recordings],
            "recording_ids": sorted(r.id for r in rset.recordings)}


def run_diar(cand: C.DiarCandidate, rset: RecordingSet, threads: int, factory=make_diarizer) -> dict:
    diarizer = factory(cand, threads)
    out, process = [], 0.0
    with PeakRss() as mem:
        diarizer.load()
        for rec in rset.recordings:
            samples = load_audio(rec.audio)
            n = rec.num_speakers if cand.speaker_count == "oracle" else -1
            diarizer.instance(n)
            t = time.perf_counter()
            turns = diarizer.diarize(samples, n)
            process += time.perf_counter() - t
            out.append({"id": rec.id, "turns": [asdict(x) for x in turns]})
    audio = sum(audio_duration(r.audio) for r in rset.recordings)
    return {"kind": "diar", "candidate": cand.id, "set": rset.name, "status": "ok",
            **_timing(diarizer.load_seconds, process, audio, mem.peak_mb), "recordings": out,
            "recording_ids": sorted(r.id for r in rset.recordings)}


def results_file(machine: str, results_dir: Path = RESULTS_DIR) -> Path:
    return results_dir / f"{machine}.jsonl"


def completed(path: Path) -> dict[tuple[str, str, str], list[str] | None]:
    if not path.exists():
        return {}
    done: dict[tuple[str, str, str], list[str] | None] = {}
    for line in path.read_text(encoding="utf-8").splitlines():
        try:
            r = json.loads(line)
        except json.JSONDecodeError:
            print(f"warning: skipping malformed line in {path.name}", file=sys.stderr)
            continue
        if r.get("status") == "ok":
            done[(r["kind"], r["candidate"], r["set"])] = r.get("recording_ids")
    return done


def append_record(path: Path, record: dict) -> None:
    path.parent.mkdir(parents=True, exist_ok=True)
    with open(path, "a", encoding="utf-8") as f:
        f.write(json.dumps(record, ensure_ascii=False) + "\n")


def run_all(set_names, kinds, only_ids, threads, profile, results_dir: Path = RESULTS_DIR,
            asr_runner=run_asr, diar_runner=run_diar, loader=load_set) -> None:
    path = results_file(profile["machine_id"], results_dir)
    append_record(path, {"kind": "profile", **profile, "time": time.strftime("%Y-%m-%dT%H:%M:%S")})
    done = completed(path)
    api_key = openrouter_api_key()
    for set_name in set_names:
        rset = loader(set_name)
        jobs = []
        if "asr" in kinds:
            for c in C.ASR_CANDIDATES:
                if not (C.applies(c, set_name) and (not c.use_glossary or rset.glossary)):
                    continue
                if c.cloud and c.id not in only_ids:
                    print(f"skip [asr] {c.id} on {set_name} (cloud candidate: must be named with --only)",
                          file=sys.stderr)
                    continue
                if c.cloud and not api_key:
                    print(f"skip [asr] {c.id} on {set_name} (OPENROUTER_API_KEY missing or blank)",
                          file=sys.stderr)
                    continue
                jobs.append(("asr", c))
        if "diar" in kinds and set_name in C.DIAR_SETS:
            jobs += [("diar", c) for c in C.DIAR_CANDIDATES]
        current_ids = sorted(r.id for r in rset.recordings)
        for kind, cand in jobs:
            if only_ids and cand.id not in only_ids:
                continue
            key = (kind, cand.id, set_name)
            if key in done and (done[key] is None or done[key] == current_ids):
                print(f"skip [{kind}] {cand.id} on {set_name} (done)", flush=True)
                continue
            print(f"[{kind}] {cand.id} on {set_name}", flush=True)
            try:
                record = (asr_runner if kind == "asr" else diar_runner)(cand, rset, threads)
            except Exception as e:
                traceback.print_exc()
                record = {"kind": kind, "candidate": cand.id, "set": set_name, "status": "failed",
                          "error": f"{type(e).__name__}: {e}"}
            record["machine"] = profile["machine_id"]
            append_record(path, record)


def main(argv=None) -> None:
    load_dotenv(EVAL_ROOT.parent / ".env")
    parser = argparse.ArgumentParser(prog="python -m meeting_eval.run")
    sub = parser.add_subparsers(dest="cmd", required=True)
    prep = sub.add_parser("prepare", help="download and normalize public datasets")
    prep.add_argument("sets", nargs="+", choices=sorted(PREPARERS))
    run = sub.add_parser("run", help="benchmark candidates on prepared sets")
    run.add_argument("sets", nargs="+")
    run.add_argument("--kind", choices=["asr", "diar", "all"], default="all")
    run.add_argument("--only", nargs="*", default=[], help="candidate ids to run (default: all)")
    run.add_argument("--threads", type=int, default=default_threads())
    args = parser.parse_args(argv)
    if args.cmd == "prepare":
        for name in args.sets:
            print(PREPARERS[name](DATA_DIR), flush=True)
    else:
        kinds = {"asr", "diar"} if args.kind == "all" else {args.kind}
        run_all(args.sets, kinds, set(args.only), args.threads, machine_profile())


if __name__ == "__main__":
    main()
