# Meeting Annotator

## Recording settings

Use Settings to choose a microphone, an audio output for online meetings, and how long to keep audio. If a selected device is disconnected, the app uses the system default.

- On macOS 14.2 or later, the system audio track can capture speakers, AirPods, Bluetooth headsets, and USB headsets. **System default** captures playback across apps. Choose a specific output to capture playback on that device. Use Privacy & Security in System Settings to grant microphone and system audio access.
- On Windows, choose the playback device carrying the meeting audio. The app records it with WASAPI loopback. Check microphone access under Privacy & security and the playback device under Sound.
- On Linux, record with the microphone or import a file. Use your desktop settings to check microphone access.

Use **Open logs folder** in Settings to find the diagnostic log.

Set the transcription language to Indonesian, English, or automatic detection. Enter one name or term per line in the glossary. The live draft and final pass use these settings.

Turn on **Local live draft** to show a draft when transcription runs on this computer. The app checks for a verified Whisper live model, then for the final pass model. The live draft stays off if neither model is ready. Download models separately.

## Transcription and notes processing

Set **API base URL** in Settings to a server such as `http://models.internal:8000/v1`. A blank setting uses `ANNOTATOR_API_BASE_URL` if set. With neither configured, the app uses OpenRouter when a key is available and local transcription otherwise.

Save the endpoint before using **Save key**. Settings shows whether the active key comes from the system credential store or the environment. The app stores one OpenRouter key and one key shared by custom endpoints. If the store has no key for the active provider, the app reads `OPENROUTER_API_KEY` for OpenRouter or `ANNOTATOR_API_KEY` for a self-hosted server. Self-hosted servers can accept unauthenticated requests. **Clear key** removes the stored key and restores this fallback.

Endpoint and key changes apply to new live drafts, final passes, and notes requests as they start. Work already running keeps its current configuration. If switching to local transcription requires more speech models, download them in Settings.

For the CLI, `annotator transcribe`, `annotator live`, and `annotator notes` accept `--base-url`. The flag takes precedence over `ANNOTATOR_API_BASE_URL`. For transcription, a configured base URL selects the API engine. Use `--engine local` to keep transcription on the device when the environment variable is set.

Configure the server to accept the allowlisted model IDs. Whisper requests to a self-hosted server use `/audio/transcriptions` with a WAV upload. Notes use `/chat/completions`. The app names the configured host in the recording consent notice.

## Finding and playing a transcript

Search the sidebar by meeting title or renamed speaker. With a meeting open, press Cmd+F or Ctrl+F to search its transcript. Enter moves to the next matching segment, Shift+Enter goes back, and Escape clears the search.

In a narrow window, use **Transcript** and **Notes** to switch between panels. Searching the transcript, selecting a speaker in the timeline, or jumping to a mark opens the transcript panel. Select **Live markers** to see the marks you added while recording.

Choose 1×, 1.25×, 1.5×, or 2× next to the playback time. Press Space to play or pause when focus is outside an editing or button control.

## Editing and copying notes

For a long transcript, the app generates partial notes in transcript order and combines them into one set of notes. It handles up to 50 transcript chunks.

After generating notes, use **+ Add** in Decisions, Action items, or Topics. Each topic also has a **+ Add** button for points. Enter saves the new item and Escape cancels it.

Use **Copy notes** or **Copy transcript** to put that section on the clipboard as Markdown. Copying notes includes edits visible in the notes panel.
