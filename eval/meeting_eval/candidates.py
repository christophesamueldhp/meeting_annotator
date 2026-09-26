from dataclasses import dataclass


@dataclass(frozen=True)
class AsrCandidate:
    id: str
    engine: str                 # "qwen" | "whisper" | "openrouter"
    model: str                  # key in models.MODELS, or an OpenRouter model id when cloud=True
    lang_mode: str = "forced"   # "forced" = recording language (mix → id); "auto" = detect
    use_glossary: bool = False
    internal_only: bool = False
    cloud: bool = False
    only_sets: tuple[str, ...] = ()


@dataclass(frozen=True)
class DiarCandidate:
    id: str
    embedding: str              # key in models.MODELS
    speaker_count: str          # "auto" (threshold clustering) | "oracle" (true count given)
    segmentation: str = "pyannote-seg-3.0"
    threshold: float = 0.5


CLOUD_SETS = ("fleurs-id", "fleurs-en")  # public sets only: private meeting recordings must not leave the device

ASR_CANDIDATES = [
    AsrCandidate("qwen3-0.6b-int8", "qwen", "qwen3-asr-0.6b-int8", lang_mode="auto"),
    AsrCandidate("qwen3-1.7b-int8", "qwen", "qwen3-asr-1.7b-int8", lang_mode="auto"),
    AsrCandidate("whisper-turbo-q5", "whisper", "whisper-large-v3-turbo-q5_0"),
    AsrCandidate("whisper-turbo-q8", "whisper", "whisper-large-v3-turbo-q8_0"),
    AsrCandidate("whisper-large-v3-q5", "whisper", "whisper-large-v3-q5_0"),
    AsrCandidate("whisper-turbo-q5-auto", "whisper", "whisper-large-v3-turbo-q5_0",
                 lang_mode="auto", internal_only=True),
    AsrCandidate("whisper-turbo-q5-glossary", "whisper", "whisper-large-v3-turbo-q5_0",
                 use_glossary=True, internal_only=True),
    AsrCandidate("qwen3-1.7b-int8-glossary", "qwen", "qwen3-asr-1.7b-int8",
                 lang_mode="auto", use_glossary=True, internal_only=True),
    AsrCandidate("openrouter-nemotron-omni", "openrouter", "nvidia/nemotron-3-nano-omni-30b-a3b-reasoning",
                 cloud=True, only_sets=CLOUD_SETS),
    AsrCandidate("openrouter-voxtral-small", "openrouter", "mistralai/voxtral-small-24b-2507",
                 cloud=True, only_sets=CLOUD_SETS),
    AsrCandidate("openrouter-mimo-v2.5", "openrouter", "xiaomi/mimo-v2.5", cloud=True, only_sets=CLOUD_SETS),
]

DIAR_CANDIDATES = [
    DiarCandidate(f"seg30-{emb}-{count}", emb, count)
    for emb in ("campplus-zh-en", "wespeaker-resnet34")
    for count in ("auto", "oracle")
] + [
    # threshold 0.5 (sherpa-onnx's example default) over-splits AMI into 60-230 speakers
    DiarCandidate(f"seg30-campplus-zh-en-auto-t{t}", "campplus-zh-en", "auto", threshold=t)
    for t in (0.7, 0.8, 0.9, 0.93, 0.95, 0.97)
]

DIAR_SETS = ("ami", "internal")


def applies(candidate: AsrCandidate, set_name: str) -> bool:
    if candidate.only_sets and set_name not in candidate.only_sets:
        return False
    return not candidate.internal_only or set_name == "internal"
