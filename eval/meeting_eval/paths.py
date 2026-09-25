from pathlib import Path

EVAL_ROOT = Path(__file__).resolve().parent.parent
DATA_DIR = EVAL_ROOT / "data"
MODELS_DIR = EVAL_ROOT / "models"
RESULTS_DIR = EVAL_ROOT / "results"
MODELS_LOCK = EVAL_ROOT / "models.lock.json"
