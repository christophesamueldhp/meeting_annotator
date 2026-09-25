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
