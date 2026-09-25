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
