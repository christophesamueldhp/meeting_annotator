# Meeting Annotator

## Recording settings

Use Settings to choose a microphone, an audio output for online meetings, and how long to keep audio. If a selected device is disconnected, the app uses the system default.

- On macOS 14.2 or later, the system audio track can capture speakers, AirPods, Bluetooth headsets, and USB headsets. **System default** captures playback across apps. Choose a specific output to capture playback on that device. Use Privacy & Security in System Settings to grant microphone and system audio access.
- On Windows, choose the playback device carrying the meeting audio. The app records it with WASAPI loopback. Check microphone access under Privacy & security and the playback device under Sound.
- On Linux, record with the microphone or import a file. Use your desktop settings to check microphone access.

Use **Open logs folder** in Settings to find the diagnostic log.

Set **Transcription language** under **Transcription** to **Indonesian**, **English**, or **Detect automatically**. The live draft and final pass use this setting.

When transcription runs locally, turn on **Local live draft** under **Audio capture** to transcribe locally during a recording. Select **Live transcript** to show or hide the draft. It starts hidden. The app checks for a verified Whisper live model, then for the final pass model. The live draft stays off if neither model is ready. Download models separately.

## Pausing a recording

Select **Pause** to suspend audio capture on both tracks. Select **Resume** to continue the same recording. The elapsed timer and audio omit the pause. Select **Stop** at any time to save the audio recorded so far.

Select **Mini HUD** to keep the recording controls above other windows. If the app is in full screen, exit full screen first. The smaller window shows active recording time and the live audio meters. Select **Key**, **Decision**, **Action**, or **Question** to add a mark immediately. Type a label and press Enter to add a labeled mark. Select **Expand**, press Escape outside an input, or stop the recording to restore the previous window bounds.

## Taking notes during a recording

Select **Mark moment** or press **M** outside a text field to add a **Key** mark at the current recording time. Select **+ Decision**, **+ Action**, or **+ Question** below **Live scratchpad** to add a categorized mark right away.

Type in **Live scratchpad** to take notes. Select **+ Timestamp** to add a new line starting with the current recording time. To save a live marker from the keyboard, start a line with `/action`, `/decision`, `/question`, or `/mark`, add an optional label, and press Enter. The app removes the command line and adds the marker at the current recording time.

Saved live markers appear below **Live scratchpad** with the newest first. You can change a marker's category, edit its label, or remove it while recording. Marks and scratchpad timestamps use the same frozen time while paused. Expand **Audio devices & speakers** in the recording console to check active devices or set the expected speaker count. After stopping, open **My notes** in the ready meeting, or **Scratchpad** while transcription is still running, to keep editing.

Select **Carry over** in either scratchpad to bring in open action items from other meetings. The list starts with actions from meetings that share a tag. Select **All open actions** to see the rest. If no tags match, the list starts with all open actions. Choose the items and select **Insert into scratchpad** to append a checklist with the source meeting, assignee and due date where available. Items already in the scratchpad are skipped, and insertion leaves the original actions open.

The app saves the scratchpad, live markers, bookmarks, and action checkboxes in the meeting folder. Markdown, Word, and Interactive HTML include the scratchpad and highlights. JSON includes all saved annotations.

## Importing a transcript

Select **Import file…** and choose a UTF-8 WebVTT (.vtt) or SubRip (.srt) file up to 16 MiB. The meeting opens ready to review. The app keeps cue times and recognized speaker names, which you can edit in the speaker timeline.

Imported transcripts have no attached audio. Search results, bookmarks, and note citations still jump to the transcript. You can edit the transcript, generate notes, and export the meeting.

## Transcription and notes processing

Configure transcription and notes providers directly in desktop **Settings**. Changes apply immediately when you save, with no restart required:

- **Transcription provider**: choose **Auto (environment / Local)**, **Local (Whisper on this device)**, **OpenAI**, **OpenRouter**, or **Custom (OpenAI-compatible server)**. When a non-local provider is active, enter any **Transcription model** ID supported by that server (or leave it empty to use the provider default).
- **Notes & Ask provider**: choose **Auto (match transcription / environment)**, **OpenAI**, **OpenRouter**, or **Custom (OpenAI-compatible server)**, plus an optional **Notes model** override.
- **API credentials & custom endpoint**: enter API keys for OpenAI or OpenRouter, and a **Custom API base URL** (for example `http://127.0.0.1:11434/v1` for Ollama or `https://api.example.com/v1`) with an optional bearer token. API keys are saved locally in `settings.json` (`0600` on Unix) and sent only to the provider you select.

If a field is blank in Settings, the app falls back to `.env` or environment variables. When `ANNOTATOR_PROVIDER` is unset, **Auto** uses `ANNOTATOR_API_BASE_URL` if configured, then `OPENAI_API_KEY`, then `OPENROUTER_API_KEY`, and otherwise local Whisper. If local transcription requires speech models, download them on the setup screen or under **Transcription** in Settings.

For the CLI, `annotator transcribe`, `annotator live`, and `annotator notes` accept `--base-url` and `--model`, and `transcribe`/`live` also accept `--engine local|openai|openrouter|custom`. Flags take precedence over `ANNOTATOR_API_BASE_URL` and model environment variables. Use `--engine local` to keep transcription on the device when an API environment variable is set.

Whisper requests to OpenAI and custom servers use `/audio/transcriptions` with a FLAC upload when smaller than WAV, falling back to WAV for short clips. OpenRouter transcription requests send base64-encoded FLAC or WAV JSON to `/audio/transcriptions`. Notes use `/chat/completions`. The recording consent notice names the configured processing destinations.

### Automatic Unified Notes

With a notes provider configured, the desktop app offers automatic notes by default. Before recording, check the notes destination and confirm everyone agrees to send the transcript, scratchpad, live markers and bookmarks there. Local transcription can still use OpenAI or OpenRouter for notes. Turn off **Generate automatically after transcription** in Settings to choose when to send each meeting.

Keep the app open until transcription finishes. The first successful pass uses the general template and saves Unified Notes separately from your scratchpad. The app asks the model to label private views and cite transcript evidence for decisions. Review the result before sharing it.

The app skips imports, earlier recordings and retries. If the provider changes, annotation saving fails or notes already exist, it stops before sending the request. Use **Generate notes** in the meeting to try again manually.

### Offline notes

Before going offline, download the app's speech models and install a chat model on a local OpenAI-compatible server such as Ollama (`http://localhost:11434/v1`) or LM Studio (`http://localhost:1234/v1`).

For offline transcription in the desktop app, choose **Local (Whisper on this device)** under **Transcription provider** in Settings (or leave cloud keys and `ANNOTATOR_API_BASE_URL` unset with **Auto**). Because Ollama and LM Studio do not implement `/audio/transcriptions`, you can pair **Local** transcription with **Custom** notes pointing at `http://localhost:11434/v1` (or `http://localhost:1234/v1`) and your installed chat model ID. The same combination works in the CLI (`annotator transcribe --engine local` and `annotator notes transcript.json --base-url http://localhost:11434/v1 --model <model-id>`). Any model ID installed on the server is accepted.

### Privacy shield for cloud notes

In Settings under **Unified Notes** and **Privacy shield (UU PDP)**, turn on **Redact sensitive data before cloud notes**. The setting also applies to Ask meetings. Before sending text to a remote server, the app replaces detected emails, NIK, formatted NPWP, phone numbers, payment cards, and labeled account numbers with placeholders. Enter client names or other sensitive phrases under **Extra terms to mask**, one per line. For Ask meetings, the shield checks the question and all evidence text, including meeting titles and speaker names.

The shield also checks the custom focus instruction. The app restores the original values in notes, answers, and citations on your device. The badge counts distinct values it masked. Loopback servers on localhost bypass the privacy shield. Cloud transcription still sends audio according to your transcription settings.

Use `annotator notes transcript.json --redact` to turn on redaction in the CLI, including for local servers. `--redact-terms terms.txt` reads one extra term per line and also turns on redaction. Both output files contain the restored notes.

## Finding and playing a transcript

Select **Toggle library** in the top bar to open or close the sidebar. The sidebar closes automatically on narrow windows, on the home **Meetings** library, during recording, when **Transcript** is open, or when the docked Ask panel is expanded. Press **Escape** or select **Close library** to hide it. While a recording is active in another view, select **Return to recording** in the top bar to jump back.

Select **Library** in the top bar, or inside the sidebar on narrow screens, to open the home **Meetings** finder. Each row shows the meeting title, duration, open task count, speaker names or count, and status. Failed meetings show **Retry**. Open a row's options menu to choose **Open meeting**, **Ask this meeting** for ready meetings, or **View action items**.

Press **Cmd+K** or **Ctrl+K** outside a dialog, or select **Commands** in the **Meetings** finder, to open the search and command palette. Type to run commands (**Record online**, **Record in person**, **Import file…**, **Action items**, light and dark mode switching, and **Settings**) or search all meetings.

Use **+ Tag** under the meeting title during recording to group a series or project. In a transcribed meeting, open **More actions** and select **Meeting tags** to reveal **+ Tag**. Press Enter or type a comma to add a tag, or press Escape to cancel. Click the × on a tag to remove it. Open **Filters** in the sidebar and click a tag to filter the meeting list, then click it again to clear the filter. JSON exports include the meeting's tags when assigned.

Search in the **Meetings** finder, the command palette, or **Search meetings** in the sidebar covers titles, meeting tags, renamed speakers, transcripts, current notes, scratchpads, live markers, and bookmarks. Every word must match within the same result. Use `tag:standup` to restrict results to meetings with that exact tag. Combine it with text or an annotation filter, such as `tag:standup #action renewal`. The `#decision`, `#action`, `#question`, and `#key` filters find annotations. Decision and action filters also find entries in notes.

Select a result to open its meeting and jump to the matching segment or note. The player seeks to the match when audio is available. A scratchpad result opens **My notes** in a ready meeting, or **Scratchpad** while transcription is pending. Use the arrow keys and Enter to open a result, or Escape to clear the search or close the command palette.

With a meeting open, press **Cmd+F** or **Ctrl+F** to search its transcript. Enter moves to the next matching segment, Shift+Enter goes back, and Escape clears the search.

Meetings open in **Overview**. Use **Overview**, **Transcript**, and **My notes** in the top bar to switch views. On wide windows, selecting **Transcript** opens the transcript beside **Overview** and closes the sidebar. On narrower windows, **Transcript** uses the full width. Selecting **My notes** opens your meeting scratchpad. Hover or focus a timestamp in **Overview** to preview the cited passage, or click it to open **Transcript** at that source and seek the audio when available. Searching the transcript, selecting a speaker in the timeline, starting playback, or jumping to a mark also opens **Transcript**.

The playback bar sits at the bottom of the meeting with a scrub slider. Select **Live markers** to list the marks you added while recording. Expand **Timeline** for speaker lanes, skip controls (`−5s` and `+5s`), playback speed (`1×`, `1.25×`, `1.5×`, or `2×`), **Auto-follow**, annotation jump buttons, and **Talk time**. Press **Space** to play or pause when focus is outside an editing or button control. Use **Left** and **Right** or **J** and **K** to skip 5 seconds, **B** to bookmark the current segment, and **F** to toggle **Auto-follow**. Open **Keyboard shortcuts** in the transcript toolbar for the full list.

## Reviewing speakers

Expand **Timeline** and open **Talk time** to see each speaker's share of spoken time, speaking time, turns, longest run, and pace. Consecutive clips by the same speaker count as one turn. For the longest run, a pause longer than two seconds starts a new run. Pace appears in words per minute after at least ten seconds of speech with transcript text. Select a speaker to filter the transcript.

**Name suggestions** appear inside the expanded **Timeline** for unnamed speakers when the app finds an introduction or handoff in Indonesian or English. Select the timestamp to review the evidence, **Apply** to rename the speaker for this meeting, or **Dismiss** to hide the suggestion for this view.

The app computes suggestions on your device from the current transcript and keeps them in memory while the meeting is open. Name suggestions create and store no voiceprints, audio embeddings, or biometric speaker profiles, in line with the project's UU PDP biometric privacy decision. [ADR 0007](adr/0007-no-voiceprints.md)

## Editing a transcript

Click a segment to edit its text. Press Enter or click outside the editor to save. Use **Undo** in the transcript toolbar or press **Cmd+Z** or **Ctrl+Z** outside an editor to undo a recent text edit.

Place the cursor inside the text and choose **Split at cursor**. To combine a segment with the one after it, open **Segment actions** and choose **Merge with next**. Split and merge keep bookmarks and note citations linked to their segments.

Select **Retry clip** on a failed segment or from **Segment actions**. You can add names or acronyms separated by commas, then press Enter to transcribe that clip using your current speech recognition settings. The meeting audio is required.

Select **Save clip** from **Segment actions** to save the segment's audio as a mono WAV. The clip includes up to 0.35 seconds of context on each side. **Save clip** is available when the meeting has audio.

## Editing and sharing notes

When no overview exists yet, choose **Notes language** and **Notes template**, add an optional **Focus**, and select **Generate notes**. The app sends the transcript, scratchpad, live markers, and bookmarks to the configured notes provider and uses your annotations to prioritize what to include. Once notes exist, select **Regenerate notes** to expand the language, template, and **Focus** controls, then select **Regenerate**.

**General** is the default template. **Standup** tracks progress, plans, and blockers. **1:1** focuses on feedback and growth. **Client discovery** captures goals, requirements, and open questions. **Tech review** captures design trade-offs and decisions. **Executive brief** highlights outcomes and actions that need leadership attention.

In the CLI, use `annotator notes transcript.json --template tech-review`. The available values are `general`, `standup`, `one-on-one`, `client-discovery`, `tech-review`, and `executive-brief`.

Select **Focus** to enter up to 400 characters about what to emphasize, such as timeline risks or client objections. Generate or regenerate notes to apply it. The model still follows the selected template and uses the meeting evidence. The app stores the instruction with the generated notes in the meeting folder. Select the saved focus pill to edit it, or clear it and regenerate to remove it.

For the CLI, use `annotator notes transcript.json --focus "Emphasize timeline risks" --redact`. You can combine focus with a language, template, and extra terms to mask.

For a long transcript, the app generates partial notes in transcript order and combines them into one set of notes. It handles up to 50 transcript chunks.

Use **Decision** or **Action** on a transcript segment to add a quote to **Overview**. Select a timestamp next to a decision, action item, or topic to open the cited segment in **Transcript** and seek to its audio. Retranscribing the whole meeting clears the old citations.

Use **+ Add** in Decisions, Action items, or Topics to enter an item. Each topic also has a **+ Add** button for points. Enter saves the new item and Escape cancels it.

Open **Share** in the meeting header to copy or export the meeting. Choose **Copy notes** or **Copy transcript** to put that section on the clipboard as Markdown. Copying notes includes edits visible in **Overview**.

## Sharing an interactive HTML file

Select **Share** and then **Interactive HTML**. Open the file in a browser to search the transcript, filter by speaker or highlight, and follow timestamps from the notes and scratchpad. The file includes action item completion as it stood when exported. It works offline and can be printed from the browser. **Share** also exports **Markdown**, **Word**, **JSON**, and **Action items (.ics)**.

## Reviewing action items across meetings

Select **Action items** in the sidebar, in the home **Meetings** header, or in the command palette (`Cmd+K` or `Ctrl+K`). The badge counts open items from all current meeting notes. Use the status and assignee filters or search by task, assignee, due date, or meeting title.

Check off an item in the inbox or in the meeting's **Overview**. Both views use the same saved completion state. Select the meeting title to open its **Overview**, or select a timestamp to open the cited transcript segment and seek to it when audio is available.

Select **Export .ics** in the inbox to save all open action items from current notes, regardless of the inbox filters. To export one meeting's open items, select **Share** and then **Action items (.ics)** in the meeting. Open the file in your calendar to import the items as all-day events.

Relative due dates use the meeting's UTC date. **Next week** means the following Monday, and **end of week** means the first Friday on or after the meeting date. A missing or unrecognized due date uses the next weekday after the meeting date. The event description keeps the original due note.

## Asking questions about meetings

Select **Ask this meeting…** at the bottom of a ready meeting or **Ask across meetings…** at the bottom of the home **Meetings** finder to expand the contextual Ask side panel. Expanding the docked Ask panel closes the library sidebar automatically. Select **Collapse Ask** or press **Escape** to collapse it back to the bottom bar. You can also choose **Ask this meeting** from a meeting's options menu in the **Meetings** finder, or select **Ask meetings** in the sidebar for a full-page conversation view.

Choose **All meetings** to search the library or **Current meeting** to use the meeting you last opened. Ask in Indonesian or English, press Enter to send or Shift+Enter for a new line, or choose a starter question. Select **Cancel** to stop a request in progress. Each question uses the configured notes server and evidence from saved transcripts, current notes, scratchpads, live markers, and bookmarks. When the provider supports streaming, you may see a draft while the answer is in progress. The final answer can differ from the draft. Citations and answer actions appear only after processing finishes. If you cancel, the app discards the draft.

Select **Copy** below an answer to copy its text to the clipboard. When using the docked Ask panel scoped to the open ready meeting, select **Insert into notes** to append the answer to that meeting's scratchpad and open **My notes**. The button changes to **Inserted** once added.

Select an **Evidence** card to open the source meeting. A transcript citation opens **Transcript** at the cited segment and seeks to its timestamp when audio is available. Other citations open **Overview** when the meeting is ready, or **Scratchpad** otherwise. Answers show the scope, model, and number of meetings that contributed evidence, along with a **Privacy shield (UU PDP)** count when sensitive items were masked. **Clear** removes the conversation from this window. Closing the app also clears it.
