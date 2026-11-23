# Sub-project 3a: Meeting notes

**Date:** 2026-10-03
**Status:** Implemented
**Roadmap:** `2026-09-25-rebuild-roadmap-design.md` (§5 sub-project 3, §7 cloud option)
**Builds on:** `2026-09-27-desktop-app-design.md` (meeting library, export), `2026-09-26-core-pipeline-design.md` (OpenRouter client)

## 1. Purpose

The app turns a meeting into a per-speaker transcript, but the roadmap's goal ends at meeting notes. This sub-project generates structured notes (summary, decisions, action items, topics) from a finished transcript with an open-weight LLM, lets the user edit them, and includes them in the export.

Sub-project 3 of the roadmap is split into independent parts, each with its own spec, plan and implementation (user decision 2026-10-03):

| Part | Content |
|---|---|
| **3a** | Meeting notes (this spec) |
| 3b | Privacy (UU PDP): consent notice, retention and auto-delete of audio, deletion of derived data |
| 3c | Release: model download, macOS signing and notarization, auto-update |
| 3d | Windows: build and WASAPI loopback for system audio (missing from the roadmap so far) |

## 2. Scope

In scope:
- A `notes` module in `annotator-core` with an LLM interface and an OpenRouter implementation.
- CLI command `annotator notes`.
- Synthetic test transcripts, a model comparison tool, and a default model chosen by the user from a blind comparison.
- App: generate, show, edit and export notes per meeting.

Out of scope:
- Local LLM (llama.cpp) and map-reduce for long transcripts; added with the local engine later.
- Several note templates or free-form prompts (user decision: one fixed format first).
- Adding new items to the notes in the UI (editing and deleting only).
- Automatic regeneration after transcript edits or speaker renames.

## 3. Decisions (confirmed with the user)

| Topic | Decision |
|---|---|
| Format | One fixed structure: summary, decisions, action items (task, owner, due), topics with points |
| Language | Chosen per meeting: Indonesian or English; English terms used in the meeting stay as spoken |
| Trigger | A "Generate notes" button; no automatic generation |
| After generation | Editable in the app; included in Markdown, DOCX and JSON export; regenerating asks for confirmation when the notes were edited |
| Architecture | Core module plus CLI, structured JSON output (approach A) |
| Model choice | Compare four open-weight candidates on synthetic transcripts; the user picks the default from a blind side-by-side view |
| Test material | Synthetic transcripts written for this purpose, committed to the repo |
| Long transcripts | One LLM call; a clear error above about 100k tokens |

## 4. Design

### 4.1 `annotator-core`: module `notes`

```rust
pub enum NotesLang { Id, En }

pub struct Notes {
    pub lang: NotesLang,
    pub summary: String,
    pub decisions: Vec<String>,
    pub action_items: Vec<ActionItem>,
    pub topics: Vec<Topic>,
}
pub struct ActionItem { pub task: String, pub owner: Option<String>, pub due: Option<String> }
pub struct Topic { pub title: String, pub points: Vec<String> }

/// One transcript line as the LLM sees it; `speaker` is the display name.
pub struct Line { pub speaker: String, pub start: f64, pub text: String }

pub trait LlmEngine: Send + Sync {
    fn complete(&self, system: &str, user: &str) -> Result<String>;
    fn name(&self) -> String;
}

pub fn generate(lines: &[Line], lang: NotesLang, llm: &dyn LlmEngine) -> Result<Notes>;
```

- The caller resolves speaker labels to display names (the app from `speaker_names`, the CLI from the transcript as is).
- `generate` merges consecutive lines of the same speaker and renders them as `[mm:ss] Name: text`.
- The system prompt asks for:
  - notes in the chosen language, keeping English terms as spoken;
  - content taken only from the transcript;
  - an action-item owner only when the name appears in the transcript, and a due date only when one is stated; otherwise `null`;
  - a summary of 3 to 5 sentences;
  - JSON matching the schema above.
- The JSON object is extracted from the reply (code fences and surrounding text are tolerated) and validated with serde. On a parse failure, `generate` asks once more with the error message appended; a second failure is an error.
- The token count is estimated as characters / 3. Above 100,000 estimated tokens, `generate` fails before calling the LLM with an error naming the limit.
- `Notes` serializes to JSON with lowercase `lang` (`"id"`, `"en"`) and renders to Markdown with `Notes::to_markdown()`.

### 4.2 OpenRouter

- `OpenRouterLlm` calls `/chat/completions` with temperature 0.2. It reuses the existing HTTP client, API-key handling and retry of `asr/openrouter.rs`; shared parts move to a small common helper rather than being copied.
- New allowlist `NOTES_MODELS` of open-weight chat models and a `NOTES_MODEL` default. Until the comparison (§6) is done, the allowlist holds the four candidates and the default is the first.
- Token usage and cost are reported like the ASR usage line.

### 4.3 CLI

`annotator notes <transcript.json> [--lang id|en] [--model <id>] [--out <dir>]` reads a transcript JSON (the pipeline's schema), writes `<stem>.notes.json` and `<stem>.notes.md`, and prints the usage line. `--lang` defaults to `id`, `--model` to `NOTES_MODEL`.

### 4.4 App

**Storage:** `notes.json` in the meeting folder, holding `Notes` plus `model`, `created_at` and `edited: bool`. Deleting a meeting deletes its notes with the folder. Re-transcribing keeps the notes.

**Commands:**
- `generate_notes(id, lang)`, async:
  - loads the transcript, builds `Line`s with display names, calls `notes::generate`, saves `notes.json` with `edited: false` and returns it;
  - a second call for the same meeting while one runs is refused;
  - no cancellation in this version (one call takes about 10 to 60 s).
- `save_notes(id, notes)` saves an edit and sets `edited: true`.
- `get_meeting` also returns the notes when they exist.
- A missing API key or a failed request returns an error that the UI shows as a toast; the button stays available.

**UI** (English, like the rest of the app). A **Notes** panel above the transcript:
- Without notes: a language select (Indonesian, English; default Indonesian) and a **Generate notes** button; while running, "Generating notes…".
- With notes: sections Summary, Decisions, Action items (task, owner, due) and Topics, each editable in place like transcript text (saved on blur). Clearing an item deletes it.
- **Regenerate** reuses the language select; it asks for confirmation when `edited` is true.
- Renaming a speaker does not change existing notes; the user regenerates.

**Export:** Markdown and DOCX put a "Notes" section before the transcript; JSON gets a `notes` object. Without notes, exports are unchanged.

## 5. Error handling

| Case | Handling |
|---|---|
| No transcript yet | The Notes panel is hidden until the meeting is `ready` |
| No API key | Error toast with the same wording as for transcription |
| Network or HTTP error | Error toast after the existing retries; button stays available |
| Invalid JSON twice | Error toast: "The model returned notes in an unexpected format. Try again." |
| Transcript too long (>100k estimated tokens) | Error toast naming the limit; no request is sent |
| Empty transcript | Error toast; no request is sent |
| Model returns an owner not in the transcript | Kept as returned (the user can edit it); counted by the comparison tool (§6) |
| Slow or stuck provider | Each request times out after 300 s (180 s originally, see §8) and a timeout is reported, not retried, since each attempt is billed (changed 2026-11-17). Rate limits and server errors are still retried up to 4 attempts. There is no way to cancel; cancellation is added if the need shows up in practice |

## 6. Model comparison

**Material** (committed in `eval/notes/`): three synthetic transcripts in the pipeline's JSON schema, each with an `expected.json` listing the decisions and action items a correct summary must contain, each with keywords for matching:
1. Weekly sales meeting, about 20 minutes, four speakers, Indonesian with English terms; several decisions and action items with owners and due dates.
2. Project stand-up, about 10 minutes, mostly English; action items without a due date and one without a clear owner.
3. Messy meeting, about 25 minutes: off-topic chatter, a decision reversed later in the meeting, and ASR-style errors (numbers as digits, misspelled names).

**Candidates:** `qwen/qwen3-235b-a22b-2507`, `deepseek/deepseek-v3.2`, `google/gemma-4-31b-it`, `openai/gpt-oss-120b`.

**Tool** `eval/meeting_eval/notes.py` (run with `uv run python -m meeting_eval.notes --cli ../target/release/annotator`, needs `OPENROUTER_API_KEY`):
- Runs the CLI for every model × transcript with `--lang id`, plus transcript 2 with `--lang en`.
- Measures, per run:
  - valid JSON (the CLI succeeded);
  - recall of expected decisions and action items (an item counts as found when all its keywords appear in the matching section);
  - invented owners (owners not among the transcript's speaker names or names mentioned in the text);
  - latency and cost.
- Writes a table of these numbers and a blind side-by-side page (models labelled A to D, the mapping kept in a separate file).

**Choice:** the user reads the blind page (published as a private Artifact) and picks the best notes per transcript. The model picked most often becomes `NOTES_MODEL`; `NOTES_MODELS` keeps the winner and the runner-up. The numbers and the choice are recorded in §8.

## 7. Testing and rollout order

1. **Core and CLI** (unit tests with a `FakeLlm`, no network): line rendering and merging; JSON extraction from fenced or wrapped replies; one retry on invalid JSON, then an error; `null` fields and empty lists; the token limit; Markdown rendering; a model outside the allowlist is refused.
2. **Material and comparison tool** (pytest for matching and scoring, no network).
3. **Model choice** by the user (§6).
4. **App** (unit tests): `notes.json` save and load; lines built with renamed speakers; Markdown, DOCX and JSON export with and without notes.
5. **Manual check in the app:** generate notes for a recorded meeting in Indonesian and English, edit an item, regenerate with confirmation, export to Markdown and DOCX.

## 8. As built

**Model comparison (2026-10-03).** `meeting_eval.notes` ran each candidate once per transcript and language. Every run returned valid notes, with no invented owners. Recall is found/expected; cost is per run, from OpenRouter's list prices.

| transcript | lang | model | decisions | action items | s | $ |
|---|---|---|---|---|---|---|
| sales-weekly | id | qwen3-235b-a22b-2507 | 3/3 | 4/4 | 37.9 | 0.0012 |
| sales-weekly | id | deepseek-v3.2 | 3/3 | 3/4 | 60.8 | 0.0022 |
| sales-weekly | id | gemma-4-31b-it | 3/3 | 4/4 | 6.9 | 0.0009 |
| sales-weekly | id | gpt-oss-120b | 3/3 | 3/4 | 49.8 | 0.0007 |
| standup | id | qwen3-235b-a22b-2507 | 2/2 | 3/3 | 29.5 | 0.0005 |
| standup | id | deepseek-v3.2 | 2/2 | 2/3 | 23.3 | 0.0011 |
| standup | id | gemma-4-31b-it | 2/2 | 3/3 | 21.7 | 0.0005 |
| standup | id | gpt-oss-120b | 2/2 | 3/3 | 10.5 | 0.0004 |
| standup | en | qwen3-235b-a22b-2507 | 2/2 | 3/3 | 16.4 | 0.0006 |
| standup | en | deepseek-v3.2 | 2/2 | 2/3 | 14.7 | 0.0010 |
| standup | en | gemma-4-31b-it | 2/2 | 3/3 | 8.5 | 0.0005 |
| standup | en | gpt-oss-120b | 2/2 | 3/3 | 10.4 | 0.0004 |
| messy | id | qwen3-235b-a22b-2507 | 2/2 | 3/3 | 49.8 | 0.0011 |
| messy | id | deepseek-v3.2 | 2/2 | 3/3 | 38.4 | 0.0024 |
| messy | id | gemma-4-31b-it | 2/2 | 3/3 | 9.4 | 0.0010 |
| messy | id | gpt-oss-120b | 2/2 | 3/3 | 6.8 | 0.0007 |

**Choice (user decision 2026-10-03).** The blind page was published, but the user chose by benchmark instead of by reading: "take the one with the best intelligence benchmark". On the Artificial Analysis Intelligence Index v4.3.2 (checked 2026-10-03): DeepSeek V3.2 (reasoning) 21, Gemma 4 31B (reasoning) 15, gpt-oss-120b (high) 12, Qwen3 235B A22B 2507 (instruct) 12. `NOTES_MODEL` is `deepseek/deepseek-v3.2`; `NOTES_MODELS` holds it and the runner-up `google/gemma-4-31b-it`. Two caveats: the index score is for DeepSeek's reasoning mode, which the notes request did not enable at first (it does since 2026-10-04, see below); and in this comparison DeepSeek missed one action item in two of the four runs and was the slowest and most expensive (still under $0.003 per meeting).

**Deviations from §4 and §5 (as built):**
- There is no `Line` type. `notes::generate` takes transcript segments whose `speaker` already holds the display name (the app passes `library::named`, the CLI the file as is).
- `generate_notes` runs the blocking OpenRouter client on a blocking thread (`spawn_blocking`). On an async worker it panics in debug builds, which left the button stuck on "Generating notes…" (found in the final review). The busy marker is released by a drop guard, however the call ends.
- Error wording: a second unreadable reply shows "The model returned notes in an unexpected format. Try again." (the parser detail goes to stderr); empty and too-long transcripts show a capitalised sentence without the `notes:` prefix; network and HTTP errors keep the OpenRouter message, with any echoed response body cut to 200 characters. Without an API key the app says "Notes need an OpenRouter API key (OPENROUTER_API_KEY)." (transcription has no such error to match, because it falls back to the local engine).
- An unreadable `notes.json` is ignored (logged to stderr), so it cannot hide the transcript or block export.
- The notes are hidden while (re)generating, so edits cannot be made and then silently overwritten.
- Follow-up (2026-10-04): `MeetingDetail.notes_busy` says whether notes are being generated, and `generate_notes` emits `notes-done` (the meeting id) after clearing its busy mark. A pane reopened during generation shows "Generating notes…" and reloads the meeting on the event, so notes made while the user was elsewhere appear.
- Follow-up (2026-11-18): notes and a final pass for the same meeting refuse each other, because a pass that finished during generation left notes from the old transcript saved as current (#29). The busy mark lives in the job queue (`Jobs::begin_notes`), behind the same lock as the queue, and "Transcribe again" is disabled while notes are being generated.
- `eval/meeting_eval/notes.py` still lists the four candidates; re-running the comparison above needs them back on `NOTES_MODELS`.

**Reasoning (user decision 2026-10-04).** DeepSeek V3.2 with OpenRouter's `reasoning: {"enabled": true}` against without, two runs each on the four transcript/language pairs above (8 runs per mode):

| Mode | Decisions | Action items | Invented owners | Mean time | Mean cost |
|---|---|---|---|---|---|
| plain | 18/18 | 21/26 | 0 | 61 s | $0.0017 |
| reasoning | 18/18 | 24/26 | 0 | 67 s | $0.0024 |

Reasoning recovered the standup action items plain mode missed; sales-weekly missed one action item in both modes. Times varied from 17 to 250 s in both modes. `NOTES_REASONING` is now `true` for the app and the CLI default (`annotator notes --reasoning false` turns it off), and the notes request timeout went from 180 to 300 s because one reasoning run took 161 s.

**Manual check in the app (2026-10-03, debug bundle of 6632c63):** the user reported a pass. Notes were generated in Indonesian and English (meetings `1791011232838` and `1791010533624`, model `deepseek/deepseek-v3.2`), an item was edited and one cleared, Regenerate asked for confirmation after the edit, and the Markdown and Word exports showed the notes before the transcript.
