# Flexible provider and model configuration (amended from initial allowlist)

On 2026-09-26 we initially restricted remote transcription and notes to open-weight models on OpenRouter alongside local Whisper so the same models could run on a self-hosted endpoint. We later added OpenAI alongside OpenRouter, local Whisper, and self-hosted OpenAI-compatible servers.

## Current behavior

The original remote model allowlists have been lifted so users can supply any non-empty model ID supported by OpenAI, OpenRouter, or a custom OpenAI-compatible endpoint (such as Ollama, LM Studio, Groq, or vLLM). Loopback requests (`localhost`, `127.0.0.1`, `::1`) connect directly without a proxy, and non-loopback endpoints require HTTPS.

Desktop **Settings** exposes live configuration for transcription and notes providers, model overrides, custom base URLs, and per-provider API keys (stored locally in `settings.json` with `0600` permissions on Unix and redacted from `Debug` output). Environment variables (`ANNOTATOR_PROVIDER`, `ANNOTATOR_API_BASE_URL`, `OPENAI_API_KEY`, `OPENROUTER_API_KEY`, `ANNOTATOR_API_KEY`, `ANNOTATOR_ASR_MODEL`, `ANNOTATOR_NOTES_MODEL`) remain supported as fallback defaults and for CLI workflows.

The recording consent notice describes off-device processing, names the configured processing destination (cloud service or self-hosted server host), and includes the UU PDP cross-border transfer disclosure when a cloud provider is active.
