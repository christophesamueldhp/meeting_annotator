from meeting_eval.parity import within


def test_within_tolerance_in_points():
    assert within(0.061, 0.068, 1.0)
    assert not within(0.061, 0.075, 1.0)
