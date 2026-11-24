# The final pass diarizes first, then transcribes each speaker turn

The final pass splits the audio into speaker turns with the diarizer, builds clips from those turns, and sends each clip to ASR, so every clip has exactly one speaker. We decided this on 2026-09-26. The usual approach, used by WhisperX and by our own `eval/` code, transcribes long-form and then aligns words to speakers by timestamp. OpenRouter's models return no word timestamps, so alignment would work only for the local engine, and the two engines would build transcripts in different ways.

The cost is lost context across turns. The parity check put fleurs-id WER at 6.0 %, against 6.1 % for long-form Whisper, so the long-form fallback was not needed.
