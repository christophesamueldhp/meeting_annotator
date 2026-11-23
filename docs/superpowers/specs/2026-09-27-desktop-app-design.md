# Sub-project 2a: Desktop app (record, transcribe, edit, export)

**Date:** 2026-09-27
**Status:** Implemented (sub-project 2a)
**Roadmap:** `2026-09-25-rebuild-roadmap-design.md` (§4 architecture, §5 sub-projects)
**Builds on:** `2026-09-26-core-pipeline-design.md` (`annotator-core` library)

## 1. Purpose

A macOS desktop app for non-technical staff. It records a meeting from the microphone, or imports an audio file, runs the final pass locally, and lets the user review, correct and export the per-speaker transcript. This is the first usable vertical slice of the app. Sub-project 2b adds system audio (dual track) and the live draft on top of it.

## 2. Scope

In scope:
- Tauri 2 app, macOS (Apple Silicon first), English UI.
- **First-run model setup:** in-app download of the default models with progress and resume.
- **Recording:** default microphone only, crash-safe WAV on disk, visible recording indicator.
- **Import:** an audio file in any format the core decoder supports (wav, mp3, m4a/aac, flac, ogg).
- **Final pass:** starts automatically on Stop or import. Runs in the background with progress and can be cancelled. Speaker count is auto by default, with an optional number.
- **Meeting library:** a folder per meeting and a sidebar list.
- **Transcript editing:**
  - rename speakers
  - move a segment to another speaker, or to a new one
  - edit segment text
  - play the audio from a segment's timestamp
- **Export:** Markdown, JSON, DOCX.

Out of scope:
- **Sub-project 2b:** system-audio capture, dual-track "Saya" labelling, live draft.
- **Sub-project 3:** LLM notes, retention and consent settings, signing and notarization, auto-update, bundling models in the installer.
- **Later:**
  - Windows
  - a self-hosted inference server as the app's ASR engine, replacing OpenRouter (§3)
  - microphone device selection (the app uses the macOS default input and shows its name)
  - a language picker (the app uses the core default, `id`)
  - search across meetings

## 3. Decisions (confirmed with the user)

| Topic | Decision |
|---|---|
| Split | Sub-project 2 is split into 2a (this spec) and 2b (system audio, dual track, live draft) |
| Layout | Sidebar (Record, Import, meeting list) plus a detail pane (layout A) |
| UI language | English; all UI strings in one module |
| Engine | OpenRouter (default open-weight model) when `OPENROUTER_API_KEY` is set, read from the environment or `.env` found from the working directory (developer phase until the self-hosted server exists); local Whisper (`config::default_final_model()`) otherwise, in-process via `annotator-core`. VAD and diarization always run locally |
| Privacy | With OpenRouter the meeting audio leaves the device |
| Storage | One folder per meeting with JSON files; no database |
| Editing | Rename speaker, move segment, edit text, play from timestamp |
| Final pass | Automatic on Stop or import; cancellable; "Transcribe again" re-runs it |
| Models | Downloaded in-app on first launch: VAD and diarization (about 35 MB), plus Whisper (about 1.1 GB) only when OpenRouter is not used |
| Export | Markdown, JSON, DOCX |
| New dependencies (approved) | Rust: `tauri` 2, `tauri-plugin-dialog`, `cpal`, `hound`, `docx-rs`, `dotenvy`. Frontend: React, TypeScript, Vite, `@tauri-apps/api`, `@tauri-apps/plugin-dialog`, `@tauri-apps/cli` |

## 4. Architecture

### 4.1 Repository layout

The Cargo workspace moves from `core/` to the repository root, because Cargo requires members to live under the workspace root. The app then shares one `Cargo.lock` and one `target/` with the core, so whisper.cpp and sherpa-onnx compile once.

```
Cargo.toml            workspace: core/annotator-core, core/annotator-cli, app/src-tauri
Cargo.lock            (moved from core/)
core/annotator-core/  unchanged, except the download progress callback (§4.4)
core/annotator-cli/   unchanged
app/
  package.json        React + Vite + TypeScript, Tauri CLI
  src/                UI
  src-tauri/          crate `annotator-app`
```

Paths that change with the move: the release CLI is built at `target/release/annotator`, so the `parity.py` usage line changes and `.gitignore` covers `/target`.

### 4.2 Rust modules (`app/src-tauri/src/`)

Each module has one job. Everything except `commands.rs` is testable without a window.

| Module | Responsibility |
|---|---|
| `library.rs` | Meeting folders: create, list, load, save and delete. Atomic JSON writes. Applies speaker names. |
| `recorder.rs` | A `cpal` input stream feeds a writer thread that downmixes to mono, resamples to 16 kHz with a new chunked `annotator_core::audio::StreamResampler` (its output equals the one-shot `resample`), writes 16-bit PCM WAV with `hound`, and flushes every second. Emits the mic level about 10 times a second. Also provides `recover(path)`, which repairs the WAV header of a truncated recording. |
| `jobs.rs` | One worker thread with a FIFO queue of final-pass jobs. Loads the Whisper engine, diarizer and VAD once, on first use, and keeps them. Runs `pipeline::run` with a `CancelToken` per job, forwards `pipeline::Event`s, and saves the transcript. |
| `setup.rs` | Lists the required models that are missing or unverified, and downloads them with progress through `ModelStore`. |
| `export.rs` | Markdown and JSON via `Transcript::to_markdown` and `Transcript::to_json`, after applying speaker names. DOCX via `docx-rs`. |
| `commands.rs` | Thin Tauri command and event layer over the modules above. |

### 4.3 Meeting storage

Root: `<data_dir>/meeting-annotator/meetings/` (on macOS, `~/Library/Application Support/meeting-annotator/meetings/`), next to the existing `models/` directory. One folder per meeting, named by its id. The id is the creation time in Unix milliseconds, so ids sort by time and no UUID dependency is needed.

```
meetings/1790446534123/
  meta.json
  audio.wav            recorded meetings; imported files keep their extension (audio.m4a, …)
  transcript.json      core schema (`Transcript`, version 1); absent until the first final pass succeeds
```

`meta.json`:

```json
{
  "version": 1,
  "id": "1790446534123",
  "title": "Meeting 27 Sep 14:02",
  "created_at": 1790446534,
  "duration_s": 2520.4,
  "source": "recorded",
  "original_name": null,
  "audio_file": "audio.wav",
  "status": "ready",
  "error": null,
  "num_speakers": null,
  "speaker_names": { "spk0": "Budi" }
}
```

- The frontend formats `title` in the local time zone when creating a recording. An import uses the file name without its extension. `original_name` is set for imports.
- `status` is one of `recording`, `recovered`, `queued`, `transcribing`, `ready`, `failed`, `cancelled`. `error` holds the message when `status` is `failed`.
- `speaker_names` maps the pipeline's labels (`spk0`, `spk1`, …) to display names. A label without a name is shown as "Speaker N" (`spk0` becomes "Speaker 1"). Renaming never changes `transcript.json`, so the original labels survive.
- Moving a segment and editing its text change `transcript.json` directly. A new speaker gets the next free label (`spkN`).
- Every write goes to a temporary file in the same folder and is then renamed over the target, so a crash never leaves half-written JSON.
- Deleting a meeting removes its whole folder, including derived data.

### 4.4 Core change: download progress

`ModelStore` gains `ensure_with_progress`, which calls back with `(downloaded_bytes, total_bytes)` while it streams a file, including when a download resumes from its `.part` file. The existing `ensure` keeps its behaviour for the CLI, and `is_ready` checks a model without downloading it. This closes the sub-project 1 follow-up "model download progress callback".

### 4.5 Commands and events

Commands, called from the UI:

| Command | Effect |
|---|---|
| `setup_status()` | Lists the missing required models; sizes appear in the download progress |
| `download_models()` | Downloads them. Emits `setup-progress`, then either `setup-done` or `setup-error` |
| `list_meetings()` | All `meta.json`, newest first |
| `get_meeting(id)` | Meta, transcript (if any) and the absolute audio path |
| `start_recording(title)` | Creates the meeting and starts capture. Emits `recording-level` |
| `stop_recording(num_speakers)` | Finalizes the WAV and queues the final pass with the speaker count chosen while recording |
| `import_audio(path)` | Copies the file into a new meeting and queues the final pass |
| `transcribe(id, num_speakers)` | Re-queues the final pass. The UI confirms first when a transcript exists, because edits are replaced |
| `cancel_job(id)` | Cancels a queued or running job and sets status `cancelled` |
| `rename_meeting(id, title)` | Changes the meeting title |
| `rename_speaker(id, label, name)` | Sets a display name in `speaker_names` |
| `move_segment(id, index, label)` | Assigns a segment to another speaker |
| `edit_segment_text(id, index, text)` | Replaces a segment's text |
| `delete_meeting(id)` | Deletes the meeting folder. The UI confirms first |
| `export_meeting(id, format, path)` | Writes the export. The save path comes from the dialog plugin in the UI |
| `open_mic_settings()` | Opens the microphone privacy pane in System Settings |

Events, pushed to the UI:
- `meeting-updated(meta)` on every status change
- `job-progress(id, stage, done, total)`
- `recording-level(rms)`
- `recording-error(message)`
- `setup-progress(file, done, total)`

Only one recording can run at a time. Final-pass jobs run one at a time in the queue, and a new recording can start while a job runs.

Audio playback uses Tauri's asset protocol (`convertFileSrc`), with its scope limited to the meetings directory.

### 4.6 UI (`app/src/`)

React and TypeScript. The mockups are in the brainstorming artifact (Screens for layout A).
- **Setup screen.** Full window, shown only while required models are missing. It shows per-file progress and a Retry button that resumes the download.
- **Sidebar.** Record button, Import button and the meeting list, newest first, with a status pill (REC, Queued, a percentage, Failed).
- **Recording pane.**
  - elapsed time
  - mic level meter
  - input device name
  - a Speakers selector (Auto, 2 to 10)
  - a Stop button
  - the notice "Let everyone in the meeting know it is being recorded."
  
  The window title and the sidebar show a red recording indicator.
- **Transcribing pane.** The current stage (decode, find speakers, transcribe) with a clips done/total bar, and a Cancel button.
- **Transcript pane.**
  - title, and a speaker chip row (click a chip to rename that speaker)
  - segments: timestamp (click to play), speaker name (click to move the segment) and text (click to edit, saved on blur)
  - an Export menu (Markdown, Word, JSON)
  - a ⋯ menu with Rename meeting, Transcribe again and Delete; the last two confirm inside the app
- **Failed, cancelled and recovered states** show the message and a Transcribe button.
- **Strings.** All user-facing text lives in `strings.ts`.

## 5. Error handling

The rule is that recorded audio is never lost.

| Case | Behaviour |
|---|---|
| Microphone permission denied | Message plus a button that opens the Microphone pane under Privacy & Security in System Settings. `NSMicrophoneUsageDescription` is set in the app's Info.plist. A recording that caught only exact zeros on the mic and kept no system audio is deleted at Stop (added 2026-10-03) |
| No input device | Record shows an error; nothing is created |
| Device disconnected or write error while recording | Recording stops and the audio written so far is kept. The meeting is queued for transcription with a warning |
| App crash or force-quit while recording | On the next launch, meetings in `recording` get their WAV header repaired and become `recovered` |
| App crash while transcribing | On the next launch, `queued` and `transcribing` become `failed` with the error "Interrupted" |
| Pipeline error | Status `failed` with the error message; Transcribe again is offered |
| Model missing or corrupt | The setup screen is shown again |
| Export error | A toast shows the cause |
| Window closed or app quit while recording | Recording stops and is saved before the app quits; on the next launch it shows as "Recovered", ready to transcribe |

## 6. Testing

Test-first for the Rust modules:
- **`library`:**
  - create, list, load and delete
  - atomic writes, including that a leftover temporary file is ignored
  - speaker names are applied to exports
  - status transitions at startup (recording to recovered, transcribing to failed)
- **`recorder` writer (fed synthetic samples, without `cpal`):** a 48 kHz stereo input produces a 16 kHz mono WAV of the right length. `recover()` restores a file whose header sizes are zero or stale.
- **`jobs` (fake `AsrEngine`, `Diarizer` and `VoiceDetector`):**
  - queued, then transcribing, then ready
  - cancel while running ends as cancelled
  - an engine error ends as failed with its message
  - progress events arrive in order
- **`export`:** Markdown and JSON use the renamed speakers. The DOCX file is a valid zip whose `word/document.xml` contains the names and the text.
- **Core:** the progress callback, tested with `httpmock`, reports increasing byte counts that end at the file size, including on resume.
- **Frontend:** `tsc --noEmit` and `vite build`. No JS test runner is added.
- **Manual smoke checklist (outputs reported):**
  1. first launch with an empty models directory: download, then kill and relaunch to check the download resumes
  2. record 30 s, and the transcript appears
  3. rename a speaker, move a segment, edit text, and play from a timestamp
  4. export all three formats and open them
  5. import an mp3
  6. `kill -9` during a recording, relaunch, and check it is recovered and can be transcribed

## 7. Risks

- **Memory.** The engines stay loaded while the app runs: about 1.5 GB with local large-v3 q5_0, much less with OpenRouter. This is acceptable on Apple Silicon. Unloading them after an idle period can come later if needed.
- **Microphone format.** `cpal` reports device-native formats (for example 48 kHz, f32 or i16, one or more channels). The writer converts all of them, and the tests cover the conversion.
- **Asset protocol scope.** A misconfigured scope would expose other files to the webview. The scope is limited to the meetings directory and checked in review.
- **Editing.** Transcribe again replaces all edits, so the UI always confirms first. Keeping edits across re-runs is not planned.

## 8. As built

- **Recording errors.** The backend only reports `recording-error`; the UI calls `stop_recording` when it arrives (a callback can't join its own writer thread). CPU-overload xruns are not reported, so a busy machine doesn't end a recording.
- **Re-runs.** A cancelled or failed "Transcribe again" keeps the previous transcript (status `ready` with a note in `error`); a successful re-run clears custom speaker names.
- **Crash-safety details.** The WAV header is written at creation, so even a crash in the first second leaves a recoverable file. Job panics fail only that job. Library writes are serialized with a lock shared by the job worker and the commands.
- **Smoke test (2026-09-27).** Recording, crash recovery, and transcription with local Whisper and with OpenRouter (MiMo-v2.5) were checked on a Mac. What macOS does when microphone access is off is not yet confirmed on real hardware. CoreAudio may deliver silence instead of an error, in which case the "Microphone access is off" screen never appears; fixing that needs an AVFoundation permission check (a new dependency) or a silence heuristic.
