# Meeting Annotator

A desktop app that records or imports a meeting, turns it into a transcript per speaker, and writes notes from that transcript.

## Language

**Meeting**:
One recorded or imported conversation, with its audio, transcript and notes.
_Avoid_: Recording (for the whole thing)

**Recording**:
The act of capturing a meeting's audio, from Record to Stop.
_Avoid_: Capture

**Track**:
One audio source captured during a recording: the microphone or the system audio.
_Avoid_: Channel, stream

**Online meeting**:
A meeting recorded with two tracks: the microphone for the owner and the system audio for the remote participants.
_Avoid_: Dual-track meeting, remote meeting

**Final pass**:
The full transcription of a meeting's audio that produces its transcript. Running it again replaces the transcript.
_Avoid_: Job, transcription run

**Status**:
Where a meeting stands between recording and a ready transcript: recording, recovered, queued, transcribing, ready, failed or cancelled.
_Avoid_: State, phase

**Recovered**:
The status of a meeting whose recording was saved without a final pass, after a quit, a crash, or a final pass that could not be queued.
