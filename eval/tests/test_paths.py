from meeting_eval.paths import DATA_DIR, EVAL_ROOT, MODELS_DIR


def test_paths_live_under_eval_root():
    assert EVAL_ROOT.name == "eval"
    assert DATA_DIR.parent == EVAL_ROOT
    assert MODELS_DIR.parent == EVAL_ROOT
