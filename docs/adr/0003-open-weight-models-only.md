# Only open-weight models, enforced by allowlists

Every model the app calls, for ASR or for notes, must be open-weight, so any workload can move from OpenRouter to self-hosted serving later. The allowlists in code reject any other model ID, and a model is added only by a code change. They are `TRANSCRIPTION_MODELS` and `ALLOWED_MODELS` for ASR and `NOTES_MODELS` for notes. We decided this on 2026-09-26, when OpenRouter was approved as the one Model-as-a-Service option next to fully local processing.

Sending audio or transcripts to OpenRouter moves personal data off the device, which UU PDP treats as a cross-border transfer. It needs a configured API key and must be disclosed in the consent notice.
