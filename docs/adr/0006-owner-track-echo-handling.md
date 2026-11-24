# In an online meeting, the owner's track is cleaned for VAD but transcribed raw

In an online meeting the microphone track belongs to the owner and is never diarized; only the system track is. When no headphones are used, remote speech leaks into the microphone. The final pass removes it with acoustic echo cancellation (`sonora`, a pure-Rust port of WebRTC AEC3, Hmm transparent mode), then a text-level filter drops microphone clips whose words repeat the overlapping system text.

The cleaned microphone sets the clip boundaries, but Whisper hears the raw microphone. AEC3 also suppresses the owner while both sides speak at once and cut words from their sentences. On the scripted recording (2026-10-03) this split lowered WER from 35.7 % to 28.6 %, against 92.9 % without echo handling. AEC runs in the final pass only, not in the live draft.
