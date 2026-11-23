# Evaluation harness & model selection implementation plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Build `eval/`, a self-contained Python harness that benchmarks candidate ASR models (Qwen3-ASR via sherpa-onnx, Whisper via whisper.cpp) and diarization configs (sherpa-onnx) on FLEURS, AMI and internal recordings, then writes a report that picks default models per hardware tier.

**Architecture:** `eval/` is its own `uv` project (no legacy torch deps) with a package `meeting_eval`. Datasets are normalized into one on-disk reference format. Engines are thin wrappers over the runtimes the app will ship. Each (candidate, dataset) run appends one JSON line with raw hypotheses and timings to `results/<machine>.jsonl`. `report.py` re-scores everything from those raw outputs and applies the decision rule from the spec.

**Tech Stack:** Python ≥ 3.12 via `uv`, sherpa-onnx 1.13.x, whisper.cpp `whisper-cli` 1.9.x, meeteval (optional `report` extra), numpy, scipy, soundfile, soxr, psutil, huggingface-hub, pytest.

**Spec:** `docs/superpowers/specs/2026-09-25-eval-harness-design.md`

**Conventions for every task:**
- All commands run from `eval/` unless stated otherwise.
- Every commit message ends with these two trailer lines (blank line before them):
  ```
  Co-Authored-By: Claude Opus 5.5 (1M context) <noreply@anthropic.com>
  Claude-Session: https://claude.ai/code/session_01N9GjmYHwrqGzBNhdUDYorY
  ```
- Verified facts this plan relies on (checked 2026-09-25):
  - `sherpa_onnx.OfflineRecognizer.from_qwen3_asr(conv_frontend, encoder, decoder, tokenizer, num_threads, max_new_tokens=..., hotwords=...)` has **no language parameter**. Inputs longer than ~30 s get truncated (`max_total_len` 512), and the default `max_new_tokens=128` truncates the output of a 20 s chunk (checked). So audio is VAD-split into chunks of at most 15 s and decoded with `max_new_tokens=256`.
  - `whisper-cli` accepts repeated `-f <wav> -of <prefix>` pairs and writes `<prefix>.json` (with `-oj`). Each item under `transcription` has `offsets.from`/`offsets.to` in ms plus `text`.
  - `meeteval.wer.cpwer(ref, hyp)` takes seglst dicts (`session_id`, `speaker`, `words`, `start_time`, `end_time`) and raises if the hypothesis is empty.
  - meeteval ships as an sdist only (it needs a C compiler), so it lives in the optional `report` extra. The Windows test laptop never installs it.

---

## File structure

```
eval/
  pyproject.toml              # uv project; deps; pytest config
  uv.lock                     # generated
  models.lock.json            # generated on first model download (sha256 per URL), committed
  meeting_eval/
    __init__.py
    paths.py                  # EVAL_ROOT, DATA_DIR, MODELS_DIR, RESULTS_DIR, MODELS_LOCK
    metrics.py                # normalize_text, edit_distance, ErrorCount, word_errors, char_errors, cpwer
    der.py                    # DerResult, diarization_error
    reference.py              # Segment, Turn, Recording, save/load_recording, write/read_rttm
    align.py                  # AsrSegment, assign_speakers
    audio.py                  # SR, load_audio, write_wav16k, audio_duration, mix_tracks
    models.py                 # model registry, download, sha256 lock, model_root
    perf.py                   # machine_profile, default_threads, PeakRss
    engines.py                # vad_segments, QwenSherpaEngine, WhisperCliEngine, SherpaDiarizer
    datasets.py               # RecordingSet, load_set, FLEURS + AMI preparation
    candidates.py             # candidate definitions + applicability
    run.py                    # CLI: prepare / run
    report.py                 # CLI: scoring + decision rule → results/REPORT.md
  tests/
    test_paths.py test_metrics.py test_reference.py test_der.py test_align.py
    test_audio.py test_models.py test_perf.py test_engines.py test_datasets.py
    test_candidates.py test_run.py test_report.py test_smoke.py
  results/                    # committed: <machine>.jsonl, REPORT.md
  data/, models/              # git-ignored (already in root .gitignore)
```

---

### Task 1: Project scaffold and dependencies

**Files:**
- Create: `eval/pyproject.toml`, `eval/meeting_eval/__init__.py`, `eval/meeting_eval/paths.py`, `eval/tests/test_paths.py`

- [ ] **Step 1: Create `eval/pyproject.toml`**

```toml
[project]
name = "meeting-eval"
version = "0.1.0"
description = "Evaluation harness for choosing on-device ASR and diarization models"
requires-python = ">=3.12"
dependencies = []

[tool.uv]
package = false

[tool.pytest.ini_options]
testpaths = ["tests"]
pythonpath = ["."]
```

- [ ] **Step 2: Add dependencies (approved by the user)**

Run:
```bash
cd eval
uv add sherpa-onnx huggingface-hub soundfile soxr numpy scipy psutil
uv add --optional report meeteval
uv add --dev pytest
```
Expected: `pyproject.toml` now lists the dependencies, `[project.optional-dependencies] report = ["meeteval>=..."]`, a `[dependency-groups] dev` entry, and `eval/uv.lock` exists.

- [ ] **Step 3: Create the package and paths module**

`eval/meeting_eval/__init__.py`: empty file.

`eval/meeting_eval/paths.py`:
```python
from pathlib import Path

EVAL_ROOT = Path(__file__).resolve().parent.parent
DATA_DIR = EVAL_ROOT / "data"
MODELS_DIR = EVAL_ROOT / "models"
RESULTS_DIR = EVAL_ROOT / "results"
MODELS_LOCK = EVAL_ROOT / "models.lock.json"
```

- [ ] **Step 4: Write the test**

`eval/tests/test_paths.py`:
```python
from meeting_eval.paths import DATA_DIR, EVAL_ROOT, MODELS_DIR


def test_paths_live_under_eval_root():
    assert EVAL_ROOT.name == "eval"
    assert DATA_DIR.parent == EVAL_ROOT
    assert MODELS_DIR.parent == EVAL_ROOT
```

- [ ] **Step 5: Run it**

Run: `uv run pytest -q`
Expected: `1 passed`

- [ ] **Step 6: Commit**

```bash
git add eval/pyproject.toml eval/uv.lock eval/meeting_eval eval/tests
git commit -m "feat(eval): scaffold evaluation harness project"
```

---

### Task 2: Text metrics (normalization, WER, CER)

**Files:**
- Create: `eval/meeting_eval/metrics.py`, `eval/tests/test_metrics.py`

- [ ] **Step 1: Write the failing tests**

`eval/tests/test_metrics.py`:
```python
import pytest

from meeting_eval.metrics import ErrorCount, char_errors, edit_distance, normalize_text, word_errors


def test_normalize_lowercases_and_strips_punctuation():
    assert normalize_text(" Halo, Selamat Pagi!  Ini   Tes 123. ") == "halo selamat pagi ini tes 123"


def test_normalize_keeps_word_internal_hyphen():
    assert normalize_text("Anak-anak bermain - lalu pulang.") == "anak-anak bermain lalu pulang"


def test_normalize_empty():
    assert normalize_text("") == ""
    assert normalize_text("...") == ""


def test_edit_distance():
    assert edit_distance(list("kitten"), list("sitting")) == 3
    assert edit_distance([], ["a"]) == 1
    assert edit_distance(["a"], []) == 1


def test_word_errors_substitution():
    e = word_errors("halo selamat pagi Budi", "halo selamat malam budi")
    assert (e.errors, e.length) == (1, 4)
    assert e.rate == 0.25


def test_char_errors_insertion():
    e = char_errors("halo", "hallo")
    assert (e.errors, e.length) == (1, 4)


def test_error_count_addition_and_empty_reference():
    assert (ErrorCount(1, 4) + ErrorCount(1, 6)).rate == pytest.approx(0.2)
    assert ErrorCount(0, 0).rate == 0.0
    assert ErrorCount(2, 0).rate == 1.0
```

- [ ] **Step 2: Run to verify failure**

Run: `uv run pytest tests/test_metrics.py -q`
Expected: FAIL with `ModuleNotFoundError: No module named 'meeting_eval.metrics'`

- [ ] **Step 3: Implement**

`eval/meeting_eval/metrics.py`:
```python
import re
import unicodedata
from dataclasses import dataclass

_PUNCT = re.compile(r"[^\w\s-]")
_LOOSE_DASH = re.compile(r"(?<!\w)-|-(?!\w)")
_SPACES = re.compile(r"\s+")


def normalize_text(text: str) -> str:
    """Lowercase and drop punctuation, keeping word-internal hyphens (Indonesian reduplication)."""
    if not text:
        return ""
    text = unicodedata.normalize("NFKC", text).lower()
    text = _PUNCT.sub(" ", text)
    text = _LOOSE_DASH.sub(" ", text)
    return _SPACES.sub(" ", text).strip()


def edit_distance(ref: list[str], hyp: list[str]) -> int:
    prev = list(range(len(hyp) + 1))
    for i, r in enumerate(ref, 1):
        cur = [i] + [0] * len(hyp)
        for j, h in enumerate(hyp, 1):
            cur[j] = min(prev[j] + 1, cur[j - 1] + 1, prev[j - 1] + (r != h))
        prev = cur
    return prev[-1]


@dataclass(frozen=True)
class ErrorCount:
    errors: int
    length: int

    @property
    def rate(self) -> float:
        if self.length == 0:
            return 0.0 if self.errors == 0 else 1.0
        return self.errors / self.length

    def __add__(self, other: "ErrorCount") -> "ErrorCount":
        return ErrorCount(self.errors + other.errors, self.length + other.length)


def word_errors(ref: str, hyp: str) -> ErrorCount:
    r, h = normalize_text(ref).split(), normalize_text(hyp).split()
    return ErrorCount(edit_distance(r, h), len(r))


def char_errors(ref: str, hyp: str) -> ErrorCount:
    r, h = list(normalize_text(ref)), list(normalize_text(hyp))
    return ErrorCount(edit_distance(r, h), len(r))
```

- [ ] **Step 4: Run to verify pass**

Run: `uv run pytest tests/test_metrics.py -q`
Expected: `7 passed`

- [ ] **Step 5: Commit**

```bash
git add eval/meeting_eval/metrics.py eval/tests/test_metrics.py
git commit -m "feat(eval): add text normalization, WER and CER"
```

---

### Task 3: Reference format

**Files:**
- Create: `eval/meeting_eval/reference.py`, `eval/tests/test_reference.py`

- [ ] **Step 1: Write the failing tests**

`eval/tests/test_reference.py`:
```python
import pytest

from meeting_eval.reference import (
    Recording, Segment, Turn, load_recording, read_rttm, save_recording, write_rttm,
)


def make_rec(tmp_path):
    return Recording(id="m1", dir=tmp_path / "m1", lang="mix", segments=[
        Segment("B", 2.0, 3.5, "oke deal", "id"),
        Segment("A", 0.0, 1.5, "halo semua", "id"),
    ])


def test_save_and_load_roundtrip(tmp_path):
    rec = make_rec(tmp_path)
    save_recording(rec)
    assert load_recording(tmp_path / "m1") == rec


def test_invalid_lang_rejected(tmp_path):
    rec = Recording(id="x", dir=tmp_path / "x", lang="fr", segments=[])
    with pytest.raises(ValueError):
        save_recording(rec)


def test_reference_text_is_time_ordered(tmp_path):
    assert make_rec(tmp_path).reference_text() == "halo semua oke deal"


def test_turns_from_segments_when_no_rttm(tmp_path):
    rec = make_rec(tmp_path)
    save_recording(rec)
    assert load_recording(rec.dir).reference_turns() == [Turn("A", 0.0, 1.5), Turn("B", 2.0, 3.5)]


def test_rttm_roundtrip_and_preferred_over_segments(tmp_path):
    rec = make_rec(tmp_path)
    save_recording(rec)
    write_rttm(rec.dir / "reference.rttm", "m1", [Turn("X", 0.0, 2.25)])
    assert read_rttm(rec.dir / "reference.rttm") == [Turn("X", 0.0, 2.25)]
    assert load_recording(rec.dir).reference_turns() == [Turn("X", 0.0, 2.25)]


def test_num_speakers(tmp_path):
    assert make_rec(tmp_path).num_speakers == 2
```

- [ ] **Step 2: Run to verify failure**

Run: `uv run pytest tests/test_reference.py -q`
Expected: FAIL with `ModuleNotFoundError`

- [ ] **Step 3: Implement**

`eval/meeting_eval/reference.py`:
```python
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
```

- [ ] **Step 4: Run to verify pass**

Run: `uv run pytest tests/test_reference.py -q`
Expected: `6 passed`

- [ ] **Step 5: Commit**

```bash
git add eval/meeting_eval/reference.py eval/tests/test_reference.py
git commit -m "feat(eval): add reference recording format with RTTM support"
```

---

### Task 4: Diarization error rate

**Files:**
- Create: `eval/meeting_eval/der.py`, `eval/tests/test_der.py`

- [ ] **Step 1: Write the failing tests**

`eval/tests/test_der.py`:
```python
import pytest

from meeting_eval.der import DerResult, diarization_error
from meeting_eval.reference import Turn


def test_perfect_with_different_labels():
    ref = [Turn("A", 0, 4), Turn("B", 4, 8)]
    hyp = [Turn("x", 0, 4), Turn("y", 4, 8)]
    assert diarization_error(ref, hyp, collar=0).der == 0.0


def test_missed_speech():
    r = diarization_error([Turn("A", 0, 10)], [Turn("x", 0, 5)], collar=0)
    assert r.missed == pytest.approx(5.0)
    assert r.der == pytest.approx(0.5)


def test_false_alarm():
    r = diarization_error([Turn("A", 0, 10)], [Turn("x", 0, 10), Turn("y", 10, 12)], collar=0)
    assert r.false_alarm == pytest.approx(2.0)
    assert r.der == pytest.approx(0.2)


def test_confusion():
    r = diarization_error([Turn("A", 0, 4), Turn("B", 4, 8)], [Turn("x", 0, 8)], collar=0)
    assert r.confusion == pytest.approx(4.0)
    assert r.der == pytest.approx(0.5)


def test_collar_forgives_boundary_error():
    ref, hyp = [Turn("A", 0, 10)], [Turn("x", 0.2, 10)]
    assert diarization_error(ref, hyp, collar=0).der == pytest.approx(0.02)
    assert diarization_error(ref, hyp, collar=0.25).der == 0.0


def test_overlap_is_scored():
    r = diarization_error([Turn("A", 0, 4), Turn("B", 2, 4)], [Turn("x", 0, 4)], collar=0)
    assert r.total == pytest.approx(6.0)
    assert r.missed == pytest.approx(2.0)


def test_results_add():
    assert (DerResult(1, 0, 0, 10) + DerResult(0, 1, 1, 10)).der == pytest.approx(0.15)


def test_empty_reference_and_hypothesis():
    assert diarization_error([], []).der == 0.0
```

- [ ] **Step 2: Run to verify failure**

Run: `uv run pytest tests/test_der.py -q`
Expected: FAIL with `ModuleNotFoundError`

- [ ] **Step 3: Implement**

`eval/meeting_eval/der.py`:
```python
from dataclasses import dataclass

import numpy as np
from scipy.optimize import linear_sum_assignment

from meeting_eval.reference import Turn

FRAME = 0.01  # seconds


@dataclass(frozen=True)
class DerResult:
    missed: float
    false_alarm: float
    confusion: float
    total: float

    @property
    def der(self) -> float:
        if self.total == 0:
            return 0.0
        return (self.missed + self.false_alarm + self.confusion) / self.total

    def __add__(self, other: "DerResult") -> "DerResult":
        return DerResult(
            self.missed + other.missed,
            self.false_alarm + other.false_alarm,
            self.confusion + other.confusion,
            self.total + other.total,
        )


def _activity(turns: list[Turn], speakers: list[str], n_frames: int) -> np.ndarray:
    act = np.zeros((len(speakers), n_frames), dtype=bool)
    index = {s: i for i, s in enumerate(speakers)}
    for t in turns:
        a, b = int(round(t.start / FRAME)), int(round(t.end / FRAME))
        act[index[t.speaker], a:min(b, n_frames)] = True
    return act


def diarization_error(ref: list[Turn], hyp: list[Turn], collar: float = 0.25) -> DerResult:
    """Frame-based DER with overlap scored and an optimal one-to-one speaker mapping."""
    end = max((t.end for t in ref + hyp), default=0.0)
    n = int(round(end / FRAME)) + 1
    ref_spk = sorted({t.speaker for t in ref})
    hyp_spk = sorted({t.speaker for t in hyp})
    R, H = _activity(ref, ref_spk, n), _activity(hyp, hyp_spk, n)

    scored = np.ones(n, dtype=bool)
    c = int(round(collar / FRAME))
    if c:
        for t in ref:
            for edge in (t.start, t.end):
                e = int(round(edge / FRAME))
                scored[max(0, e - c):e + c] = False
    R, H = R[:, scored], H[:, scored]

    n_ref, n_hyp = R.sum(axis=0), H.sum(axis=0)
    correct = np.zeros(R.shape[1], dtype=np.int64)
    if ref_spk and hyp_spk:
        overlap = R.astype(np.int64) @ H.T.astype(np.int64)
        for a, b in zip(*linear_sum_assignment(-overlap)):
            correct += R[a] & H[b]

    missed = np.maximum(n_ref - n_hyp, 0).sum()
    false_alarm = np.maximum(n_hyp - n_ref, 0).sum()
    confusion = (np.minimum(n_ref, n_hyp) - correct).sum()
    return DerResult(missed * FRAME, false_alarm * FRAME, confusion * FRAME, n_ref.sum() * FRAME)
```

- [ ] **Step 4: Run to verify pass**

Run: `uv run pytest tests/test_der.py -q`
Expected: `8 passed`

- [ ] **Step 5: Commit**

```bash
git add eval/meeting_eval/der.py eval/tests/test_der.py
git commit -m "feat(eval): add frame-based DER with collar and overlap scoring"
```

---

### Task 5: Speaker assignment and cpWER

**Files:**
- Create: `eval/meeting_eval/align.py`, `eval/tests/test_align.py`
- Modify: `eval/meeting_eval/metrics.py` (append `cpwer`), `eval/tests/test_metrics.py` (append tests)

- [ ] **Step 1: Write the failing tests**

`eval/tests/test_align.py`:
```python
from meeting_eval.align import AsrSegment, assign_speakers
from meeting_eval.reference import Segment, Turn


def test_largest_overlap_wins():
    out = assign_speakers([AsrSegment(1.0, 3.0, "halo")], [Turn("spk0", 0.0, 1.5), Turn("spk1", 1.5, 4.0)])
    assert out == [Segment("spk1", 1.0, 3.0, "halo", "")]


def test_no_overlap_uses_nearest_turn():
    out = assign_speakers([AsrSegment(10.0, 11.0, "oke")], [Turn("spk0", 0.0, 2.0), Turn("spk1", 12.0, 13.0)])
    assert out[0].speaker == "spk1"


def test_no_turns_gives_default_speaker():
    assert assign_speakers([AsrSegment(0.0, 1.0, "ya")], [])[0].speaker == "spk0"
```

Append to `eval/tests/test_metrics.py`:
```python
from meeting_eval.reference import Segment


def _segs(pairs):
    return [Segment(spk, float(i), float(i) + 1.0, text, "") for i, (spk, text) in enumerate(pairs)]


def test_cpwer_is_label_permutation_invariant():
    pytest.importorskip("meeteval")
    from meeting_eval.metrics import cpwer

    ref = _segs([("A", "halo apa kabar"), ("B", "baik terima kasih")])
    hyp = _segs([("y", "halo apa kabar"), ("x", "baik terima")])
    e = cpwer(ref, hyp)
    assert (e.errors, e.length) == (1, 6)


def test_cpwer_empty_hypothesis_counts_all_deletions():
    from meeting_eval.metrics import cpwer

    e = cpwer(_segs([("A", "halo apa kabar")]), [])
    assert (e.errors, e.length) == (3, 3)
```

- [ ] **Step 2: Run to verify failure**

Run: `uv run --extra report pytest tests/test_align.py tests/test_metrics.py -q`
Expected: FAIL (`ModuleNotFoundError: meeting_eval.align` and `ImportError: cannot import name 'cpwer'`)

- [ ] **Step 3: Implement `align.py`**

`eval/meeting_eval/align.py`:
```python
from dataclasses import dataclass

from meeting_eval.reference import Segment, Turn


@dataclass(frozen=True)
class AsrSegment:
    start: float
    end: float
    text: str


def _speaker_for(seg: AsrSegment, turns: list[Turn]) -> str:
    if not turns:
        return "spk0"

    def overlap(t: Turn) -> float:
        return max(0.0, min(seg.end, t.end) - max(seg.start, t.start))

    best = max(turns, key=overlap)
    if overlap(best) > 0:
        return best.speaker
    mid = (seg.start + seg.end) / 2
    return min(turns, key=lambda t: abs((t.start + t.end) / 2 - mid)).speaker


def assign_speakers(asr: list[AsrSegment], turns: list[Turn]) -> list[Segment]:
    """Give each ASR segment the diarization speaker with the largest temporal overlap."""
    return [Segment(_speaker_for(s, turns), s.start, s.end, s.text, "") for s in asr]
```

- [ ] **Step 4: Append `cpwer` to `metrics.py`**

Add at the end of `eval/meeting_eval/metrics.py`:
```python
def _seglst(segments) -> list[dict]:
    out = []
    for s in segments:
        words = normalize_text(s.text)
        if words:
            out.append({"session_id": "s", "speaker": s.speaker, "words": words,
                        "start_time": s.start, "end_time": s.end})
    return out


def cpwer(reference, hypothesis) -> ErrorCount:
    """Concatenated minimum-permutation WER. Inputs are sequences of objects with speaker/start/end/text."""
    ref, hyp = _seglst(reference), _seglst(hypothesis)
    ref_words = sum(len(s["words"].split()) for s in ref)
    if not hyp:
        return ErrorCount(ref_words, ref_words)
    if not ref:
        return ErrorCount(sum(len(s["words"].split()) for s in hyp), 0)
    import meeteval  # optional "report" extra; not installed on benchmark-only machines

    result = meeteval.wer.cpwer(ref, hyp)["s"]
    return ErrorCount(result.errors, result.length)
```

- [ ] **Step 5: Run to verify pass**

Run: `uv run --extra report pytest tests/test_align.py tests/test_metrics.py -q`
Expected: `12 passed`

- [ ] **Step 6: Commit**

```bash
git add eval/meeting_eval/align.py eval/meeting_eval/metrics.py eval/tests/test_align.py eval/tests/test_metrics.py
git commit -m "feat(eval): add overlap-based speaker assignment and cpWER"
```

---

### Task 6: Audio I/O

**Files:**
- Create: `eval/meeting_eval/audio.py`, `eval/tests/test_audio.py`

- [ ] **Step 1: Write the failing tests**

`eval/tests/test_audio.py`:
```python
import numpy as np
import soundfile as sf

from meeting_eval.audio import SR, audio_duration, load_audio, mix_tracks, write_wav16k


def test_write_and_load_16k(tmp_path):
    t = np.arange(SR) / SR
    write_wav16k(tmp_path / "a.wav", 0.5 * np.sin(2 * np.pi * 220 * t))
    samples = load_audio(tmp_path / "a.wav")
    assert samples.dtype == np.float32
    assert len(samples) == SR
    assert audio_duration(tmp_path / "a.wav") == 1.0


def test_load_resamples_stereo_to_mono_16k(tmp_path):
    sf.write(tmp_path / "s.wav", np.zeros((44100, 2), dtype=np.float32), 44100)
    assert abs(len(load_audio(tmp_path / "s.wav")) - SR) <= 1


def test_mix_tracks_pads_and_clips(tmp_path):
    write_wav16k(tmp_path / "mic.wav", np.full(SR, 0.8))
    write_wav16k(tmp_path / "sys.wav", np.full(SR // 2, 0.8))
    mixed = mix_tracks([tmp_path / "mic.wav", tmp_path / "sys.wav"])
    assert len(mixed) == SR
    assert mixed.max() <= 1.0
    assert abs(mixed[-1] - 0.8) < 1e-3
```

- [ ] **Step 2: Run to verify failure**

Run: `uv run pytest tests/test_audio.py -q`
Expected: FAIL with `ModuleNotFoundError`

- [ ] **Step 3: Implement**

`eval/meeting_eval/audio.py`:
```python
from pathlib import Path

import numpy as np
import soundfile as sf
import soxr

SR = 16000


def load_audio(path: Path) -> np.ndarray:
    """Mono float32 samples at 16 kHz."""
    data, sr = sf.read(str(path), dtype="float32", always_2d=True)
    mono = data.mean(axis=1)
    if sr != SR:
        mono = soxr.resample(mono, sr, SR)
    return np.ascontiguousarray(mono, dtype=np.float32)


def write_wav16k(path: Path, samples: np.ndarray) -> None:
    path.parent.mkdir(parents=True, exist_ok=True)
    sf.write(str(path), np.clip(samples, -1.0, 1.0), SR, subtype="PCM_16")


def audio_duration(path: Path) -> float:
    info = sf.info(str(path))
    return info.frames / info.samplerate


def mix_tracks(paths: list[Path]) -> np.ndarray:
    tracks = [load_audio(p) for p in paths]
    out = np.zeros(max(len(t) for t in tracks), dtype=np.float32)
    for t in tracks:
        out[:len(t)] += t
    return np.clip(out, -1.0, 1.0)
```

- [ ] **Step 4: Run to verify pass**

Run: `uv run pytest tests/test_audio.py -q`
Expected: `3 passed`

- [ ] **Step 5: Commit**

```bash
git add eval/meeting_eval/audio.py eval/tests/test_audio.py
git commit -m "feat(eval): add 16 kHz audio loading, writing and track mixing"
```

---

### Task 7: Model registry with sha256 lock

**Files:**
- Create: `eval/meeting_eval/models.py`, `eval/tests/test_models.py`

- [ ] **Step 1: Write the failing tests**

`eval/tests/test_models.py`:
```python
import hashlib
import io
import json
import tarfile

import pytest

from meeting_eval.models import MODELS, ChecksumError, ModelFile, ensure_model, model_root

URL = "https://example.invalid/a.bin"


def _writer(payload: bytes, calls: list):
    def download(url, dest):
        calls.append(url)
        dest.parent.mkdir(parents=True, exist_ok=True)
        dest.write_bytes(payload)
    return download


def test_first_download_pins_then_verifies_without_redownload(tmp_path, monkeypatch):
    monkeypatch.setitem(MODELS, "fake", [ModelFile(URL, "a.bin")])
    calls, lock = [], tmp_path / "lock.json"
    for _ in range(2):
        ensure_model("fake", models_dir=tmp_path / "m", lock_path=lock, download=_writer(b"hello", calls))
    assert json.loads(lock.read_text()) == {URL: hashlib.sha256(b"hello").hexdigest()}
    assert calls == [URL]


def test_checksum_mismatch_raises_and_deletes(tmp_path, monkeypatch):
    monkeypatch.setitem(MODELS, "fake", [ModelFile(URL, "a.bin")])
    lock = tmp_path / "lock.json"
    lock.write_text(json.dumps({URL: "0" * 64}))
    with pytest.raises(ChecksumError):
        ensure_model("fake", models_dir=tmp_path / "m", lock_path=lock, download=_writer(b"tampered", []))
    assert not (tmp_path / "m" / "a.bin").exists()


def test_archive_is_extracted(tmp_path, monkeypatch):
    buf = io.BytesIO()
    with tarfile.open(fileobj=buf, mode="w:bz2") as tar:
        info = tarfile.TarInfo("pkg/model.onnx")
        info.size = 3
        tar.addfile(info, io.BytesIO(b"abc"))
    monkeypatch.setitem(MODELS, "fake", [ModelFile(URL, "pkg.tar.bz2", extract_to="pkg")])
    ensure_model("fake", models_dir=tmp_path / "m", lock_path=tmp_path / "lock.json",
                 download=_writer(buf.getvalue(), []))
    assert (tmp_path / "m" / "pkg" / "model.onnx").read_bytes() == b"abc"
    assert model_root("fake", tmp_path / "m") == tmp_path / "m" / "pkg"


def test_model_root_for_single_and_multi_file(tmp_path):
    assert model_root("silero-vad", tmp_path) == tmp_path / "silero_vad.onnx"
    assert model_root("qwen3-asr-1.7b-int8", tmp_path) == tmp_path / "qwen3-asr-1.7b-int8"
```

- [ ] **Step 2: Run to verify failure**

Run: `uv run pytest tests/test_models.py -q`
Expected: FAIL with `ModuleNotFoundError`

- [ ] **Step 3: Implement**

`eval/meeting_eval/models.py`:
```python
import hashlib
import json
import shutil
import tarfile
import urllib.request
from dataclasses import dataclass
from pathlib import Path

from meeting_eval.paths import MODELS_DIR, MODELS_LOCK


class ChecksumError(RuntimeError):
    pass


@dataclass(frozen=True)
class ModelFile:
    url: str
    dest: str                       # path relative to the models directory
    extract_to: str | None = None   # directory created by extracting a .tar.bz2 archive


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


def download_file(url: str, dest: Path) -> None:
    dest.parent.mkdir(parents=True, exist_ok=True)
    part = dest.with_name(dest.name + ".part")
    with urllib.request.urlopen(url) as resp, open(part, "wb") as out:
        shutil.copyfileobj(resp, out, 1 << 20)
    part.replace(dest)


def sha256_file(path: Path) -> str:
    h = hashlib.sha256()
    with open(path, "rb") as f:
        for chunk in iter(lambda: f.read(1 << 20), b""):
            h.update(chunk)
    return h.hexdigest()


def ensure_model(key: str, models_dir: Path = MODELS_DIR, lock_path: Path = MODELS_LOCK,
                 download=download_file) -> None:
    """Download (once), verify against the sha256 lock (pinned on first download) and extract archives."""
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
            with tarfile.open(dest) as tar:
                tar.extractall(models_dir, filter="data")


def model_root(key: str, models_dir: Path = MODELS_DIR) -> Path:
    files = MODELS[key]
    if files[0].extract_to:
        return models_dir / files[0].extract_to
    if len(files) > 1:
        return models_dir / Path(files[0].dest).parts[0]
    return models_dir / files[0].dest
```

- [ ] **Step 4: Run to verify pass**

Run: `uv run pytest tests/test_models.py -q`
Expected: `4 passed`

- [ ] **Step 5: Commit**

```bash
git add eval/meeting_eval/models.py eval/tests/test_models.py
git commit -m "feat(eval): add pinned model registry with sha256 lock"
```

---

### Task 8: Machine profile and peak memory

**Files:**
- Create: `eval/meeting_eval/perf.py`, `eval/tests/test_perf.py`

- [ ] **Step 1: Write the failing tests**

`eval/tests/test_perf.py`:
```python
import time

from meeting_eval.perf import PeakRss, machine_profile


def test_machine_profile_fields(monkeypatch):
    monkeypatch.setenv("EVAL_MACHINE_ID", "test-box")
    p = machine_profile()
    assert p["machine_id"] == "test-box"
    assert p["tier"] in ("apple-silicon", "x86-cpu")
    assert p["physical_cores"] >= 1
    assert p["ram_gb"] > 0


def test_peak_rss_sees_allocation():
    with PeakRss(interval=0.05) as mem:
        block = b"x" * (64 * 2**20)
        time.sleep(0.3)
    assert len(block) == 64 * 2**20
    assert mem.peak_mb > 64
```

- [ ] **Step 2: Run to verify failure**

Run: `uv run pytest tests/test_perf.py -q`
Expected: FAIL with `ModuleNotFoundError`

- [ ] **Step 3: Implement**

`eval/meeting_eval/perf.py`:
```python
import os
import platform
import re
import subprocess
import sys
import threading

import psutil


def tier() -> str:
    return "apple-silicon" if sys.platform == "darwin" and platform.machine() == "arm64" else "x86-cpu"


def cpu_name() -> str:
    if sys.platform == "darwin":
        out = subprocess.run(["sysctl", "-n", "machdep.cpu.brand_string"], capture_output=True, text=True)
        return out.stdout.strip() or "unknown"
    return platform.processor() or "unknown"


def machine_id() -> str:
    if os.environ.get("EVAL_MACHINE_ID"):
        return os.environ["EVAL_MACHINE_ID"]
    return re.sub(r"[^A-Za-z0-9_-]+", "-", platform.node()).strip("-").lower() or "machine"


def default_threads() -> int:
    return psutil.cpu_count(logical=False) or 1


def machine_profile() -> dict:
    return {
        "machine_id": machine_id(),
        "tier": tier(),
        "os": platform.platform(),
        "arch": platform.machine(),
        "cpu": cpu_name(),
        "physical_cores": default_threads(),
        "ram_gb": round(psutil.virtual_memory().total / 2**30, 1),
    }


class PeakRss:
    """Tracks the peak resident memory of this process plus its children (e.g. whisper-cli)."""

    def __init__(self, interval: float = 0.1):
        self.interval = interval
        self._peak = 0
        self._stop = threading.Event()
        self._thread: threading.Thread | None = None

    def _sample(self) -> None:
        total = 0
        try:
            proc = psutil.Process()
            total = proc.memory_info().rss
            for child in proc.children(recursive=True):
                try:
                    total += child.memory_info().rss
                except psutil.Error:
                    pass
        except psutil.Error:
            pass
        self._peak = max(self._peak, total)

    def _loop(self) -> None:
        while not self._stop.wait(self.interval):
            self._sample()

    def __enter__(self) -> "PeakRss":
        self._sample()
        self._thread = threading.Thread(target=self._loop, daemon=True)
        self._thread.start()
        return self

    def __exit__(self, *exc) -> None:
        self._sample()
        self._stop.set()
        self._thread.join()

    @property
    def peak_mb(self) -> float:
        return round(self._peak / 2**20, 1)
```

- [ ] **Step 4: Run to verify pass**

Run: `uv run pytest tests/test_perf.py -q`
Expected: `2 passed`

- [ ] **Step 5: Commit**

```bash
git add eval/meeting_eval/perf.py eval/tests/test_perf.py
git commit -m "feat(eval): add machine profile and peak RSS monitor"
```

---

### Task 9: Engines (sherpa-onnx Qwen3-ASR, whisper-cli, sherpa-onnx diarization)

**Files:**
- Create: `eval/meeting_eval/engines.py`, `eval/tests/test_engines.py`

Only the pure helpers are unit-tested here. The model-backed paths are covered by the smoke test in Task 14.

- [ ] **Step 1: Write the failing tests**

`eval/tests/test_engines.py`:
```python
import json
from pathlib import Path

from meeting_eval.align import AsrSegment
from meeting_eval.engines import build_whisper_command, parse_whisper_json


def test_build_whisper_command_forced_language_with_prompt():
    cmd = build_whisper_command("whisper-cli", Path("m.bin"), Path("vad.bin"), 4, "id", "Qwen, Tauri",
                                [(Path("a.wav"), Path("out/0")), (Path("b.wav"), Path("out/1"))])
    assert cmd[:3] == ["whisper-cli", "-m", "m.bin"]
    assert cmd[cmd.index("-l") + 1] == "id"
    assert cmd[cmd.index("-mc") + 1] == "0"
    assert "--vad" in cmd and cmd[cmd.index("-vm") + 1] == "vad.bin"
    assert cmd[cmd.index("--prompt") + 1] == "Qwen, Tauri"
    assert cmd[-8:] == ["-f", "a.wav", "-of", str(Path("out/0")), "-f", "b.wav", "-of", str(Path("out/1"))]


def test_build_whisper_command_auto_language_without_prompt():
    cmd = build_whisper_command("w", Path("m"), Path("v"), 2, None, None, [(Path("a.wav"), Path("o"))])
    assert cmd[cmd.index("-l") + 1] == "auto"
    assert "--prompt" not in cmd


def test_parse_whisper_json_uses_ms_offsets_and_skips_empty_text():
    text = json.dumps({"result": {"language": "id"}, "transcription": [
        {"offsets": {"from": 0, "to": 2500}, "text": " Halo semua."},
        {"offsets": {"from": 2500, "to": 3000}, "text": "  "},
        {"offsets": {"from": 3000, "to": 4200}, "text": " Oke."},
    ]})
    assert parse_whisper_json(text) == [AsrSegment(0.0, 2.5, "Halo semua."), AsrSegment(3.0, 4.2, "Oke.")]
```

- [ ] **Step 2: Run to verify failure**

Run: `uv run pytest tests/test_engines.py -q`
Expected: FAIL with `ModuleNotFoundError`

- [ ] **Step 3: Implement**

`eval/meeting_eval/engines.py`:
```python
import json
import os
import shutil
import subprocess
import tempfile
import time
from pathlib import Path

import numpy as np
import sherpa_onnx

from meeting_eval.align import AsrSegment
from meeting_eval.audio import SR, audio_duration, load_audio, write_wav16k
from meeting_eval.reference import Turn

WHISPER_BATCH = 50         # keeps the command line under Windows' 32k-character limit
QWEN_MAX_SPEECH = 15.0     # audio tokens + prompt + generated tokens must fit max_total_len 512
QWEN_MAX_NEW_TOKENS = 256  # the default 128 truncates fast speech in 20 s chunks


def _one(directory: Path, pattern: str) -> Path:
    matches = sorted(directory.glob(pattern))
    if len(matches) != 1:
        raise FileNotFoundError(f"expected exactly one {pattern} in {directory}, found {matches}")
    return matches[0]


def vad_segments(samples: np.ndarray, vad_model: Path, max_speech: float = QWEN_MAX_SPEECH):
    """Split audio into speech chunks with Silero VAD; returns [(start_seconds, samples)]."""
    cfg = sherpa_onnx.VadModelConfig()
    cfg.silero_vad.model = str(vad_model)
    cfg.silero_vad.min_silence_duration = 0.5
    cfg.silero_vad.max_speech_duration = max_speech
    cfg.sample_rate = SR
    vad = sherpa_onnx.VoiceActivityDetector(cfg, buffer_size_in_seconds=max_speech + 10)
    window = cfg.silero_vad.window_size
    chunks: list[tuple[float, np.ndarray]] = []

    def drain() -> None:
        while not vad.empty():
            chunks.append((vad.front.start / SR, np.asarray(vad.front.samples, dtype=np.float32)))
            vad.pop()

    for i in range(0, len(samples), window):
        vad.accept_waveform(samples[i:i + window])
        drain()
    vad.flush()
    drain()
    return chunks


class QwenSherpaEngine:
    """Qwen3-ASR via sherpa-onnx. This path has no language parameter: language is always auto-detected."""

    def __init__(self, model_dir: Path, vad_model: Path, num_threads: int):
        self.model_dir, self.vad_model, self.num_threads = model_dir, vad_model, num_threads
        self.recognizer = None
        self.load_seconds = 0.0

    def load(self, glossary: list[str]) -> None:
        t = time.perf_counter()
        self.recognizer = sherpa_onnx.OfflineRecognizer.from_qwen3_asr(
            conv_frontend=str(_one(self.model_dir, "conv_frontend*.onnx")),
            encoder=str(_one(self.model_dir, "encoder*.onnx")),
            decoder=str(_one(self.model_dir, "decoder*.onnx")),
            tokenizer=str(self.model_dir / "tokenizer"),
            num_threads=self.num_threads,
            max_new_tokens=QWEN_MAX_NEW_TOKENS,
            hotwords=",".join(glossary),
        )
        self.load_seconds = time.perf_counter() - t

    def transcribe_many(self, paths: list[Path], lang: str | None) -> tuple[list[list[AsrSegment]], float]:
        t = time.perf_counter()
        results = []
        for path in paths:
            segments = []
            for start, chunk in vad_segments(load_audio(path), self.vad_model):
                stream = self.recognizer.create_stream()
                stream.accept_waveform(SR, chunk)
                self.recognizer.decode_stream(stream)
                text = stream.result.text.strip()
                if text:
                    segments.append(AsrSegment(round(start, 3), round(start + len(chunk) / SR, 3), text))
            results.append(segments)
        return results, time.perf_counter() - t


def build_whisper_command(cli: str, model: Path, vad_model: Path, threads: int, lang: str | None,
                          prompt: str | None, inputs: list[tuple[Path, Path]]) -> list[str]:
    cmd = [cli, "-m", str(model), "-l", lang or "auto", "-t", str(threads), "-mc", "0",
           "--vad", "-vm", str(vad_model), "-oj", "-np"]
    if prompt:
        cmd += ["--prompt", prompt]
    for wav, out_prefix in inputs:
        cmd += ["-f", str(wav), "-of", str(out_prefix)]
    return cmd


def parse_whisper_json(text: str) -> list[AsrSegment]:
    segments = []
    for item in json.loads(text).get("transcription", []):
        t = item["text"].strip()
        if t:
            segments.append(AsrSegment(item["offsets"]["from"] / 1000, item["offsets"]["to"] / 1000, t))
    return segments


def whisper_cli() -> str:
    found = os.environ.get("WHISPER_CLI") or shutil.which("whisper-cli")
    if not found:
        raise RuntimeError("whisper-cli not found: install whisper.cpp (macOS: brew install whisper-cpp) "
                           "or set WHISPER_CLI to the binary path")
    return found


class WhisperCliEngine:
    """Whisper via the whisper.cpp CLI with its built-in Silero VAD and context carry-over disabled."""

    def __init__(self, cli: str, model: Path, vad_model: Path, num_threads: int):
        self.cli, self.model, self.vad_model, self.num_threads = cli, model, vad_model, num_threads
        self.prompt: str | None = None
        self.load_seconds = 0.0

    def _run(self, cmd: list[str], timeout: float) -> None:
        proc = subprocess.run(cmd, capture_output=True, text=True, encoding="utf-8", errors="replace",
                              timeout=timeout)
        if proc.returncode != 0:
            raise RuntimeError(f"whisper-cli exited {proc.returncode}: {proc.stderr[-2000:]}")

    def load(self, glossary: list[str]) -> None:
        """Every CLI call reloads the model, so load time is measured on 1 s of silence and subtracted later."""
        self.prompt = ", ".join(glossary) or None
        with tempfile.TemporaryDirectory() as tmp:
            silence = Path(tmp) / "silence.wav"
            write_wav16k(silence, np.zeros(SR, dtype=np.float32))
            cmd = build_whisper_command(self.cli, self.model, self.vad_model, self.num_threads, "en", None,
                                        [(silence, Path(tmp) / "silence")])
            t = time.perf_counter()
            self._run(cmd, timeout=600)
            self.load_seconds = time.perf_counter() - t

    def transcribe_many(self, paths: list[Path], lang: str | None) -> tuple[list[list[AsrSegment]], float]:
        results: list[list[AsrSegment]] = []
        process = 0.0
        with tempfile.TemporaryDirectory() as tmp:
            for b in range(0, len(paths), WHISPER_BATCH):
                batch = paths[b:b + WHISPER_BATCH]
                inputs = [(p, Path(tmp) / str(b + i)) for i, p in enumerate(batch)]
                audio_sec = sum(audio_duration(p) for p in batch)
                cmd = build_whisper_command(self.cli, self.model, self.vad_model, self.num_threads, lang,
                                            self.prompt, inputs)
                t = time.perf_counter()
                self._run(cmd, timeout=max(600.0, 3 * audio_sec))
                process += max(0.0, time.perf_counter() - t - self.load_seconds)
                for _, prefix in inputs:
                    out = prefix.with_name(prefix.name + ".json")
                    results.append(parse_whisper_json(out.read_text(encoding="utf-8", errors="replace")))
        return results, process


class SherpaDiarizer:
    """pyannote segmentation + speaker embeddings + clustering via sherpa-onnx."""

    def __init__(self, seg_model: Path, emb_model: Path, num_threads: int, threshold: float = 0.5):
        self.seg_model, self.emb_model = seg_model, emb_model
        self.num_threads, self.threshold = num_threads, threshold
        self.load_seconds = 0.0
        self._instances: dict[int, object] = {}  # built once per speaker count, so RTF excludes model load

    def _build(self, num_speakers: int):
        cfg = sherpa_onnx.OfflineSpeakerDiarizationConfig(
            segmentation=sherpa_onnx.OfflineSpeakerSegmentationModelConfig(
                pyannote=sherpa_onnx.OfflineSpeakerSegmentationPyannoteModelConfig(model=str(self.seg_model)),
                num_threads=self.num_threads,
            ),
            embedding=sherpa_onnx.SpeakerEmbeddingExtractorConfig(model=str(self.emb_model),
                                                                  num_threads=self.num_threads),
            clustering=sherpa_onnx.FastClusteringConfig(num_clusters=num_speakers, threshold=self.threshold),
            min_duration_on=0.3,
            min_duration_off=0.5,
        )
        if not cfg.validate():
            raise RuntimeError("invalid diarization config (missing model files?)")
        return sherpa_onnx.OfflineSpeakerDiarization(cfg)

    def instance(self, num_speakers: int = -1):
        if num_speakers not in self._instances:
            self._instances[num_speakers] = self._build(num_speakers)
        return self._instances[num_speakers]

    def load(self) -> None:
        t = time.perf_counter()
        self.instance(-1)
        self.load_seconds = time.perf_counter() - t

    def diarize(self, samples: np.ndarray, num_speakers: int = -1) -> list[Turn]:
        result = self.instance(num_speakers).process(samples).sort_by_start_time()
        return [Turn(f"spk{r.speaker}", round(r.start, 3), round(r.end, 3)) for r in result]
```

- [ ] **Step 4: Run to verify pass**

Run: `uv run pytest tests/test_engines.py -q`
Expected: `3 passed`

- [ ] **Step 5: Commit**

```bash
git add eval/meeting_eval/engines.py eval/tests/test_engines.py
git commit -m "feat(eval): add Qwen3-ASR, whisper-cli and diarization engine wrappers"
```

---

### Task 10: Datasets (FLEURS, AMI, internal)

**Files:**
- Create: `eval/meeting_eval/datasets.py`, `eval/tests/test_datasets.py`

- [ ] **Step 1: Write the failing tests**

`eval/tests/test_datasets.py`:
```python
import io
import json
import tarfile
import zipfile

import numpy as np

from meeting_eval.audio import SR, write_wav16k
from meeting_eval.datasets import (
    load_set, parse_ami_words, parse_fleurs_tsv, prepare_ami, prepare_fleurs, select_subset,
)
from meeting_eval.reference import Recording, Segment, save_recording

AMI_XML = b"""<?xml version="1.0" encoding="ISO-8859-1" standalone="yes"?>
<nite:root nite:id="ES2004a.A.words" xmlns:nite="http://nite.sourceforge.net/">
   <w nite:id="w0" starttime="0.37" endtime="0.95">Hmm</w>
   <w nite:id="w1" starttime="0.95" endtime="1.53">hmm</w>
   <w nite:id="w2" starttime="1.53" endtime="1.76">hmm</w>
   <w nite:id="w3" starttime="1.76" endtime="1.76" punc="true">.</w>
   <vocalsound nite:id="w4" starttime="5.0" endtime="5.1" type="cough"/>
   <w nite:id="w5" starttime="17.88" endtime="18.15">Yeah</w>
   <w nite:id="w6" starttime="63.81" endtime="64.2">Okay</w>
   <w nite:id="w7" starttime="64.2" endtime="66.04">Yep</w>
</nite:root>"""


def test_parse_fleurs_tsv_and_subset_is_deterministic():
    tsv = "1\ta.wav\tHalo.\thalo\n2\tb.wav\tApa kabar?\tapa kabar\n2\tb.wav\tApa kabar?\tapa kabar\n3\tc.wav\tBaik.\tbaik\n"
    rows = parse_fleurs_tsv(tsv)
    assert rows[0] == ("a.wav", "Halo.")
    first, second = select_subset(rows, 2, seed=13), select_subset(rows, 2, seed=13)
    assert first == second and len(first) == 2 and len({f for f, _ in first}) == 2


def test_prepare_fleurs_with_fake_fetch(tmp_path):
    src = tmp_path / "src"
    tsv = src / "test.tsv"
    src.mkdir()
    tsv.write_text("1\ta.wav\tHalo.\thalo\n2\tb.wav\tApa kabar?\tapa\n3\tc.wav\tBaik.\tbaik\n", encoding="utf-8")
    tar_path = src / "test.tar.gz"
    with tarfile.open(tar_path, "w:gz") as tar:
        for name in ("a.wav", "b.wav", "c.wav"):
            write_wav16k(src / name, np.zeros(SR // 2, dtype=np.float32))
            tar.add(src / name, arcname=f"test/{name}")

    def fetch(filename):
        return str(tsv if filename.endswith(".tsv") else tar_path)

    set_dir = prepare_fleurs("id", data_dir=tmp_path / "data", n=2, seed=1, fetch=fetch)
    rset = load_set("fleurs-id", tmp_path / "data")
    assert set_dir.name == "fleurs-id"
    assert len(rset.recordings) == 2
    rec = rset.recordings[0]
    assert rec.lang == "id" and rec.segments[0].end == 0.5
    assert json.loads((set_dir / "subset.json").read_text())["seed"] == 1
    assert prepare_fleurs("id", data_dir=tmp_path / "data", n=2, seed=1, fetch=None) == set_dir  # cached


def test_parse_ami_words_groups_on_gaps_and_skips_punctuation():
    assert parse_ami_words(AMI_XML, "A") == [
        Segment("A", 0.37, 1.76, "Hmm hmm hmm", "en"),
        Segment("A", 17.88, 18.15, "Yeah", "en"),
        Segment("A", 63.81, 66.04, "Okay Yep", "en"),
    ]


def test_prepare_ami_with_fake_fetch(tmp_path):
    def fetch(url, dest):
        dest.parent.mkdir(parents=True, exist_ok=True)
        if url.endswith(".zip"):
            with zipfile.ZipFile(dest, "w") as zf:
                zf.writestr("words/ES2004a.A.words.xml", AMI_XML)
                zf.writestr("words/ES2004a.B.words.xml", AMI_XML.replace(b"Hmm", b"So"))
        elif url.endswith(".wav"):
            write_wav16k(dest, np.zeros(SR, dtype=np.float32))
        else:
            dest.write_text("SPEAKER ES2004a 1 0.37 1.39 <NA> <NA> MEO015 <NA> <NA>\n")

    prepare_ami(tmp_path / "data", meetings=("ES2004a",), fetch_url=fetch)
    rec = load_set("ami", tmp_path / "data").recordings[0]
    assert rec.id == "ES2004a" and rec.lang == "en"
    assert {s.speaker for s in rec.segments} == {"A", "B"}
    assert [s.start for s in rec.segments] == sorted(s.start for s in rec.segments)
    assert rec.num_speakers == 1  # from reference.rttm


def test_load_set_mixes_dual_track_and_reads_glossary(tmp_path):
    rec_dir = tmp_path / "internal" / "rapat1"
    save_recording(Recording("rapat1", rec_dir, "mix", [Segment("Budi", 0.0, 1.0, "halo", "id")]))
    write_wav16k(rec_dir / "mic.wav", np.zeros(SR, dtype=np.float32))
    write_wav16k(rec_dir / "system.wav", np.zeros(SR, dtype=np.float32))
    (tmp_path / "internal" / "glossary.txt").write_text("Tauri\nSherpa, ONNX\n\n", encoding="utf-8")
    (tmp_path / "internal" / "_notes").mkdir()
    rset = load_set("internal", tmp_path)
    assert (rec_dir / "audio.wav").exists()
    assert [r.id for r in rset.recordings] == ["rapat1"]
    assert rset.glossary == ["Tauri", "Sherpa  ONNX"]
```

- [ ] **Step 2: Run to verify failure**

Run: `uv run pytest tests/test_datasets.py -q`
Expected: FAIL with `ModuleNotFoundError`

- [ ] **Step 3: Implement**

`eval/meeting_eval/datasets.py`:
```python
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
    found = sum(1 for d in set_dir.iterdir() if d.is_dir())
    if found != len(wanted):
        raise RuntimeError(f"fleurs-{lang}: expected {len(wanted)} files, extracted {found}")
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
```

- [ ] **Step 4: Run to verify pass**

Run: `uv run pytest tests/test_datasets.py -q`
Expected: `5 passed`

- [ ] **Step 5: Commit**

```bash
git add eval/meeting_eval/datasets.py eval/tests/test_datasets.py
git commit -m "feat(eval): add FLEURS, AMI and internal dataset preparation"
```

---

### Task 11: Candidates

**Files:**
- Create: `eval/meeting_eval/candidates.py`, `eval/tests/test_candidates.py`

- [ ] **Step 1: Write the failing tests**

`eval/tests/test_candidates.py`:
```python
from meeting_eval.candidates import ASR_CANDIDATES, DIAR_CANDIDATES, applies
from meeting_eval.models import MODELS


def test_candidate_ids_unique_and_models_registered():
    ids = [c.id for c in ASR_CANDIDATES] + [c.id for c in DIAR_CANDIDATES]
    assert len(ids) == len(set(ids))
    for c in ASR_CANDIDATES:
        assert c.model in MODELS
    for c in DIAR_CANDIDATES:
        assert c.segmentation in MODELS and c.embedding in MODELS


def test_internal_only_variants_skip_public_sets():
    by_id = {c.id: c for c in ASR_CANDIDATES}
    assert applies(by_id["whisper-turbo-q5"], "fleurs-id")
    assert not applies(by_id["whisper-turbo-q5-auto"], "fleurs-id")
    assert applies(by_id["whisper-turbo-q5-auto"], "internal")


def test_qwen_candidates_always_auto_language():
    assert all(c.lang_mode == "auto" for c in ASR_CANDIDATES if c.engine == "qwen")
```

- [ ] **Step 2: Run to verify failure**

Run: `uv run pytest tests/test_candidates.py -q`
Expected: FAIL with `ModuleNotFoundError`

- [ ] **Step 3: Implement**

`eval/meeting_eval/candidates.py`:
```python
from dataclasses import dataclass


@dataclass(frozen=True)
class AsrCandidate:
    id: str
    engine: str                 # "qwen" | "whisper"
    model: str                  # key in models.MODELS
    lang_mode: str = "forced"   # "forced" = recording language (mix → id); "auto" = detect
    use_glossary: bool = False
    internal_only: bool = False


@dataclass(frozen=True)
class DiarCandidate:
    id: str
    embedding: str              # key in models.MODELS
    speaker_count: str          # "auto" (threshold clustering) | "oracle" (true count given)
    segmentation: str = "pyannote-seg-3.0"
    threshold: float = 0.5


ASR_CANDIDATES = [
    AsrCandidate("qwen3-0.6b-int8", "qwen", "qwen3-asr-0.6b-int8", lang_mode="auto"),
    AsrCandidate("qwen3-1.7b-int8", "qwen", "qwen3-asr-1.7b-int8", lang_mode="auto"),
    AsrCandidate("whisper-turbo-q5", "whisper", "whisper-large-v3-turbo-q5_0"),
    AsrCandidate("whisper-turbo-q8", "whisper", "whisper-large-v3-turbo-q8_0"),
    AsrCandidate("whisper-large-v3-q5", "whisper", "whisper-large-v3-q5_0"),
    AsrCandidate("whisper-turbo-q5-auto", "whisper", "whisper-large-v3-turbo-q5_0",
                 lang_mode="auto", internal_only=True),
    AsrCandidate("whisper-turbo-q5-glossary", "whisper", "whisper-large-v3-turbo-q5_0",
                 use_glossary=True, internal_only=True),
    AsrCandidate("qwen3-1.7b-int8-glossary", "qwen", "qwen3-asr-1.7b-int8",
                 lang_mode="auto", use_glossary=True, internal_only=True),
]

DIAR_CANDIDATES = [
    DiarCandidate(f"seg30-{emb}-{count}", emb, count)
    for emb in ("campplus-zh-en", "wespeaker-resnet34")
    for count in ("auto", "oracle")
]

DIAR_SETS = ("ami", "internal")


def applies(candidate: AsrCandidate, set_name: str) -> bool:
    return not candidate.internal_only or set_name == "internal"
```

- [ ] **Step 4: Run to verify pass**

Run: `uv run pytest tests/test_candidates.py -q`
Expected: `3 passed`

- [ ] **Step 5: Commit**

```bash
git add eval/meeting_eval/candidates.py eval/tests/test_candidates.py
git commit -m "feat(eval): define ASR and diarization candidates"
```

---

### Task 12: Runner CLI (prepare / run, resumable)

**Files:**
- Create: `eval/meeting_eval/run.py`, `eval/tests/test_run.py`

- [ ] **Step 1: Write the failing tests**

`eval/tests/test_run.py`:
```python
import json

from meeting_eval.candidates import AsrCandidate
from meeting_eval.datasets import RecordingSet
from meeting_eval.reference import Recording
from meeting_eval.run import lang_for, run_all

PROFILE = {"machine_id": "box", "tier": "x86-cpu", "os": "t", "arch": "x", "cpu": "c",
           "physical_cores": 2, "ram_gb": 8.0}


def _lines(path):
    return [json.loads(line) for line in path.read_text().splitlines()]


def test_lang_for():
    forced = AsrCandidate("a", "whisper", "m")
    auto = AsrCandidate("b", "qwen", "m", lang_mode="auto")
    rec = lambda lang: Recording("r", None, lang, [])
    assert lang_for(forced, rec("mix")) == "id"
    assert lang_for(forced, rec("en")) == "en"
    assert lang_for(auto, rec("id")) is None


def test_run_all_records_failures_and_resumes(tmp_path):
    calls, fail = [], {"whisper-turbo-q5"}

    def asr_runner(cand, rset, threads):
        calls.append(cand.id)
        if cand.id in fail:
            raise RuntimeError("boom")
        return {"kind": "asr", "candidate": cand.id, "set": rset.name, "status": "ok"}

    loader = lambda name: RecordingSet(name, [], [])
    only = {"qwen3-0.6b-int8", "whisper-turbo-q5"}
    run_all(["fleurs-id"], {"asr"}, only, 2, PROFILE, tmp_path, asr_runner=asr_runner, loader=loader)
    lines = _lines(tmp_path / "box.jsonl")
    assert [l["kind"] for l in lines] == ["profile", "asr", "asr"]
    assert {l["candidate"]: l["status"] for l in lines[1:]} == {"qwen3-0.6b-int8": "ok", "whisper-turbo-q5": "failed"}
    assert "boom" in lines[2]["error"]

    fail.clear()
    calls.clear()
    run_all(["fleurs-id"], {"asr"}, only, 2, PROFILE, tmp_path, asr_runner=asr_runner, loader=loader)
    assert calls == ["whisper-turbo-q5"]


def test_glossary_variants_need_a_glossary(tmp_path):
    seen = []

    def asr_runner(cand, rset, threads):
        seen.append(cand.id)
        return {"kind": "asr", "candidate": cand.id, "set": rset.name, "status": "ok"}

    run_all(["internal"], {"asr"}, set(), 2, PROFILE, tmp_path, asr_runner=asr_runner,
            loader=lambda name: RecordingSet(name, [], []))
    assert "whisper-turbo-q5-auto" in seen
    assert not any(i.endswith("-glossary") for i in seen)
```

- [ ] **Step 2: Run to verify failure**

Run: `uv run pytest tests/test_run.py -q`
Expected: FAIL with `ModuleNotFoundError`

- [ ] **Step 3: Implement**

`eval/meeting_eval/run.py`:
```python
import argparse
import json
import time
import traceback
from dataclasses import asdict
from pathlib import Path

from meeting_eval import candidates as C
from meeting_eval.audio import audio_duration, load_audio
from meeting_eval.datasets import PREPARERS, RecordingSet, load_set
from meeting_eval.engines import QwenSherpaEngine, SherpaDiarizer, WhisperCliEngine, whisper_cli
from meeting_eval.models import ensure_model, model_root
from meeting_eval.paths import DATA_DIR, RESULTS_DIR
from meeting_eval.perf import PeakRss, default_threads, machine_profile
from meeting_eval.reference import Recording


def lang_for(cand: C.AsrCandidate, rec: Recording) -> str | None:
    if cand.lang_mode == "auto":
        return None
    return "id" if rec.lang == "mix" else rec.lang


def make_asr_engine(cand: C.AsrCandidate, threads: int):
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
    with PeakRss() as mem:
        engine.load(rset.glossary if cand.use_glossary else [])
        for lang, recs in by_lang.items():
            segments, seconds = engine.transcribe_many([r.audio for r in recs], lang)
            process += seconds
            hyps.update({r.id: s for r, s in zip(recs, segments)})
    audio = sum(audio_duration(r.audio) for r in rset.recordings)
    return {"kind": "asr", "candidate": cand.id, "set": rset.name, "status": "ok",
            **_timing(engine.load_seconds, process, audio, mem.peak_mb),
            "recordings": [{"id": r.id, "segments": [asdict(s) for s in hyps[r.id]]} for r in rset.recordings]}


def run_diar(cand: C.DiarCandidate, rset: RecordingSet, threads: int, factory=make_diarizer) -> dict:
    diarizer = factory(cand, threads)
    out, process = [], 0.0
    with PeakRss() as mem:
        diarizer.load()
        for rec in rset.recordings:
            samples = load_audio(rec.audio)
            n = rec.num_speakers if cand.speaker_count == "oracle" else -1
            diarizer.instance(n)  # model construction stays outside the timed region
            t = time.perf_counter()
            turns = diarizer.diarize(samples, n)
            process += time.perf_counter() - t
            out.append({"id": rec.id, "turns": [asdict(x) for x in turns]})
    audio = sum(audio_duration(r.audio) for r in rset.recordings)
    return {"kind": "diar", "candidate": cand.id, "set": rset.name, "status": "ok",
            **_timing(diarizer.load_seconds, process, audio, mem.peak_mb), "recordings": out}


def results_file(machine: str, results_dir: Path = RESULTS_DIR) -> Path:
    return results_dir / f"{machine}.jsonl"


def completed(path: Path) -> set[tuple[str, str, str]]:
    if not path.exists():
        return set()
    done = set()
    for line in path.read_text(encoding="utf-8").splitlines():
        r = json.loads(line)
        if r.get("status") == "ok":
            done.add((r["kind"], r["candidate"], r["set"]))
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
    for set_name in set_names:
        rset = loader(set_name)
        jobs = []
        if "asr" in kinds:
            jobs += [("asr", c) for c in C.ASR_CANDIDATES
                     if C.applies(c, set_name) and (not c.use_glossary or rset.glossary)]
        if "diar" in kinds and set_name in C.DIAR_SETS:
            jobs += [("diar", c) for c in C.DIAR_CANDIDATES]
        for kind, cand in jobs:
            if only_ids and cand.id not in only_ids:
                continue
            if (kind, cand.id, set_name) in done:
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
```

- [ ] **Step 4: Run to verify pass**

Run: `uv run pytest tests/test_run.py -q`
Expected: `3 passed`

- [ ] **Step 5: Commit**

```bash
git add eval/meeting_eval/run.py eval/tests/test_run.py
git commit -m "feat(eval): add resumable benchmark runner CLI"
```

---

### Task 13: Report and decision rule

**Files:**
- Create: `eval/meeting_eval/report.py`, `eval/tests/test_report.py`

- [ ] **Step 1: Write the failing tests**

`eval/tests/test_report.py`:
```python
import json

import numpy as np
import pytest

from meeting_eval.audio import SR, write_wav16k
from meeting_eval.reference import Recording, Segment, save_recording
from meeting_eval.report import Option, build_report, choose, choose_diarization


def test_choose_prefers_accuracy_within_budget():
    opts = [Option("fast", 0.20, 0.10, 0.1), Option("best", 0.10, 0.05, 0.6), Option("mid", 0.15, 0.07, 0.4)]
    assert choose(opts, 0.5).candidate == "mid"
    assert choose(opts, 0.05) is None


def test_choose_breaks_ties_on_cer():
    assert choose([Option("a", 0.1, 0.09, 0.1), Option("b", 0.1, 0.05, 0.1)], 0.5).candidate == "b"


def test_choose_diarization_budget_and_fallback():
    opts = [Option("good", 0.10, 0.0, 0.30), Option("fast", 0.20, 0.0, 0.05)]
    assert choose_diarization(opts, asr_rtf=0.1, budget=0.5) == (opts[0], True)
    assert choose_diarization(opts, asr_rtf=0.3, budget=0.5) == (opts[1], True)
    assert choose_diarization(opts, asr_rtf=0.6, budget=0.5) == (opts[1], False)


def _asr(cand, set_name, process, segments_by_rec):
    return {"kind": "asr", "candidate": cand, "set": set_name, "status": "ok", "machine": "box",
            "load_sec": 1.0, "process_sec": process, "audio_sec": 10.0, "rtf": process / 10, "peak_rss_mb": 500.0,
            "recordings": [{"id": rid, "segments": segs} for rid, segs in segments_by_rec.items()]}


def test_build_report_end_to_end(tmp_path):
    pytest.importorskip("meeteval")
    data, results = tmp_path / "data", tmp_path / "results"
    fleurs = Recording("u1", data / "fleurs-id" / "u1", "id", [Segment("S", 0.0, 1.0, "halo apa kabar", "id")])
    ami = Recording("m1", data / "ami" / "m1", "en", [Segment("A", 0.0, 2.0, "good morning", "en"),
                                                     Segment("B", 3.0, 5.0, "hello there", "en")])
    for rec in (fleurs, ami):
        save_recording(rec)
        write_wav16k(rec.audio, np.zeros(SR, dtype=np.float32))
    seg = lambda s, e, t: {"start": s, "end": e, "text": t}
    ami_hyp = {"m1": [seg(0.0, 2.0, "good morning"), seg(3.0, 5.0, "hello there")]}
    lines = [
        {"kind": "profile", "machine_id": "box", "tier": "x86-cpu", "os": "t", "arch": "x", "cpu": "c",
         "physical_cores": 4, "ram_gb": 16.0},
        _asr("qwen3-0.6b-int8", "fleurs-id", 1.0, {"u1": [seg(0.0, 1.0, "halo apa kabar")]}),
        _asr("qwen3-0.6b-int8", "ami", 6.0, ami_hyp),
        _asr("whisper-turbo-q5", "fleurs-id", 2.0, {"u1": [seg(0.0, 1.0, "halo apa")]}),
        _asr("whisper-turbo-q5", "ami", 2.0, ami_hyp),
        {"kind": "diar", "candidate": "seg30-campplus-zh-en-auto", "set": "ami", "status": "ok", "machine": "box",
         "load_sec": 0.2, "process_sec": 1.0, "audio_sec": 10.0, "rtf": 0.1, "peak_rss_mb": 300.0,
         "recordings": [{"id": "m1", "turns": [{"speaker": "spk0", "start": 0.0, "end": 2.0},
                                               {"speaker": "spk1", "start": 3.0, "end": 5.0}]}]},
    ]
    results.mkdir()
    (results / "box.jsonl").write_text("\n".join(json.dumps(l) for l in lines) + "\n")

    report = build_report(results, data)
    final_line = next(l for l in report.splitlines() if l.startswith("- Final-pass ASR"))
    live_line = next(l for l in report.splitlines() if l.startswith("- Live ASR"))
    diar_line = next(l for l in report.splitlines() if l.startswith("- Diarization"))
    assert "**whisper-turbo-q5**" in final_line
    assert "**qwen3-0.6b-int8**" in live_line
    assert "**seg30-campplus-zh-en-auto**" in diar_line
    assert "provisional" in report  # no internal recordings
```

- [ ] **Step 2: Run to verify failure**

Run: `uv run --extra report pytest tests/test_report.py -q`
Expected: FAIL with `ModuleNotFoundError`

- [ ] **Step 3: Implement**

`eval/meeting_eval/report.py`:
```python
import json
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
            r = json.loads(line)
            if r["kind"] == "profile":
                profiles[r["machine_id"]] = r
            elif r.get("status") == "ok":
                records[(r["machine"], r["kind"], r["candidate"], r["set"])] = r
    return profiles, records


def score_asr_record(record: dict, rset: RecordingSet) -> tuple[ErrorCount, ErrorCount]:
    recs = {r.id: r for r in rset.recordings}
    wer = cer = ErrorCount(0, 0)
    for item in record["recordings"]:
        ref = recs[item["id"]].reference_text()
        hyp = " ".join(s["text"] for s in sorted(item["segments"], key=lambda s: s["start"]))
        wer += word_errors(ref, hyp)
        cer += char_errors(ref, hyp)
    return wer, cer


def score_diar_record(record: dict, rset: RecordingSet) -> DerResult:
    recs = {r.id: r for r in rset.recordings}
    total = DerResult(0, 0, 0, 0)
    for item in record["recordings"]:
        total += diarization_error(recs[item["id"]].reference_turns(), [Turn(**t) for t in item["turns"]])
    return total


def score_cpwer(asr_record: dict, diar_record: dict, rset: RecordingSet) -> ErrorCount:
    recs = {r.id: r for r in rset.recordings}
    turns = {i["id"]: [Turn(**t) for t in i["turns"]] for i in diar_record["recordings"]}
    total = ErrorCount(0, 0)
    for item in asr_record["recordings"]:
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
    sets = sorted({k[3] for k in records})
    rsets = {s: load_set(s, data_dir) for s in sets}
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
    out += _table(["machine", "tier", "cpu", "cores", "RAM GB", "os"],
                  [[m, p["tier"], p["cpu"], str(p["physical_cores"]), str(p["ram_gb"]), p["os"]]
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

    accuracy_set = "internal" if any(k[1] == "internal" for k in acc) else "fleurs-id"
    long_sets = [s for s in LONG_SETS if s in sets] or list(SHORT_SETS)
    base = [c for c in C.ASR_CANDIDATES if not c.internal_only]
    out += ["", "## Decisions", ""]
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

        final = choose(options(long_sets), FINAL_BUDGET)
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
            asr_rtf = final.rtf if final else 0.0
            d, within = choose_diarization(diar_opts, asr_rtf)
            note = "" if within else (f" — nothing fits the {FINAL_BUDGET} budget; fastest chosen, post-meeting "
                                      f"processing ≈ {(d.rtf + asr_rtf) * 60:.0f} min per hour of audio")
            out.append(f"- Diarization: **{d.candidate}** (DER {_pct(d.error)} %, RTF {d.rtf:.2f}){note}")
        out.append("")

    out += ["## Limitations", "",
            "- FLEURS is read speech; spontaneous meeting speech typically scores about 1.5× worse.",
            "- AMI is English only; no public Indonesian–English code-switching set exists."
            + ("" if "internal" in sets else " **No internal recordings were evaluated, so these decisions are "
                                             "provisional.**"),
            "- AMI WER is speaker-agnostic (time-ordered concatenation); cpWER is the speaker-attributed metric.",
            "- Qwen3-ASR (sherpa-onnx) always auto-detects the language; Whisper candidates force the recording "
            "language (mix → id)."]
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
```

- [ ] **Step 4: Run to verify pass**

Run: `uv run --extra report pytest tests/test_report.py -q`
Expected: `4 passed`

- [ ] **Step 5: Run the full suite**

Run: `uv run --extra report pytest -q`
Expected: all tests pass (`test_smoke.py` does not exist yet).

- [ ] **Step 6: Commit**

```bash
git add eval/meeting_eval/report.py eval/tests/test_report.py
git commit -m "feat(eval): add scoring report with per-tier decision rule"
```

---

### Task 14: Smoke tests with real models

**Files:**
- Create: `eval/tests/test_smoke.py`

- [ ] **Step 1: Install whisper.cpp and download the smoke-test models**

Run:
```bash
brew install whisper-cpp
which whisper-cli
uv run python -c "from meeting_eval.models import ensure_model as e; [e(k) for k in ('silero-vad','qwen3-asr-0.6b-int8','pyannote-seg-3.0','campplus-zh-en','whisper-silero-vad','whisper-large-v3-turbo-q5_0')]"
```
Expected: `whisper-cli` resolves to a path. The downloads finish (about 1.5 GB) and `eval/models.lock.json` now holds one sha256 per URL.

- [ ] **Step 2: Write the smoke tests**

`eval/tests/test_smoke.py`:
```python
import shutil

import pytest

from meeting_eval.audio import load_audio
from meeting_eval.engines import QwenSherpaEngine, SherpaDiarizer, WhisperCliEngine
from meeting_eval.models import model_root

QWEN = model_root("qwen3-asr-0.6b-int8")
SAMPLE = QWEN / "test_wavs" / "codeswitch.wav"  # ships inside the sherpa-onnx Qwen3-ASR archive
VAD = model_root("silero-vad")
needs_qwen = pytest.mark.skipif(not (SAMPLE.exists() and VAD.exists()), reason="models not downloaded")


@needs_qwen
def test_qwen_transcribes_sample():
    engine = QwenSherpaEngine(QWEN, VAD, 2)
    engine.load([])
    (segments,), seconds = engine.transcribe_many([SAMPLE], None)
    assert segments and segments[0].text
    assert seconds > 0


@needs_qwen
@pytest.mark.skipif(not model_root("pyannote-seg-3.0").exists() or not model_root("campplus-zh-en").exists(),
                    reason="diarization models not downloaded")
def test_diarizer_returns_turns():
    diarizer = SherpaDiarizer(model_root("pyannote-seg-3.0") / "model.onnx", model_root("campplus-zh-en"), 2)
    diarizer.load()
    turns = diarizer.diarize(load_audio(SAMPLE))
    assert turns and all(t.end > t.start for t in turns)


@needs_qwen
@pytest.mark.skipif(shutil.which("whisper-cli") is None
                    or not model_root("whisper-large-v3-turbo-q5_0").exists()
                    or not model_root("whisper-silero-vad").exists(), reason="whisper.cpp not available")
def test_whisper_cli_transcribes_sample():
    engine = WhisperCliEngine(shutil.which("whisper-cli"), model_root("whisper-large-v3-turbo-q5_0"),
                              model_root("whisper-silero-vad"), 4)
    engine.load([])
    (segments,), _ = engine.transcribe_many([SAMPLE], "en")
    assert engine.load_seconds > 0
    assert segments and segments[0].text
```

- [ ] **Step 3: Run the smoke tests**

Run: `uv run pytest tests/test_smoke.py -v`
Expected: `3 passed`.

Then check that Qwen output is not truncated on long chunks: decode the 15 s window starting at 30 s of `test_wavs/noise1-en.wav` with the engine settings and confirm stderr shows no `Result is truncated` warning:
```bash
uv run python -c "
from meeting_eval.audio import load_audio, SR
from meeting_eval.engines import QwenSherpaEngine
from meeting_eval.models import model_root
e = QwenSherpaEngine(model_root('qwen3-asr-0.6b-int8'), model_root('silero-vad'), 4); e.load([])
a = load_audio(model_root('qwen3-asr-0.6b-int8') / 'test_wavs' / 'noise1-en.wav')[30*SR:45*SR]
s = e.recognizer.create_stream(); s.accept_waveform(SR, a); e.recognizer.decode_stream(s); print(len(s.result.text.split()), 'words')"
```
Expected: about 50 words, and no `truncated` line on stderr. If it is truncated, lower `QWEN_MAX_SPEECH` to 12.0 and re-run.

If `test_whisper_cli_transcribes_sample` fails inside `load()` because whisper-cli exits non-zero on silence with VAD, change the `WhisperCliEngine.load` silence file to 1 s of low-level noise (`np.random.default_rng(0).normal(0, 1e-3, SR)`), re-run, and include that change in the commit.

- [ ] **Step 4: Commit**

```bash
git add eval/tests/test_smoke.py eval/models.lock.json eval/meeting_eval/engines.py
git commit -m "test(eval): add real-model smoke tests and pin model checksums"
```

---

### Task 15: Run the benchmark on this Mac and write the report

Disk needed: about 7 GB (models about 5.5 GB, FLEURS id/en test archives about 1 GB, AMI about 0.2 GB). Wall time on the M4: a few hours, dominated by Whisper on AMI.

- [ ] **Step 1: Prepare datasets**

Run: `uv run python -m meeting_eval.run prepare fleurs-id fleurs-en ami`
Expected: prints three set directories. `ls data/fleurs-id | wc -l` gives `201` (200 recordings plus `subset.json`; `.complete` is hidden). `ls data/ami` shows `ES2004a EN2002a IS1009a TS3003a _downloads`.

- [ ] **Step 2: Run all candidates**

Run: `EVAL_MACHINE_ID=mac-m4 uv run python -m meeting_eval.run run fleurs-id fleurs-en ami`
Expected: one `[asr]`/`[diar]` line per job. `results/mac-m4.jsonl` gets one line per job. Re-running the same command skips completed jobs. Then check for failures:
```bash
uv run python -c "import json; [print(r['candidate'], r['set'], r['error']) for r in map(json.loads, open('results/mac-m4.jsonl')) if r.get('status')=='failed']"
```
Expected: no output. For any failure: fix the cause, re-run step 2 (only failed jobs run again), and repeat until this prints nothing.

- [ ] **Step 3: Write the report**

Run: `uv run --extra report python -m meeting_eval.report`
Expected: prints the path `…/eval/results/REPORT.md`. The file has Machines, ASR accuracy, ASR speed, Diarization, cpWER, Decisions (tier `apple-silicon`) and Limitations sections.

- [ ] **Step 4: Sanity-check the numbers against published figures**

Open `results/REPORT.md` and check:
- Qwen3-ASR-1.7B and Whisper large-v3 on `fleurs-id` score about 5 to 10 % WER.
- Diarization DER on AMI is about 10 to 30 %.

A value far outside these ranges (e.g. WER > 40 %) points to a pipeline bug, such as a wrong language, audio format or empty segments. Investigate it with superpowers:systematic-debugging before trusting the report.

- [ ] **Step 5: Commit results**

```bash
git add eval/results/mac-m4.jsonl eval/results/REPORT.md
git commit -m "feat(eval): add Apple Silicon benchmark results and report"
```

---

### Task 16: Windows CPU-only run and final decision (needs the user's laptop)

This task runs on the user's Windows laptop. The steps below go to the user as instructions.

**Wall time:** Whisper large-v3 on a CPU-only laptop may run at RTF 2 to 3. That means about 3 to 4 h for the roughly 80 min of AMI audio alone, and 6 to 10 h for the full run. For a first pass, run the cheaper candidates:
`--only qwen3-0.6b-int8 qwen3-1.7b-int8 whisper-turbo-q5 seg30-campplus-zh-en-auto seg30-wespeaker-resnet34-auto`
The rest can run later (results are resumable).

- [ ] **Step 1: Windows setup**

On the Windows laptop (PowerShell):
```powershell
winget install --id=astral-sh.uv -e
git clone <repo> ; cd meeting_annotator\eval
uv sync
```
Download the CPU build of whisper.cpp 1.9.x for Windows (`whisper-bin-x64.zip`) from https://github.com/ggml-org/whisper.cpp/releases, unzip it, and set `$env:WHISPER_CLI = "C:\path\to\whisper-cli.exe"`.

- [ ] **Step 2: Run on Windows**

```powershell
uv run python -m meeting_eval.run prepare fleurs-id fleurs-en ami
$env:EVAL_MACHINE_ID = "win-cpu"; uv run python -m meeting_eval.run run fleurs-id fleurs-en ami
```
Expected: `results\win-cpu.jsonl` exists with no failed lines. Commit it and push it, or copy it back to the Mac.

- [ ] **Step 3: Regenerate the report with both machines (on the Mac)**

Run: `uv run --extra report python -m meeting_eval.report`
Expected: the Decisions section now covers both tiers, `apple-silicon` and `x86-cpu`.

- [ ] **Step 4: Record the decision in the roadmap**

Add a `## 6. Model decisions (from sub-project 0)` section to `docs/superpowers/specs/2026-09-25-rebuild-roadmap-design.md`. For each tier it lists the chosen final-pass ASR, the live ASR (or "disabled") and the diarization config, with their WER/DER/RTF copied from `eval/results/REPORT.md`. Mark it provisional until internal recordings are evaluated.

- [ ] **Step 5: Commit**

```bash
git add eval/results/ docs/superpowers/specs/2026-09-25-rebuild-roadmap-design.md
git commit -m "docs: record model decisions from evaluation harness"
```

When internal recordings arrive, put them in `eval/data/internal/<name>/` (`audio.wav`, or `mic.wav` and `system.wav`, plus `reference.json`, optional `glossary.txt` at the set level). Then run `run internal` on both machines, regenerate the report and update section 6.
