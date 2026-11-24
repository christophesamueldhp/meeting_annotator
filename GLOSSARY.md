# Meeting Annotator

A desktop app that records or imports a meeting, turns it into a transcript per speaker, and writes notes from that transcript.

## Language

**Meeting**:
One recorded or imported conversation, with its audio, transcript and notes.
_Avoid_: Recording (for the whole thing)

**Recording**:
The act of capturing a meeting's audio, from Record to Stop.

**Track**:
One audio source captured during a recording: the microphone or the system audio.
_Avoid_: Channel, stream

**Online meeting**:
A meeting recorded with two tracks: the microphone for the owner and the system audio for the remote participants.
_Avoid_: Dual-track meeting, remote meeting

**In-person meeting**:
A meeting recorded with one track, the microphone, in a room where everyone speaks into the same laptop.
_Avoid_: Single-track meeting, offline meeting

**Owner**:
The person whose laptop records the meeting. In an online meeting the microphone track is theirs and is labelled "Saya".
_Avoid_: Me, user, local speaker

**Assignee**:
The person an action item in the notes is for, named only when the transcript names them.
_Avoid_: Owner (that is the person whose laptop records)

**Speaker**:
One voice in a meeting's transcript, labelled by the final pass and renamed by hand per meeting.
_Avoid_: Participant (for a transcript label), voice

**Segment**:
One stretch of a transcript spoken by one speaker, with a start and end time.
_Avoid_: Line, utterance, turn

**Transcript**:
The per-speaker text of a meeting, made by the final pass and edited by hand.
_Avoid_: Draft (for the final text)

**Live draft**:
Provisional text shown while recording, without speaker labels. It is never saved as the transcript.
_Avoid_: Live transcript, preview

**Notes**:
The summary, decisions, action items and topics written from a meeting's transcript by a language model.
_Avoid_: Summary (for the whole), minutes

**Final pass**:
The full transcription of a meeting's audio that produces its transcript. Running it again replaces the transcript.
_Avoid_: Job, transcription run

**Status**:
Where a meeting stands between recording and a ready transcript: recording, recovered, queued, transcribing, ready, failed or cancelled.
_Avoid_: State, phase

**Recovered**:
The status of a meeting whose recording was saved without a final pass, after a quit, a crash, or a final pass that could not be queued.
