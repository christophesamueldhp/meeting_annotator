# Only open-weight models, enforced by allowlists

The app uses open-weight models for transcription and notes so the same models can be served on a self-hosted endpoint. On 2026-09-26 we chose OpenRouter as the hosted provider alongside local transcription.

Both OpenRouter and self-hosted requests use the same model allowlists. `TRANSCRIPTION_MODELS` and `ALLOWED_MODELS` govern transcription. `NOTES_MODELS` governs notes. Adding a model ID requires a code change.

The recording consent notice describes the off-device processing, names the provider or self-hosted server, and includes the cross-border transfer disclosure for OpenRouter. OpenRouter requires an API key. Self-hosted servers can use an optional bearer token.

The desktop app keeps API keys in the operating system credential store. It has separate entries for OpenRouter and for self-hosted processing. Stored keys take precedence over `OPENROUTER_API_KEY` and `ANNOTATOR_API_KEY` for their respective providers. Settings persists the base URL and reports the source of the active key.

Saving the endpoint or changing its stored key refreshes the active configuration. Running requests keep the configuration they started with. The next final pass reloads cached engines when the effective configuration has changed.
