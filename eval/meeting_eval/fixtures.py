import json

import numpy as np

from meeting_eval.audio import SR, load_audio, write_wav16k
from meeting_eval.datasets import load_set
from meeting_eval.paths import DATA_DIR, EVAL_ROOT

OUT = EVAL_ROOT.parent / "core" / "annotator-core" / "tests" / "fixtures"

SPEAKER_A_ID = "1004371778779730270"
SPEAKER_B_ID = "11735476497440782047"


def main() -> None:
    recs = {r.id: r for r in load_set("fleurs-id", DATA_DIR).recordings}
    missing = [i for i in (SPEAKER_A_ID, SPEAKER_B_ID) if i not in recs]
    if missing:
        raise RuntimeError(f"fixtures: recording id(s) not found in fleurs-id subset: {missing}")
    a_rec, b_rec = recs[SPEAKER_A_ID], recs[SPEAKER_B_ID]
    a, b = load_audio(a_rec.audio), load_audio(b_rec.audio)
    gap = np.zeros(SR, dtype=np.float32)
    OUT.mkdir(parents=True, exist_ok=True)
    write_wav16k(OUT / "two_speakers.wav", np.concatenate([gap, a, gap, b, gap]))
    write_wav16k(OUT / "dual_mic.wav", np.concatenate([gap, a, gap, np.zeros_like(b), gap]))
    write_wav16k(OUT / "dual_system.wav", np.concatenate([gap, np.zeros_like(a), gap, b, gap]))
    meta = {
        "source": "FLEURS id_id test split (CC-BY-4.0)",
        "speaker_a": {"id": a_rec.id, "start": 1.0, "end": 1.0 + len(a) / SR, "text": a_rec.reference_text()},
        "speaker_b": {"id": b_rec.id, "start": 2.0 + len(a) / SR, "end": 2.0 + (len(a) + len(b)) / SR,
                      "text": b_rec.reference_text()},
    }
    (OUT / "fixtures.json").write_text(json.dumps(meta, ensure_ascii=False, indent=1), encoding="utf-8")
    print(OUT)


if __name__ == "__main__":
    main()
