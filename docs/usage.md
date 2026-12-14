# Meeting Annotator

## Recording settings

Use Settings to choose a microphone, an audio output for online meetings, and how long to keep audio. If a selected device is disconnected, the app uses the system default.

- On macOS 14.2 or later, the system audio track can capture speakers, AirPods, Bluetooth headsets, and USB headsets. **System default** captures playback across apps. Choose a specific output to capture playback on that device. Use Privacy & Security in System Settings to grant microphone and system audio access.
- On Windows, choose the playback device carrying the meeting audio. The app records it with WASAPI loopback. Check microphone access under Privacy & security and the playback device under Sound.
- On Linux, record with the microphone or import a file. Use your desktop settings to check microphone access.

Use **Open logs folder** in Settings to find the diagnostic log.

Set the transcription language to Indonesian, English, or automatic detection. Enter one name or term per line in the glossary. The live draft and final pass use these settings.

Turn on **Local live draft** to show a draft when transcription runs on this computer. The app checks for a verified Whisper live model, then for the final pass model. The live draft stays off if neither model is ready. Download models separately.

## Pausing a recording

Select **Pause** to suspend audio capture on both tracks. Select **Resume** to continue the same recording. The elapsed timer and audio omit the pause. Select **Stop** at any time to save the audio recorded so far.

Select **Mini HUD** to keep the recording controls above other windows. If the app is in full screen, exit full screen first. The smaller window shows active recording time and the live audio meters. Select **Key**, **Decision**, **Action**, or **Question** to add a mark immediately. Type a label and press Enter to add a labeled mark. Select **Expand**, press Escape outside an input, or stop the recording to restore the previous window bounds.

## Taking notes during a recording

Select **Add mark** or press **M** outside a text field to mark a moment. Type in **Live scratchpad** to take notes. Select **+ [mm:ss]** to start a line with the current recording time. Marks and scratchpad timestamps use the same frozen time while paused. After stopping, open **Scratchpad** in the meeting to keep editing.

Select **Carry over** in either scratchpad to bring in open action items from other meetings. The list starts with actions from meetings that share a tag. Select **All open actions** to see the rest. If no tags match, the list starts with all open actions. Choose the items and select **Insert into scratchpad** to append a checklist with the source meeting, assignee and due date where available. Items already in the scratchpad are skipped, and insertion leaves the original actions open.

The app saves the scratchpad, live markers, bookmarks, and action checkboxes in the meeting folder. Markdown, Word, and Interactive HTML include the scratchpad and highlights. JSON includes all saved annotations.

## Importing a transcript

Select **Import file…** and choose a UTF-8 WebVTT (.vtt) or SubRip (.srt) file up to 16 MiB. The meeting opens ready to review. The app keeps cue times and recognized speaker names, which you can edit in the speaker timeline.

Imported transcripts have no attached audio. Search results, bookmarks, and note citations still jump to the transcript. You can edit the transcript, generate notes, and export the meeting.

## Transcription and notes processing

Set **API base URL** in Settings to a server such as `http://models.internal:8000/v1`. A blank setting uses `ANNOTATOR_API_BASE_URL` if set. With neither configured, the app uses OpenRouter when a key is available and local transcription otherwise.

Save the endpoint before using **Save key**. Settings shows whether the active key comes from the system credential store or the environment. The app stores one OpenRouter key and one key shared by custom endpoints. If the store has no key for the active provider, the app reads `OPENROUTER_API_KEY` for OpenRouter or `ANNOTATOR_API_KEY` for a self-hosted server. Self-hosted servers can accept unauthenticated requests. **Clear key** removes the stored key and restores this fallback.

Endpoint and key changes apply to new live drafts, final passes, clip retries, and notes requests as they start. Work already running keeps its current configuration. If switching to local transcription requires more speech models, download them in Settings.

For the CLI, `annotator transcribe`, `annotator live`, and `annotator notes` accept `--base-url`. The flag takes precedence over `ANNOTATOR_API_BASE_URL`. For transcription, a configured base URL selects the API engine. Use `--engine local` to keep transcription on the device when the environment variable is set.

Whisper requests to a self-hosted server use `/audio/transcriptions` with a WAV upload. Notes use `/chat/completions`. Remote servers must accept the allowlisted model IDs. The recording consent notice names the configured processing destinations.

### Offline notes

Before going offline, download the app's speech models and install a chat model in Ollama or LM Studio. In Settings, check that the processing badge says **Local**. Clear the transcription **API base URL** and any OpenRouter key or transcription endpoint supplied by the environment if they would select remote transcription.

Start the local model server. Under **Notes server (optional)**, choose **Ollama** for `http://localhost:11434/v1` or **LM Studio** for `http://localhost:1234/v1`. Use **Detect models** to list installed models, then choose one or enter its ID in **Notes model**. Save Settings. With local Whisper and a loopback notes server, transcription and note generation can run without internet access once the models are installed.

**Default** clears the notes URL and model. A blank notes URL uses the same server and credentials as remote transcription. If the saved model is outside the allowlist for that remote server, the app uses the default notes model. A custom notes URL uses the credential store and environment lookup described above. OpenRouter and remote self-hosted servers accept only the notes allowlist. Loopback notes servers accept installed model IDs.

### Privacy shield for cloud notes

Under **Processing & credentials**, turn on **Redact sensitive data before cloud notes**. The setting also applies to Ask meetings. Before sending text to a remote server, the app replaces detected emails, NIK, formatted NPWP, phone numbers, payment cards and labeled account numbers with placeholders. Enter client names or other sensitive phrases under **Extra terms to mask**, one per line. For Ask meetings, the shield checks the question and all evidence text, including meeting titles and speaker names.

The shield also checks the custom focus instruction. The app restores the original values in notes, answers and citations on your device. The badge counts distinct values it masked. Ollama and LM Studio on localhost bypass the privacy shield. Cloud transcription still sends audio according to your transcription settings.

Use `annotator notes transcript.json --redact` to turn on redaction in the CLI, including for local servers. `--redact-terms terms.txt` reads one extra term per line and also turns on redaction. Both output files contain the restored notes.

## Finding and playing a transcript

Use **+ Tag** under the meeting title during recording or review to group a series or project. Press Enter or type a comma to add a tag, or press Escape to cancel. Click the × on a tag to remove it. Click a tag in the sidebar to filter the library and click it again to clear the filter. JSON exports include the meeting's tags when assigned.

Press Cmd+K or Ctrl+K to search all meetings in the sidebar. Search includes titles, meeting tags, renamed speakers, transcripts, current notes, scratchpads, live markers, and bookmarks. Every word must match within the same result. Use `tag:standup` to restrict results to meetings with that exact tag. Combine it with text or an annotation filter, such as `tag:standup #action renewal`. The `#decision`, `#action`, `#question`, and `#key` filters find annotations. Decision and action filters also find entries in Notes.

Select a result to open its meeting and jump to the matching segment or note. The player seeks to the match when audio is available. A scratchpad result opens the scratchpad. Use the arrow keys and Enter to open a result, or Escape to clear the search.

With a meeting open, press Cmd+F or Ctrl+F to search its transcript. Enter moves to the next matching segment, Shift+Enter goes back, and Escape clears the search.

In a narrow window, use **Transcript** and **Notes** to switch between panels. Searching the transcript, selecting a speaker in the timeline, or jumping to a mark opens the transcript panel. Select **Live markers** to see the marks you added while recording.

Choose 1×, 1.25×, 1.5×, or 2× next to the playback time. Press Space to play or pause when focus is outside an editing or button control.

## Reviewing speakers

Open **Talk time** in the speaker timeline to see each speaker's share of spoken time, speaking time, turns, longest run, and pace. Consecutive clips by the same speaker count as one turn. For the longest run, a pause longer than two seconds starts a new run. Pace appears in words per minute after at least ten seconds of speech with transcript text. Select a speaker to filter the transcript.

**Name suggestions** appear for unnamed speakers when the app finds an introduction or handoff in Indonesian or English. Select the timestamp to review the evidence, **Apply** to rename the speaker for this meeting, or **Dismiss** to hide the suggestion for this view.

The app computes suggestions on your device from the current transcript and keeps them in memory while the meeting is open. Name suggestions create and store no voiceprints, audio embeddings, or biometric speaker profiles, in line with the project's UU PDP biometric privacy decision. [ADR 0007](adr/0007-no-voiceprints.md)

## Editing a transcript

Click a segment to edit its text. Press Enter or click outside the editor to save. Use **Undo** in the transcript toolbar or press Cmd+Z or Ctrl+Z outside an editor to undo a recent text edit.

After a short correction, the transcript may suggest a name or term. Select **+** next to the term to add it to the glossary for future transcriptions. The saved term appears in **Settings → Glossary**. Select **×** to dismiss the suggestions.

Place the cursor inside the text and choose **Split at cursor**. To combine a segment with the one after it, open **Segment actions** and choose **Merge with next**. Split and merge keep bookmarks and note citations linked to their segments.

Select **Retry clip** on a failed segment or from **Segment actions**. You can add names or acronyms separated by commas, then press Enter to transcribe that clip using your current speech recognition settings. The meeting audio is required.

Select **Save clip** from **Segment actions** to save the segment's audio as a mono WAV. The clip includes up to 0.35 seconds of context on each side. **Save clip** is available when the meeting has audio.

## Editing and copying notes

When you select **Generate notes**, the app sends the transcript, scratchpad, live markers and bookmarks to the configured notes provider. The model uses your annotations to prioritize what to include.

Choose a template next to **Notes language**, then select **Generate notes** or **Regenerate** to apply it. **General** is the default. **Standup** tracks progress, plans and blockers. **1:1** focuses on feedback and growth. **Client discovery** captures goals, requirements and open questions. **Tech review** captures design trade-offs and decisions. **Executive brief** highlights outcomes and actions that need leadership attention.

In the CLI, use `annotator notes transcript.json --template tech-review`. The available values are `general`, `standup`, `one-on-one`, `client-discovery`, `tech-review` and `executive-brief`.

Select **Focus** to enter up to 400 characters about what to emphasize, such as timeline risks or client objections. Generate or regenerate notes to apply it. The model still follows the selected template and uses the meeting evidence. The app stores the instruction with the generated notes in the meeting folder. Select the saved focus to edit it, or clear it and regenerate to remove it.

For the CLI, use `annotator notes transcript.json --focus "Emphasize timeline risks" --redact`. You can combine focus with a language, template and extra terms to mask.

For a long transcript, the app generates partial notes in transcript order and combines them into one set of notes. It handles up to 50 transcript chunks.

Use **Decision** or **Action** on a transcript segment to add a quote to your notes. Select a timestamp next to a decision, action item or topic to open the cited segment and seek to its audio. Retranscribing the whole meeting clears the old citations.

Use **+ Add** in Decisions, Action items or Topics to enter an item. Each topic also has a **+ Add** button for points. Enter saves the new item and Escape cancels it.

Use **Copy notes** or **Copy transcript** to put that section on the clipboard as Markdown. Copying notes includes edits visible in the notes panel.

Use **Copy WhatsApp** to copy the meeting title and notes with WhatsApp formatting and evidence timestamps.

Use **Copy Email** to copy a plain-text follow-up in the notes' language. Paste the subject and body into your email client. The draft groups action items by assignee and includes due dates and completion status.

## Sharing an interactive HTML file

Select **Export** and then **Interactive HTML**. Open the file in a browser to search the transcript, filter by speaker or highlight, and follow timestamps from the notes and scratchpad. The file includes action item completion as it stood when exported. It works offline and can be printed from the browser.

## Reviewing action items across meetings

Select **Action items** in the sidebar. The badge counts open items from all current meeting notes. Use the status and assignee filters or search by task, assignee, due date, or meeting title.

Check off an item in the inbox or in the meeting's Notes. Both views use the same saved completion state. Select the meeting title to open its Notes, or select a timestamp to open the cited transcript segment and seek to it when audio is available.

Select **Export .ics** in the inbox to save all open action items from current notes, regardless of the inbox filters. To export one meeting's open items, select **Export** and then **Action items (.ics)** in the meeting. Open the file in your calendar to import the items as all-day events.

Relative due dates use the meeting's UTC date. **Next week** means the following Monday, and **end of week** means the first Friday on or after the meeting date. A missing or unrecognized due date uses the next weekday after the meeting date. The event description keeps the original due note.

## Asking questions about meetings

Select **Ask meetings** in the sidebar. Choose **All meetings** to search the library or **Current meeting** to use the meeting you last opened. Ask in Indonesian or English, or choose a starter question. Each question uses the configured notes server and evidence from saved transcripts, current notes, scratchpads, live markers and bookmarks.

Select an **Evidence** card to open the source meeting. A transcript citation reveals the cited segment and seeks to its timestamp when audio is available. Other citations open Notes when available. Answers show the model and the number of meetings that contributed evidence. **Clear** removes the conversation from this window. Closing the app also clears it.
