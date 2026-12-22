# Each meeting is a folder of JSON and audio files, with no database

The library stores one folder per meeting, named by its creation time in Unix milliseconds, holding `meta.json`, the transcript, the notes and the audio files. There is no SQLite or other database. We decided this on 2026-09-27 for the first desktop app, and the roadmap allows SQLite only if search across meetings needs it.

Two rules depend on the layout. Deleting a meeting removes its folder and everything derived from it, which UU PDP's deletion rule requires. Every JSON write goes to a temporary file in the same folder and is renamed over the target, so a crash never leaves half-written JSON.

The library caches the 48-bucket speaker strip in `meta.json` whenever it saves a transcript. It clears a changed strip before replacing the transcript so an interrupted save leaves a missing cache. The app fills missing strips for ready meetings by reading their transcripts. `transcript.json` is written as compact JSON for smaller files and faster parsing, and the backend keeps file-stamp-validated (`mtime` + size) in-memory caches for library listings, search projections, action inbox items, Q&A lookups, retention checks, and settings so cross-meeting queries avoid re-parsing unchanged files while keeping folders as the single source of truth.

Before recording, the app asks the owner to confirm participant consent and shows where processing takes place. With OpenAI, OpenRouter, or a self-hosted server configured, the app sends audio clips for transcription. If the owner generates notes, the app sends the transcript, scratchpad, live markers and bookmarks to the provider. In local mode, transcription runs on the computer. Confirmed recordings store the time in `meta.json` as `consent_confirmed_at` in Unix seconds.

Markdown, JSON, Word, Interactive HTML, Action items (`.ics`), and segment WAV clip exports are written and synced in the destination folder before replacing the selected file. Settings opens the app's log folder. The app rotates its diagnostic log at 2 MiB and keeps up to three previous logs.

Stopping a recording or quitting cancels its live draft. Notes generation and model setup have cancel controls. Model downloads keep partial files so they can resume.

`settings.json` is written atomically with owner-only (`0600`) permissions on Unix. It stores `retention`, `retention_notice_answered`, `asr_lang`, `mic_device`, `system_device`, `redact_pii_for_cloud`, `redaction_terms`, `local_live_draft`, `automatic_notes`, and optional provider settings (`asr_provider`, `asr_model`, `notes_provider`, `notes_model`, `custom_base_url`, `openai_api_key`, `openrouter_api_key`, `custom_api_key`). Earlier `glossary` and `api_base_url` fields were removed; legacy files containing them still load cleanly. Recording uses the system default if a preferred device is unavailable. Each live draft reads the transcription settings when recording starts. Each final pass reads them when it runs.
