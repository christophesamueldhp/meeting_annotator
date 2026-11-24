# ASR is Whisper, through OpenRouter until a self-hosted server exists

The final pass uses Whisper large-v3 and the live draft Whisper large-v3-turbo. In the app both go through OpenRouter's transcription endpoint whenever `OPENROUTER_API_KEY` is set, and local whisper.cpp is the fallback and the CLI default. The language is forced to `id`.

We chose Whisper on measured numbers (`eval/results/REPORT.md`). On Indonesian it beat the Qwen3-ASR sherpa-onnx exports (CER 2.0 % against 6.5 to 7.1 %), and the community 1.7B export leaked prompt markers and mis-detected Malay. It also beat the open-weight audio chat models on OpenRouter (MiMo-v2.5 fleurs-id WER 7.2 %, Voxtral-small 31 %). Parakeet, Canary, SenseVoice, Moonshine and Kyutai do not support Indonesian at all. Auto language detection flips to Malay and, on the scripted echo recording, never lowered the code-switched WER, so `id` stays forced.

OpenRouter is for the developer phase. Which ASR path ships to employees is still open. Reopen this when the self-hosted server exists or a new open-weight model beats Whisper on Indonesian in `eval/`.
