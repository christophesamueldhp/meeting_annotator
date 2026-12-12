# Whisper for speech recognition

The desktop app uses Whisper large-v3 for the API final pass and large-v3-turbo for the API live draft. It uses a configured OpenAI-compatible server first. With the default endpoint, an `OPENROUTER_API_KEY` selects OpenRouter. Without that key at the default endpoint, the app uses local whisper.cpp. The CLI defaults to local Whisper unless an API base URL or `--engine openrouter` selects a server.

The local final pass uses large-v3 on Apple Silicon and large-v3-turbo elsewhere. If the local live draft is enabled, it tries the verified live model, then the verified final pass model. The default language is Indonesian (`id`). Desktop Settings and CLI `--lang` also support English and automatic detection.

In the [model evaluation](../../eval/results/REPORT.md), Whisper had an Indonesian CER of 2.0% and the Qwen3-ASR sherpa-onnx exports had 6.5% to 7.1%. The community 1.7B export leaked prompt markers and sometimes chose Malay. Whisper also beat the open-weight audio chat models on OpenRouter. MiMo-v2.5 scored a FLEURS Indonesian WER of 7.2% and Voxtral-small scored 31%. Parakeet, Canary, SenseVoice, Moonshine, and Kyutai did not support Indonesian in the evaluation. Automatic detection sometimes chose Malay and did not lower code-switched WER on the scripted echo recording. Indonesian remains the default.

Which transcription endpoint ships to employees is still open. Reopen the model decision if another open-weight model beats Whisper on Indonesian in `eval/`.
