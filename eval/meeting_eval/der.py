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
