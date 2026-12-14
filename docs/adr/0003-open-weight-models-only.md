# Only open-weight models, enforced by allowlists

The app uses open-weight models for transcription and notes so the same models can be served on a self-hosted endpoint. On 2026-09-26 we chose OpenRouter as the hosted provider alongside local transcription.

OpenRouter and self-hosted transcription use `TRANSCRIPTION_MODELS` and `ALLOWED_MODELS`. OpenRouter and remote self-hosted notes use the strict `NOTES_MODELS` allowlist. Only notes servers on loopback hosts `localhost`, `127.0.0.1`, and `::1` accept user-chosen locally installed model tags. This lets Ollama and LM Studio use their installed model IDs. Loopback requests connect directly without a proxy.

The recording consent notice describes the off-device processing, names the provider or self-hosted server, and includes the cross-border transfer disclosure for OpenRouter. OpenRouter requires an API key. Self-hosted servers can use an optional bearer token.

The desktop app keeps API keys in the operating system credential store. It has separate entries for OpenRouter and for self-hosted processing. Stored keys take precedence over `OPENROUTER_API_KEY` and `ANNOTATOR_API_KEY` for their respective providers. Settings persists the base URL and reports the source of the active key.

Settings can configure a separate notes endpoint and model. A blank notes endpoint reuses the transcription server when one is configured. Model discovery reads `/models` from the chosen server. The notes allowlist still applies when a model is used.

Saving the transcription endpoint or changing its stored key refreshes the active configuration. Running requests keep the configuration they started with. The next final pass reloads cached engines when the effective configuration has changed.
