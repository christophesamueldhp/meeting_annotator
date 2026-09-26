from meeting_eval.candidates import ASR_CANDIDATES, DIAR_CANDIDATES, applies
from meeting_eval.engines import OPENROUTER_MODELS
from meeting_eval.models import MODELS


def test_candidate_ids_unique_and_models_registered():
    ids = [c.id for c in ASR_CANDIDATES] + [c.id for c in DIAR_CANDIDATES]
    assert len(ids) == len(set(ids))
    for c in ASR_CANDIDATES:
        assert (c.model in OPENROUTER_MODELS) if c.cloud else (c.model in MODELS)
    for c in DIAR_CANDIDATES:
        assert c.segmentation in MODELS and c.embedding in MODELS


def test_cloud_candidates_only_run_on_their_sets():
    cloud = [c for c in ASR_CANDIDATES if c.cloud]
    assert cloud and all(c.engine == "openrouter" for c in cloud)
    assert all(applies(c, "fleurs-id") and not applies(c, "ami") and not applies(c, "internal") for c in cloud)


def test_internal_only_variants_skip_public_sets():
    by_id = {c.id: c for c in ASR_CANDIDATES}
    assert applies(by_id["whisper-turbo-q5"], "fleurs-id")
    assert not applies(by_id["whisper-turbo-q5-auto"], "fleurs-id")
    assert applies(by_id["whisper-turbo-q5-auto"], "internal")


def test_qwen_candidates_always_auto_language():
    assert all(c.lang_mode == "auto" for c in ASR_CANDIDATES if c.engine == "qwen")
