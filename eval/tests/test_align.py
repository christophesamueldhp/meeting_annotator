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


def test_overlap_is_summed_per_speaker_across_turns():
    turns = [Turn("spk0", 0.0, 1.0), Turn("spk0", 1.0, 2.0), Turn("spk1", 1.5, 3.0)]
    assert assign_speakers([AsrSegment(0.0, 3.0, "panjang")], turns)[0].speaker == "spk0"
