import re
import unicodedata
from dataclasses import dataclass

_APOSTROPHES = re.compile(r"['’ʼ`]")
_PUNCT = re.compile(r"[^\w\s-]")
_LOOSE_DASH = re.compile(r"(?<!\w)-|-(?!\w)")
_SPACES = re.compile(r"\s+")


def normalize_text(text: str) -> str:
    """Lowercase and drop punctuation, keeping word-internal hyphens (Indonesian reduplication).

    Apostrophes are deleted rather than turned into spaces, so "don't"/"dont" and "Ma'ruf"/"Maruf" match.
    """
    if not text:
        return ""
    text = unicodedata.normalize("NFKC", text).lower()
    text = _APOSTROPHES.sub("", text)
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
