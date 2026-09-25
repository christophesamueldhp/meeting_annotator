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

    totals: dict[str, float] = {}
    for t in turns:
        overlap = min(seg.end, t.end) - max(seg.start, t.start)
        if overlap > 0:
            totals[t.speaker] = totals.get(t.speaker, 0.0) + overlap
    if totals:
        return max(totals, key=totals.get)
    mid = (seg.start + seg.end) / 2
    return min(turns, key=lambda t: abs((t.start + t.end) / 2 - mid)).speaker


def assign_speakers(asr: list[AsrSegment], turns: list[Turn]) -> list[Segment]:
    """Give each ASR segment the speaker with the largest total overlap, summed over that speaker's turns."""
    return [Segment(_speaker_for(s, turns), s.start, s.end, s.text, "") for s in asr]
