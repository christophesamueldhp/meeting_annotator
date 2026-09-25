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
