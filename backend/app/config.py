import os
from pathlib import Path
from dotenv import load_dotenv

# Load .env file from root or backend directory
root_env = Path(__file__).resolve().parent.parent.parent / ".env"
backend_env = Path(__file__).resolve().parent.parent / ".env"

def _reload_env():
    if root_env.exists():
        load_dotenv(dotenv_path=root_env, override=True)
    if backend_env.exists():
        load_dotenv(dotenv_path=backend_env, override=True)

_reload_env()

class Settings:
    PROJECT_NAME: str = "Live Meeting Annotator"
    VERSION: str = "1.0.0"
    
    # Audio Specs
    SAMPLE_RATE: int = 16000  # 16 kHz
    CHANNELS: int = 1         # Mono PCM
    SAMPLE_WIDTH: int = 2     # 16-bit (2 bytes)

    def __init__(self):
        self._deepgram_override = None
        self._gemini_override = None
        self._mode_override = None
        self._lang_override = None

    @property
    def DEEPGRAM_API_KEY(self) -> str:
        if self._deepgram_override is not None:
            return self._deepgram_override
        _reload_env()
        return os.getenv("DEEPGRAM_API_KEY", "")

    @DEEPGRAM_API_KEY.setter
    def DEEPGRAM_API_KEY(self, val: str):
        self._deepgram_override = val

    @property
    def MODEL_MODE(self) -> str:
        if self._mode_override is not None:
            return self._mode_override
        _reload_env()
        return os.getenv("MODEL_MODE", "cloud")

    @MODEL_MODE.setter
    def MODEL_MODE(self, val: str):
        self._mode_override = val

    @property
    def PRIMARY_LANGUAGE(self) -> str:
        if self._lang_override is not None:
            return self._lang_override
        _reload_env()
        return os.getenv("PRIMARY_LANGUAGE", "id")

    @PRIMARY_LANGUAGE.setter
    def PRIMARY_LANGUAGE(self, val: str):
        self._lang_override = val

    @property
    def WHISPER_MODEL_SIZE(self) -> str:
        _reload_env()
        return os.getenv("WHISPER_MODEL_SIZE", "base")

    @property
    def WHISPER_COMPUTE_TYPE(self) -> str:
        _reload_env()
        return os.getenv("WHISPER_COMPUTE_TYPE", "float32")

settings = Settings()
