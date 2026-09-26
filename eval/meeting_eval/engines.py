import base64
import io
import json
import os
import re
import shutil
import subprocess
import tempfile
import time
from pathlib import Path

import httpx
import numpy as np
import sherpa_onnx
import soundfile as sf

from meeting_eval.align import AsrSegment
from meeting_eval.audio import SR, audio_duration, load_audio, write_wav16k
from meeting_eval.reference import Turn

WHISPER_BATCH = 50         # keeps the command line under Windows' 32k-character limit
QWEN_MAX_SPEECH = 15.0     # audio tokens + prompt + generated tokens must fit max_total_len 512
QWEN_MAX_NEW_TOKENS = 256  # the default 128 truncates fast speech in 20 s chunks
WHISPER_TIMEOUT_FACTOR = 10.0  # seconds of timeout per second of audio; CPU laptops need headroom


def _one(directory: Path, pattern: str) -> Path:
    matches = sorted(directory.glob(pattern))
    if len(matches) != 1:
        raise FileNotFoundError(f"expected exactly one {pattern} in {directory}, found {matches}")
    return matches[0]


def vad_segments(samples: np.ndarray, vad_model: Path, max_speech: float = QWEN_MAX_SPEECH):
    """Split audio into speech chunks with Silero VAD; returns [(start_seconds, samples)]."""
    cfg = sherpa_onnx.VadModelConfig()
    cfg.silero_vad.model = str(vad_model)
    cfg.silero_vad.min_silence_duration = 0.5
    cfg.silero_vad.max_speech_duration = max_speech
    cfg.sample_rate = SR
    vad = sherpa_onnx.VoiceActivityDetector(cfg, buffer_size_in_seconds=max_speech + 10)
    window = cfg.silero_vad.window_size
    chunks: list[tuple[float, np.ndarray]] = []

    def drain() -> None:
        while not vad.empty():
            chunks.append((vad.front.start / SR, np.asarray(vad.front.samples, dtype=np.float32)))
            vad.pop()

    for i in range(0, len(samples), window):
        vad.accept_waveform(samples[i:i + window])
        drain()
    vad.flush()
    drain()
    return split_long_chunks(chunks, max_speech)


def split_long_chunks(chunks: list[tuple[float, np.ndarray]], max_seconds: float):
    """Silero only splits long speech at pauses, so enforce the cap by cutting into equal parts."""
    out = []
    limit = int(max_seconds * SR)
    for start, samples in chunks:
        parts = max(1, -(-len(samples) // limit))
        for piece in np.array_split(samples, parts):
            out.append((start, piece))
            start += len(piece) / SR
    return out


_QWEN_MARKER = re.compile(r"(?:language\s+\w+\s*)?<asr_text>\s*")


def clean_qwen_text(text: str) -> str:
    """Some Qwen3-ASR exports leak their `language X<asr_text>` prompt markers into the transcript."""
    return re.sub(r"\s+", " ", _QWEN_MARKER.sub(" ", text)).strip()


class QwenSherpaEngine:
    """Qwen3-ASR via sherpa-onnx. This path has no language parameter: language is always auto-detected."""

    def __init__(self, model_dir: Path, vad_model: Path, num_threads: int):
        self.model_dir, self.vad_model, self.num_threads = model_dir, vad_model, num_threads
        self.recognizer = None
        self.load_seconds = 0.0

    def load(self, glossary: list[str]) -> None:
        t = time.perf_counter()
        self.recognizer = sherpa_onnx.OfflineRecognizer.from_qwen3_asr(
            conv_frontend=str(_one(self.model_dir, "conv_frontend*.onnx")),
            encoder=str(_one(self.model_dir, "encoder*.onnx")),
            decoder=str(_one(self.model_dir, "decoder*.onnx")),
            tokenizer=str(self.model_dir / "tokenizer"),
            num_threads=self.num_threads,
            max_new_tokens=QWEN_MAX_NEW_TOKENS,
            hotwords=",".join(glossary),
        )
        self.load_seconds = time.perf_counter() - t

    def transcribe_many(self, paths: list[Path], lang: str | None) -> tuple[list[list[AsrSegment]], float]:
        t = time.perf_counter()
        results = []
        for path in paths:
            segments = []
            for start, chunk in vad_segments(load_audio(path), self.vad_model):
                stream = self.recognizer.create_stream()
                stream.accept_waveform(SR, chunk)
                self.recognizer.decode_stream(stream)
                text = clean_qwen_text(stream.result.text)
                if text:
                    segments.append(AsrSegment(round(start, 3), round(start + len(chunk) / SR, 3), text))
            results.append(segments)
        return results, time.perf_counter() - t


def build_whisper_command(cli: str, model: Path, vad_model: Path, threads: int, lang: str | None,
                          prompt: str | None, inputs: list[tuple[Path, Path]]) -> list[str]:
    # whisper.cpp only feeds --prompt to the decoder when max-context > 0. The token estimate below
    # is a conservative over-estimate of the prompt length, so almost no rolling context carries over.
    max_context = min(224, len(prompt) // 2 + 2) if prompt else 0
    cmd = [cli, "-m", str(model), "-l", lang or "auto", "-t", str(threads), "-mc", str(max_context),
           "--vad", "-vm", str(vad_model), "-oj", "-np"]
    if prompt:
        cmd += ["--prompt", prompt, "--carry-initial-prompt"]
    for wav, out_prefix in inputs:
        cmd += ["-f", str(wav), "-of", str(out_prefix)]
    return cmd


def parse_whisper_json(text: str) -> list[AsrSegment]:
    segments = []
    for item in json.loads(text).get("transcription", []):
        t = item["text"].strip()
        if t:
            segments.append(AsrSegment(item["offsets"]["from"] / 1000, item["offsets"]["to"] / 1000, t))
    return segments


def whisper_cli() -> str:
    found = os.environ.get("WHISPER_CLI") or shutil.which("whisper-cli")
    if not found:
        raise RuntimeError("whisper-cli not found: install whisper.cpp (macOS: brew install whisper-cpp) "
                           "or set WHISPER_CLI to the binary path")
    return found


class WhisperCliEngine:
    """Whisper via the whisper.cpp CLI with its built-in Silero VAD; context carry-over is disabled
    except for a prompt-sized rolling window on glossary runs."""

    def __init__(self, cli: str, model: Path, vad_model: Path, num_threads: int):
        self.cli, self.model, self.vad_model, self.num_threads = cli, model, vad_model, num_threads
        self.prompt: str | None = None
        self.load_seconds = 0.0

    def _run(self, cmd: list[str], timeout: float) -> None:
        proc = subprocess.run(cmd, capture_output=True, text=True, encoding="utf-8", errors="replace",
                              timeout=timeout)
        if proc.returncode != 0:
            raise RuntimeError(f"whisper-cli exited {proc.returncode}: {proc.stderr[-2000:]}")

    def load(self, glossary: list[str]) -> None:
        """Every CLI call reloads the model, so load time is measured on 1 s of silence and subtracted later.

        Runs twice; the second, warm timing is kept.
        """
        self.prompt = ", ".join(glossary) or None
        with tempfile.TemporaryDirectory() as tmp:
            silence = Path(tmp) / "silence.wav"
            write_wav16k(silence, np.zeros(SR, dtype=np.float32))
            cmd = build_whisper_command(self.cli, self.model, self.vad_model, self.num_threads, "en", None,
                                        [(silence, Path(tmp) / "silence")])
            for _ in range(2):
                t = time.perf_counter()
                self._run(cmd, timeout=600)
                self.load_seconds = time.perf_counter() - t

    def transcribe_many(self, paths: list[Path], lang: str | None) -> tuple[list[list[AsrSegment]], float]:
        results: list[list[AsrSegment]] = []
        process = 0.0
        with tempfile.TemporaryDirectory() as tmp:
            for b in range(0, len(paths), WHISPER_BATCH):
                batch = paths[b:b + WHISPER_BATCH]
                inputs = [(p, Path(tmp) / str(b + i)) for i, p in enumerate(batch)]
                audio_sec = sum(audio_duration(p) for p in batch)
                cmd = build_whisper_command(self.cli, self.model, self.vad_model, self.num_threads, lang,
                                            self.prompt, inputs)
                factor = float(os.environ.get("EVAL_WHISPER_TIMEOUT_FACTOR") or WHISPER_TIMEOUT_FACTOR)
                t = time.perf_counter()
                self._run(cmd, timeout=max(600.0, factor * audio_sec))
                process += max(0.0, time.perf_counter() - t - self.load_seconds)
                for _, prefix in inputs:
                    out = prefix.with_name(prefix.name + ".json")
                    results.append(parse_whisper_json(out.read_text(encoding="utf-8", errors="replace")))
        return results, process


class SherpaDiarizer:
    """pyannote segmentation + speaker embeddings + clustering via sherpa-onnx."""

    def __init__(self, seg_model: Path, emb_model: Path, num_threads: int, threshold: float = 0.5):
        self.seg_model, self.emb_model = seg_model, emb_model
        self.num_threads, self.threshold = num_threads, threshold
        self.load_seconds = 0.0
        self._instances: dict[int, object] = {}  # built once per speaker count, so RTF excludes model load

    def _build(self, num_speakers: int):
        cfg = sherpa_onnx.OfflineSpeakerDiarizationConfig(
            segmentation=sherpa_onnx.OfflineSpeakerSegmentationModelConfig(
                pyannote=sherpa_onnx.OfflineSpeakerSegmentationPyannoteModelConfig(model=str(self.seg_model)),
                num_threads=self.num_threads,
            ),
            embedding=sherpa_onnx.SpeakerEmbeddingExtractorConfig(model=str(self.emb_model),
                                                                  num_threads=self.num_threads),
            clustering=sherpa_onnx.FastClusteringConfig(num_clusters=num_speakers, threshold=self.threshold),
            min_duration_on=0.3,
            min_duration_off=0.5,
        )
        if not cfg.validate():
            raise RuntimeError("invalid diarization config (missing model files?)")
        return sherpa_onnx.OfflineSpeakerDiarization(cfg)

    def instance(self, num_speakers: int = -1):
        if num_speakers not in self._instances:
            self._instances[num_speakers] = self._build(num_speakers)
        return self._instances[num_speakers]

    def load(self) -> None:
        t = time.perf_counter()
        self.instance(-1)
        self.load_seconds = time.perf_counter() - t

    def diarize(self, samples: np.ndarray, num_speakers: int = -1) -> list[Turn]:
        result = self.instance(num_speakers).process(samples).sort_by_start_time()
        return [Turn(f"spk{r.speaker}", round(r.start, 3), round(r.end, 3)) for r in result]


OPENROUTER_URL = "https://openrouter.ai/api/v1/chat/completions"
OPENROUTER_MAX_CHUNK = 30.0
OPENROUTER_WHOLE_MAX = 29.6  # Rust caps padded clips at 30 s; below this, send the whole recording as one request
OPENROUTER_ATTEMPTS = 4
OPENROUTER_MAX_RETRY_AFTER = 30.0
# Open-weight, audio-capable models on OpenRouter (checked 2026-09-26), matching the Rust
# core's allowlist (core/annotator-core/src/asr/openrouter.rs). Changing this list is a code change.
OPENROUTER_MODELS = (
    "xiaomi/mimo-v2.5",
    "mistralai/voxtral-small-24b-2507",
    # No paid endpoint as of 2026-09-26 (HTTP 404); kept on the allowlist but not the default.
    "nvidia/nemotron-3-nano-omni-30b-a3b-reasoning",
)


def openrouter_instruction(lang: str | None, glossary: list[str]) -> str:
    """Same instruction as the Rust core (core/annotator-core/src/asr/openrouter.rs)."""
    language = "English" if lang == "en" else "mostly Indonesian, sometimes English"
    text = (f"Transcribe this audio verbatim in the language spoken ({language}). "
            "Do not translate or summarize. Output only the transcript.")
    if glossary:
        text += f" Names and terms that may occur: {', '.join(glossary)}."
    return text


def openrouter_request(model: str, prompt: str, wav: bytes) -> dict:
    # Reasoning models (e.g. MiMo) otherwise return the transcript in `reasoning` with null `content`.
    return {"model": model, "temperature": 0, "reasoning": {"enabled": False}, "messages": [{"role": "user", "content": [
        {"type": "text", "text": prompt},
        {"type": "input_audio", "input_audio": {"data": base64.b64encode(wav).decode(), "format": "wav"}},
    ]}]}


def clean_openrouter_text(text: str) -> str:
    """Strip a leading <think>...</think> block (reasoning models), then a label/quote wrapper."""
    t = text.strip()
    if t.startswith("<think>"):
        end = t.find("</think>")
        if end != -1:
            t = t[end + len("</think>"):].lstrip()
    for label in ("Transcript:", "Transcription:", "Transkrip:"):
        if t.startswith(label):
            t = t[len(label):].lstrip()
    return t.strip('"“”').strip()


def _openrouter_retry_after(response: httpx.Response) -> float | None:
    """Integer Retry-After (seconds) on 429/503, capped so a bad header can't stall us for long."""
    if response.status_code not in (429, 503):
        return None
    try:
        secs = int(response.headers["retry-after"])
    except (KeyError, ValueError):
        return None
    return min(float(secs), OPENROUTER_MAX_RETRY_AFTER) if secs >= 0 else None


def _wav_bytes(samples: np.ndarray) -> bytes:
    buf = io.BytesIO()
    sf.write(buf, samples, SR, format="WAV", subtype="PCM_16")
    return buf.getvalue()


class OpenRouterEngine:
    """Open-weight audio models on OpenRouter; recordings up to 29.6 s are sent whole, longer audio
    is VAD-split into chunks of at most 30 s.

    Mirrors the Rust core's retry behavior: retries on 429/408/5xx/transport errors and on a 2xx
    whose JSON has an `error` object or fails to decode; no retry on other 4xx.
    """

    def __init__(self, model: str, vad_model: Path, api_key: str, client: httpx.Client | None = None,
                 backoff: float = 2.0):
        if model not in OPENROUTER_MODELS:
            raise ValueError(f"model '{model}' is not on the open-weight allowlist: {OPENROUTER_MODELS}")
        self.model, self.vad_model, self.api_key = model, vad_model, api_key
        self.client = client or httpx.Client(timeout=60.0)
        self.backoff = backoff
        self.glossary: list[str] = []
        self.load_seconds = 0.0

    def load(self, glossary: list[str]) -> None:
        self.glossary = glossary

    def request_text(self, wav: bytes, lang: str | None) -> str:
        body = openrouter_request(self.model, openrouter_instruction(lang, self.glossary), wav)
        last = ""
        wait = None
        for attempt in range(OPENROUTER_ATTEMPTS):
            if attempt:
                time.sleep(wait if wait is not None else self.backoff * 2 ** (attempt - 1))
            wait = None
            try:
                r = self.client.post(OPENROUTER_URL, json=body, headers={
                    "Authorization": f"Bearer {self.api_key}", "X-Title": "meeting-annotator-eval"})
            except httpx.TransportError as e:
                last = str(e)
                continue
            wait = _openrouter_retry_after(r)
            if r.is_success:
                try:
                    data = r.json()
                except ValueError as e:
                    last = f"undecodable response: {e}"
                    continue
                if isinstance(data, dict) and data.get("error") is not None:
                    err = data["error"]
                    message = err.get("message", "unknown error") if isinstance(err, dict) else str(err)
                    last = f"200 with error body: {message}"
                    continue
                content = data["choices"][0]["message"]["content"]
                if not isinstance(content, str):
                    raise RuntimeError(f"response without text: {data}")
                return clean_openrouter_text(content)
            last = f"HTTP {r.status_code}: {r.text[:300]}"
            if r.status_code == 429 or r.status_code == 408 or r.status_code >= 500:
                continue
            raise RuntimeError(last)
        raise RuntimeError(f"OpenRouter gave up after {OPENROUTER_ATTEMPTS} attempts: {last}")

    def transcribe_many(self, paths: list[Path], lang: str | None) -> tuple[list[list[AsrSegment]], float]:
        t = time.perf_counter()
        results = []
        for path in paths:
            samples = load_audio(path)
            duration = len(samples) / SR
            segments = []
            if duration <= OPENROUTER_WHOLE_MAX:
                text = self.request_text(_wav_bytes(samples), lang)
                if text:
                    segments.append(AsrSegment(0.0, round(duration, 3), text))
            else:
                for start, chunk in vad_segments(samples, self.vad_model, max_speech=OPENROUTER_MAX_CHUNK):
                    text = self.request_text(_wav_bytes(chunk), lang)
                    if text:
                        segments.append(AsrSegment(round(start, 3), round(start + len(chunk) / SR, 3), text))
            results.append(segments)
        return results, time.perf_counter() - t
