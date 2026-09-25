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
