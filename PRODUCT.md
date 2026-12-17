# Product

<!-- impeccable:product-schema 1 -->

## Platform

desktop (Tauri + React)

## Users

Professionals and work teams in Indonesia (product managers, engineers, consultants, and operations staff) who run frequent online and in-person meetings in Indonesian and English. During a meeting they need low-friction capture and live moment marking; afterward they review who spoke when, verify and annotate key segments, promote quotes into decisions or action items, and share clean notes.

## Product Purpose

Meeting Annotator records or imports meeting audio, separates and transcribes speech by speaker, and turns transcripts into editable notes. Teams can also import existing WebVTT and SubRip captions and review or annotate them without audio.

## Positioning

Unlike cloud meeting bots that join calls visibly and lock audio on remote servers, Meeting Annotator captures local microphone and system audio quietly on the owner's computer, runs voice detection and speaker separation locally, supports local Whisper, OpenAI, OpenRouter, or self-hosted OpenAI-compatible servers, and makes participant consent and UU PDP cross-border transfers explicit.

## Operating Context

- Desktop workspace (Tauri + React) used alongside video calls (online meetings with dual mic + system audio tracks) and in meeting rooms (in-person meetings with a shared microphone), as well as post-hoc audio file imports (WAV, MP3, M4A, AAC, MP4, FLAC, OGG).
- Review starts after recording and transcription or after importing a subtitle file. Reviewers can filter by speaker, bookmark and edit segments, reassign speakers, and turn quotes into decisions, action items, or topics.
- Share the meeting as Markdown, Word, JSON, or a single HTML file. The HTML opens offline with transcript search, speaker and highlight filters, clickable citations, and print styles.
- Save audio from a transcript segment as a WAV clip. Export open action items from one meeting or the inbox as all-day calendar events in an ICS file.
- Ask meetings answers questions about one meeting or the library using transcripts, current notes, and annotations. Citations open the source meeting and seek to its audio when available. The conversation lives in memory for the current app session.
- Bilingual content workflow: transcription supports Indonesian, English, or auto-detect; notes generate in Indonesian or English; UI chrome stays in English while the local recording owner is labelled "Saya" in online meetings.
- Notes can use a custom focus for each generation in the desktop app and CLI. Focus prioritizes supported details within the selected template. The desktop app saves the focus with the meeting's notes.

## Capabilities and Constraints

- **Preserved backend & contracts:** Existing Tauri commands, event streams (`meeting-updated`, `job-progress`, `recording-level`, `live-draft`, `recording-error`, `setup-*`, `notes-done`), local storage layout, retention notice, and UU PDP consent flow must remain intact.
- **Interactive annotation workflows:**
  - Interactive transcript review: speaker filtering, audio-synced auto-follow during playback, precision timeline scrubbing across speaker lanes, and keyboard shortcuts.
  - The speaker timeline shows talk-time share, duration, turns, longest run, and pace. Selecting a speaker in the breakdown filters the transcript.
  - Meeting annotation: bookmarking/highlighting important segments and promoting transcript quotes directly into Decisions or Action items in Notes.
  - Recording controls pause and resume both tracks together. Live markers and scratchpad timestamps use active recording time, which also sets their position in playback.
  - Meeting tags group recurring series and projects. Users can edit them during recording or review and filter the sidebar by tag.
  - Carry over adds selected open actions from other meetings to the scratchpad as a checklist. Meetings with a shared tag appear first.
  - Mini HUD keeps recording controls and audio meters above other windows. Quick tags add marks at the active recording time. Expanding or stopping restores the previous window bounds.
- **Offline processing:** Local Whisper transcribes audio without internet access once its models are installed. Loopback Ollama or LM Studio servers can generate offline notes via the CLI (`annotator transcribe --engine local` and `annotator notes --base-url`). In the desktop app, `ANNOTATOR_API_BASE_URL` routes both transcription and notes to one self-hosted OpenAI-compatible server.
- **Language:** English UI copy; Indonesian and English content/notes support; domain terminology per `GLOSSARY.md` (Meeting, Recording, Track, Online meeting, In-person meeting, Owner/"Saya", Assignee, Speaker, Segment, Transcript, Live draft, Notes, Final pass, Status, Recovered).
- **Privacy & safety:** Participant consent confirmation before recording, explicit processing provider disclosure (Local, OpenAI or OpenRouter with UU PDP cross-border notice, or Self-hosted), audio retention policy notice and per-meeting audio deletion, and developer-managed provider credentials in `.env` or environment variables.
- Speaker name suggestions use only the open meeting's transcript text. The owner decides which names to save. Suggestions create and store no voiceprints, audio embeddings, or biometric speaker profiles, in line with the project's UU PDP biometric privacy decision. [ADR 0007](docs/adr/0007-no-voiceprints.md)
- **Privacy shield for cloud notes and Ask meetings:** When enabled, the app masks detected identifiers and user-supplied terms before sending text to the remote notes server. The shield includes the notes focus. It restores the original values locally and shows how many distinct values it masked. Loopback servers bypass the shield.

## Brand Commitments

- Name: **Meeting Annotator**
- Binding user constraint: keep the redesign modern.

## Evidence on Hand

- Existing Tauri + React frontend in `app/src/` with full backend integration in `app/src-tauri/` and `core/`.
- Domain glossary in `GLOSSARY.md`, usage guide in `docs/usage.md`, and automated unit tests in `app/src/**/*.test.ts`.
- Do not fabricate external customer claims, cloud collaboration features, or backend APIs that do not exist.

## Product Principles

1. **Annotate, don't just archive:** Reviewing a meeting is an active editing and decision-extraction workflow, not passive log reading.
2. **Audio and text stay tightly coupled:** Every timestamp, speaker lane, highlight, and promoted note stays connected to the moment it happened.
3. **Local-first trust without friction:** Privacy disclosures, consent, audio retention, and provider status stay clear and honest without blocking daily work.
4. **Stay calm under live load:** Recording, queueing, transcription, and note generation happen concurrently and keep clear status without interrupting other meetings.

## Accessibility & Inclusion

- Keyboard-first review and playback controls (Space play/pause, Cmd/Ctrl+F transcript search, Enter/Shift+Enter match navigation, arrow-key timeline scrubbing, Escape dismissal).
- Respect `prefers-reduced-motion` and maintain accessible contrast, focus rings, semantic landmarks, and screen-reader labels across light and dark usage.
