# Sub-project 2b: Desktop app (online meetings and live draft)

**Date:** 2026-09-27
**Status:** Implemented (sub-project 2b)
**Roadmap:** `2026-09-25-rebuild-roadmap-design.md` (§3 online meetings, §4 pipeline, §5 sub-projects)
**Builds on:** `2026-09-27-desktop-app-design.md` (sub-project 2a app)

## 1. Purpose

Add online meetings to the 2a app. The app records the microphone ("Saya", the device owner) and the system audio (the remote participants in Zoom, Meet or Teams) as two separate tracks, and shows a live draft transcript while the meeting runs. After Stop, the existing final pass runs on both tracks and remains the transcript of record.

Most of the logic already exists in `annotator-core`: `pipeline::Inputs.system` runs the dual-track final pass (owner label `Saya`, echo removal in `dual.rs`), and `live::LiveSession` produces draft lines. This sub-project wires them into the app.

## 2. Scope

In scope:
- **Recording mode:** In person (microphone only, as in 2a) or Online (microphone plus system audio), chosen when starting a recording.
- **System-audio capture** on macOS 14.6+ through Core Audio process taps, both tracks crash-safe on disk and aligned in time.
- **Live draft** during every recording when the OpenRouter engine is active, labelled per track in Online mode.
- **Dual-track final pass** on Stop.

Out of scope:
- Importing a dual-track meeting.
- Following a change of output device during a recording (for example AirPods connecting). The tap keeps recording the device that was the default at Start.
- Echo filtering in the live draft (the final pass removes echo).
- Saving the live draft.
- Live draft with the local engine (it would need the 800 MB live Whisper model; the user decided against local model downloads for now).
- Sub-project 3 items and the self-hosted inference server (unchanged from 2a §2).

## 3. Decisions (confirmed with the user)

| Topic | Decision |
|---|---|
| Recording mode | Chosen at Start: "In person" or "Online"; the last choice is remembered |
| Live draft | Always on while recording with the OpenRouter engine; not available with the local engine |
| Draft labels | Online: "Saya" (microphone) and "Others" (system audio). In person: no labels. Speakers are separated only by the final pass |
| Live draft source | Approach A: the recorder forwards its 16 kHz samples to a live thread per track (no file polling, no fixed chunks) |
| Capture | `cpal` 0.18 loopback: an input stream on the default output device creates a Core Audio process tap. No new dependency |
| Engine | OpenRouter until the self-hosted server exists. Live and final pass both call it, so OpenRouter usage per meeting roughly doubles |
| Privacy | With OpenRouter, both tracks leave the device during the meeting (live draft) and after it (final pass) |

## 4. Architecture

### 4.1 Recording flow

```
                 ┌─ WavSink → audio.wav   (crash-safe, padded to T0)
[microphone] ────┤
                 └─ 16 kHz chunks → live thread "mic" ─┐
                                                      ├─ event live-draft → RecordingPane
                 ┌─ 16 kHz chunks → live thread "system" ─┘
[system audio] ──┤
                 └─ WavSink → system.wav  (crash-safe, padded to T0)

Stop → recorders stop, live threads end → final pass: pipeline::run(Inputs { main: audio.wav, system: Some(system.wav) })
```

In person mode has only the microphone branch; its live draft has no labels.

### 4.2 Track alignment

The two streams start a few milliseconds apart. `start_recording` takes one start instant T0 and passes it to both recorders. When the first audio chunk arrives, the writer first writes silence covering the time since T0, then the audio. Both WAV files therefore start at T0 without a rewrite at Stop, and crash recovery needs nothing extra. Clock drift between the two devices over a one-hour meeting is tens of milliseconds, small enough for the word-to-speaker overlap logic.

### 4.3 Rust modules (`app/src-tauri/src/`)

- **`recorder.rs`**
  - `Recorder::start` gains `track: Track` (`Mic` or `System`), the shared start instant, and an optional sender for 16 kHz chunks.
  - `Track::System` opens `default_output_device()` and builds an input stream on it; cpal creates the process tap and a private aggregate device.
  - A permission failure on the system track maps to `system-audio-permission-denied`, next to 2a's `microphone-permission-denied`.
  - `WavSink` writes the leading silence and hands the resampled 16 kHz samples to the sender after writing them.
- **`live.rs` (new)**
  - `LiveDraft::start(track, engine, vad_model, receiver, emit)` spawns one thread per track that runs `LiveSession` with `SileroStream` (same parameters as the CLI `live` command) and a new `OpenRouterEngine` (no model to load).
  - Each finished utterance emits `live-draft` `{ track: "mic" | "system", start, end, text }`, with times relative to T0.
  - The first failed utterance emits `live-draft-error` once; later utterances are still attempted, and a later success clears the note.
  - Stop closes the channel; the thread exits without flushing the unfinished utterance, because the draft is discarded.
- **`library.rs`**
  - `Meta` gains `system_audio_file: Option<String>` with `#[serde(default)]`, so 2a meetings still load. `meta.json` `version` stays 1.
  - The system file name is validated like `audio_file`.
  - Crash recovery repairs both WAV headers.
  - The `Saya` label needs no special case: `display_name` shows labels that are not `spkN` as they are, renaming and moving work on any label, and `next_label` keeps allocating `spkN`.
- **`commands.rs`**
  - `start_recording(title, mode)`, where `mode` is `"in-person"` or `"online"`.
  - The recording state holds the microphone recorder, the optional system recorder and the live threads.
  - `recording-level` carries a `track` field.
  - An error on either stream follows the 2a contract: the backend emits `recording-error`, the UI calls `stop_recording`, and the audio already on disk is kept.
  - `stop_recording` enqueues the final pass with the system file when present.
- **`jobs.rs`:** passes `meta.system_audio_file` to `pipeline::Inputs.system`. The core handles the owner label, echo removal and merging.
- **`Info.plist`:** adds `NSAudioCaptureUsageDescription`.

### 4.4 Meeting storage

```
meetings/1790446534123/
  meta.json            adds "system_audio_file": "system.wav" (null for in-person and imported meetings)
  audio.wav            microphone track
  system.wav           system-audio track (Online only)
  transcript.json
```

### 4.5 Commands and events

| Change | Detail |
|---|---|
| `start_recording(title, mode)` | New `mode` argument |
| `recording-level` | Payload gains `track: "mic" \| "system"` |
| `live-draft` (new) | `{ track, start, end, text }` per finished utterance |
| `live-draft-error` (new) | Error message string, emitted once per failure streak |
| `recording-error` | Unchanged contract; now also raised by the system stream |

### 4.6 UI (`app/src/`)

- **Record control:** a segmented choice "In person" / "Online" next to Record. The last choice is stored in `localStorage`.
- **RecordingPane:**
  - Online shows two level meters, "Mic" and "System".
  - Below them, the live draft: a scrolling list that follows new lines, labelled "Saya" / "Others" in Online mode, with the caption "Draft — the final transcript is made after Stop".
  - "Live draft unavailable" appears while the draft is failing; the recording is unaffected.
  - With the local engine the draft area is hidden.
- **SystemAudioBlocked (new):** shown when system-audio permission is denied, with "Open Settings" and "Continue with mic only" (which starts an In person recording).
- **Speaker count:** in Online mode the selector reads "Other participants", because the owner is not counted (same meaning as the CLI's `--system`).
- All new strings go in `strings.ts`.

## 5. Error handling

| Case | Behaviour |
|---|---|
| System-audio permission denied at Start | SystemAudioBlocked pane; nothing is recorded until the user chooses |
| macOS older than 14.6 | Starting Online fails with "Online meetings need macOS 14.6 or later."; In person still works |
| No output device | Starting Online fails with a clear message; In person still works |
| Output device that also has a microphone (USB headset, AirPods) | Starting Online fails and asks the user to switch the sound output; cpal only taps output-only devices and would otherwise record that microphone |
| Stream error mid-recording (either track) | `recording-error`, and the UI stops the recording; both files keep what was recorded |
| OpenRouter error or offline during the draft | "Live draft unavailable"; recording and final pass are unaffected (the final pass reports its own errors as in 2a) |
| Draft falls behind | Chunks queue in memory (about 64 KB/s per track) and the draft lags; recording is unaffected |
| App crash during an Online recording | Both files are recovered on next launch; the meeting becomes `recovered` and can be transcribed |

## 6. Testing

Unit tests (no network, no audio hardware):
- `WavSink` leading silence: the first sample lands at the offset from T0.
- `Meta` JSON without `system_audio_file` loads as `None`.
- Crash recovery repairs both files of an Online meeting.
- Live thread with a fake `AsrEngine` and fake `StreamingVad`: emits labelled events in order, emits `live-draft-error` once for consecutive failures, and exits when the channel closes.
- The job passes the system file to the pipeline (fake loader and engines).

Manual smoke test on a Mac:
1. Online recording while a video plays, with headphones: draft shows "Others" lines; final transcript has "Saya" and remote speakers.
2. Same without headphones: draft may duplicate lines under "Saya"; the final transcript drops the echo.
3. Deny system-audio permission: SystemAudioBlocked appears; "Continue with mic only" records.
4. Turn Wi-Fi off during a recording: "Live draft unavailable" appears and recording continues.
5. Quit during an Online recording: both files recovered.

## 7. Risks

- **Silent denial.** macOS may deliver silence instead of an error when system-audio permission is denied, as suspected for the microphone in 2a. Then SystemAudioBlocked never appears and the system track is silent. Smoke test step 3 checks this; a fix would need a permission API (new dependency) or a silence heuristic.
- **cpal loopback maturity.** The process-tap backend is recent (fixes in the 0.18 changelog for silent capture and aggregate device collisions). If it misbehaves, the fallback is a direct Core Audio tap through `objc2-core-audio`, which would be a new dependency to approve.
- **Latency and cost.** OpenRouter adds a few seconds per draft line and doubles per-meeting usage; this is acceptable in the developer phase.

## 8. As built

- **Output devices with a microphone.** cpal 0.18.2 creates the process tap only for output-only devices; on a device that also has an input (USB headsets, AirPods) it would record that microphone. Online therefore refuses such an output device with a message asking to switch the sound output (§5). Recording with those devices needs a direct Core Audio tap (`objc2-core-audio`, a new dependency).
- **Silent permission denial, confirmed.** A blocked microphone delivers audio that is exactly zero; the recorder treats about 2 s of exact-zero microphone audio as a denied permission and reports `microphone-permission-denied` as a `recording-error`, so the UI stops the recording and shows the "access is off" pane. A blocked system-audio tap delivers no callbacks at all, but so does an allowed tap while nothing plays (seen 2026-10-03), so the two can't be told apart. A 3 s no-callback check stopped real recordings that started before anyone spoke and was removed. Instead, while no system audio has arrived for 5 s, the recording pane shows a hint with a link to the settings, and an empty system track is dropped at Stop as below. Switching the permission off in System Settings behaves differently again. The tap keeps calling back with exact zeros, so a level of 0 doesn't count as heard, and a system track of only zeros counts as empty.
- **Empty system track.** A system track with no audio is dropped at Stop and in crash recovery, so the final pass runs on the microphone alone and the UI says so. Before this fix, such a meeting failed with "system.wav: no audio decoded".
- **Playback.** After the final pass of an online meeting, `playback.wav` (both tracks summed) is written and played, so remote speakers' segments are audible.
- **Live draft.** The live draft uses no retry backoff, so "Live draft unavailable" appears quickly; late draft events after Stop are dropped.
- **Where permissions attach.** macOS grants audio permissions to the responsible app. Started from a terminal (`npm run tauri dev`), that is the terminal, whose `Info.plist` lacks `NSAudioCaptureUsageDescription`, so system audio is silently denied. System audio must be tested with the bundled app (`npx tauri build --debug --bundles app`, then `open` it). An app opened from Finder also reads `.env` from `~/Library/Application Support/meeting-annotator/.env` (developer phase).
- **Smoke test (2026-09-28).**
  - Checked on disk:
    - In person recording transcribed via OpenRouter.
    - The bundled app captured system audio (RMS about 1000) next to the microphone; `playback.wav` was written and the meeting reached `ready`.
  - The user reported the remaining steps as passing, and they were not re-checked on disk: draft labels, echo, the Wi-Fi-off draft note and recovery after quitting.
- **Local ASR models removed** from this machine (the app uses OpenRouter). The Whisper engine code stays, for the planned self-hosted server; `ModelStore` downloads the models again if the local engine is used.
