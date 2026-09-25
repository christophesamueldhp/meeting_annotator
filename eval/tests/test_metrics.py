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


def test_normalize_drops_apostrophes_without_splitting_words():
    assert normalize_text("Ma'ruf bilang don’t stop") == "maruf bilang dont stop"
    assert word_errors("don't stop", "dont stop").errors == 0
