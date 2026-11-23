# Meeting notes implementation plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Generate structured, editable meeting notes (summary, decisions, action items, topics) from a finished transcript with an open-weight LLM on OpenRouter, in the CLI and the app, and pick the default model from a blind comparison.

**Architecture:** A new `annotator-core` module `notes` defines `Notes`, an `LlmEngine` trait and `generate()`. An OpenRouter chat implementation shares one HTTP client (key, retries, usage) with the existing speech engine, which moves into `core/annotator-core/src/openrouter.rs`. The CLI gets `annotator notes`, which an eval tool runs over synthetic transcripts to compare models. The app stores `notes.json` per meeting, adds two commands and a Notes panel above the transcript, and includes the notes in exports.

**Tech Stack:** Rust (`annotator-core`, `annotator-cli`, Tauri 2 app), React + TypeScript, Python 3 via `uv` for `eval/`.

**Spec:** `docs/superpowers/specs/2026-10-03-meeting-notes-design.md`

**Deviation from the spec (deliberate):** the spec's `Line` type is dropped. `notes::generate` takes `&[Segment]`; callers pass segments whose `speaker` already holds the display name (the app via `library::named`, the CLI as the file has it). Record this in spec §8 in Task 12.

**Environment notes:**
- Rust tools: `export PATH="/opt/homebrew/opt/rustup/bin:$PATH"` before `cargo`.
- Python only through `uv` from `eval/` (`uv run pytest`, `uv run python -m ...`). Never `python`/`pip`.
- Branch: `feat/meeting-notes`.
- Subagents cannot run `git commit`. They `git add` the listed files and report, and the controller commits. Every commit message ends with:
  ```
  Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>
  Claude-Session: https://claude.ai/code/session_01YBMHPbc9gAsU7LfMfuEwER
  ```
- The OpenRouter key is in `~/Library/Application Support/meeting-annotator/.env`. Load it without printing it: `set -a; . "$HOME/Library/Application Support/meeting-annotator/.env"; set +a`. Never echo, log or commit it.

## File structure

| File | Change | Responsibility |
|---|---|---|
| `core/annotator-core/src/openrouter.rs` | Create | Shared OpenRouter HTTP client: key check, retries, token usage |
| `core/annotator-core/src/asr/openrouter.rs` | Modify | Speech engine uses the shared client |
| `core/annotator-core/src/notes/mod.rs` | Create | `Notes`, `NotesLang`, `LlmEngine`, `generate`, `transcript_text`, Markdown |
| `core/annotator-core/src/notes/openrouter.rs` | Create | `OpenRouterLlm`, `NOTES_MODELS`, `NOTES_MODEL` |
| `core/annotator-core/src/error.rs` | Modify | `Error::Notes` |
| `core/annotator-core/src/lib.rs` | Modify | `pub mod notes; pub mod openrouter;` |
| `core/annotator-core/src/transcript.rs` | Modify | `Transcript::from_json` |
| `core/annotator-cli/src/main.rs` | Modify | `annotator notes` |
| `eval/notes/*.json` | Create | Three synthetic transcripts and their `expected` keys |
| `eval/meeting_eval/notes.py` | Create | Model comparison tool |
| `eval/tests/test_notes.py` | Create | Tests for matching and scoring |
| `app/src-tauri/src/library.rs` | Modify | `StoredNotes`, `save_notes`, `load_notes`, `edit_notes` |
| `app/src-tauri/src/commands.rs` | Modify | `generate_notes`, `save_notes`, notes in `MeetingDetail` and export |
| `app/src-tauri/src/lib.rs` | Modify | `AppState.notes_busy`, register commands |
| `app/src-tauri/src/export.rs` | Modify | Notes in Markdown, JSON and Word |
| `app/src/api.ts` | Modify | Notes types and commands |
| `app/src/strings.ts` | Modify | Notes strings |
| `app/src/components/NotesPanel.tsx` | Create | Notes panel: generate, show, edit |
| `app/src/components/TranscriptPane.tsx` | Modify | Show `NotesPanel` above the transcript |
| `app/src/styles.css` | Modify | Notes panel styles |

---

### Task 1: Shared OpenRouter client

This is a behaviour-preserving refactor. The existing tests in `asr/openrouter.rs` must pass unchanged before and after.

**Files:**
- Create: `core/annotator-core/src/openrouter.rs`
- Modify: `core/annotator-core/src/asr/openrouter.rs`, `core/annotator-core/src/lib.rs`

- [ ] **Step 1: Record the baseline**

Run: `export PATH="/opt/homebrew/opt/rustup/bin:$PATH"; cargo test -p annotator-core openrouter 2>&1 | grep "test result"`
Expected: `ok. N passed; 0 failed` (note N).

- [ ] **Step 2: Create the shared client**

`core/annotator-core/src/openrouter.rs`:

```rust
//! HTTP client shared by the OpenRouter engines (speech and notes): API key, retries, usage.

use std::sync::atomic::{AtomicU64, Ordering};
use std::thread::sleep;
use std::time::Duration;

use serde_json::Value;

use crate::{Error, Result};

pub const DEFAULT_BASE_URL: &str = "https://openrouter.ai/api/v1";
pub const MAX_ATTEMPTS: u32 = 4;
const MAX_RETRY_AFTER: Duration = Duration::from_secs(30);

pub(crate) struct Client {
    http: reqwest::blocking::Client,
    base_url: String,
    api_key: String,
    backoff: Duration,
    prompt_tokens: AtomicU64,
    completion_tokens: AtomicU64,
}

impl Client {
    pub(crate) fn new(api_key: &str, timeout: Duration) -> Result<Self> {
        if api_key.trim().is_empty() {
            return Err(Error::OpenRouter(
                "OPENROUTER_API_KEY is not set (see .env.example)".into(),
            ));
        }
        let http = reqwest::blocking::Client::builder()
            .timeout(timeout)
            .build()
            .map_err(|e| Error::OpenRouter(e.to_string()))?;
        Ok(Self {
            http,
            base_url: DEFAULT_BASE_URL.into(),
            api_key: api_key.trim().into(),
            backoff: Duration::from_secs(2),
            prompt_tokens: AtomicU64::new(0),
            completion_tokens: AtomicU64::new(0),
        })
    }

    /// Overrides the API base URL; only meant for pointing tests at a mock server.
    pub(crate) fn with_base_url(mut self, url: &str) -> Self {
        self.base_url = url.trim_end_matches('/').into();
        self
    }

    pub(crate) fn with_backoff(mut self, backoff: Duration) -> Self {
        self.backoff = backoff;
        self
    }

    /// Prompt and completion tokens over all successful calls.
    pub(crate) fn tokens(&self) -> (u64, u64) {
        (
            self.prompt_tokens.load(Ordering::Relaxed),
            self.completion_tokens.load(Ordering::Relaxed),
        )
    }

    /// POSTs `body` to `path` and returns the string at JSON pointer `text_at`, retrying rate
    /// limits, timeouts and server errors up to `MAX_ATTEMPTS` times.
    pub(crate) fn call(&self, path: &str, text_at: &str, body: &Value) -> Result<String> {
        let mut last = String::new();
        let mut wait = None;
        for attempt in 0..MAX_ATTEMPTS {
            if attempt > 0 {
                sleep(wait.take().unwrap_or(self.backoff * 2u32.pow(attempt - 1)));
            }
            match self.attempt(path, text_at, body)? {
                Attempt::Done {
                    text,
                    prompt_tokens,
                    completion_tokens,
                } => {
                    self.prompt_tokens
                        .fetch_add(prompt_tokens, Ordering::Relaxed);
                    self.completion_tokens
                        .fetch_add(completion_tokens, Ordering::Relaxed);
                    return Ok(text);
                }
                Attempt::Retry {
                    message,
                    retry_after,
                } => {
                    last = message;
                    wait = retry_after;
                }
            }
        }
        Err(Error::OpenRouter(format!(
            "gave up after {MAX_ATTEMPTS} attempts: {last}"
        )))
    }

    fn attempt(&self, path: &str, text_at: &str, body: &Value) -> Result<Attempt> {
        // MOVE HERE the body of the current `OpenRouterEngine::attempt` from
        // `asr/openrouter.rs`, with these changes only:
        // - drop the `let (path, text_at) = if self.is_transcription() { ... }` line
        //   (they are now parameters);
        // - `self.client.post(...)` becomes `self.http.post(...)`;
        // - in `Attempt::Done`, `text` is `s.to_owned()` (no trimming or cleaning here:
        //   the caller does that).
        // Everything else (error body on 200, token fallback, retry rules) stays as is.
    }
}

// MOVE HERE unchanged from `asr/openrouter.rs`: `fn retry_after_header` and `enum Attempt`.
```

The two `MOVE HERE` comments are instructions, not code to keep. Replace them with the moved code. Do not leave the comments in the file.

- [ ] **Step 3: Make the speech engine use it**

In `core/annotator-core/src/asr/openrouter.rs`:
- Delete `DEFAULT_BASE_URL`, `MAX_ATTEMPTS`, `MAX_RETRY_AFTER`, `fn attempt`, `fn retry_after_header` and `enum Attempt`. Add `pub use crate::openrouter::{DEFAULT_BASE_URL, MAX_ATTEMPTS};` so existing paths and tests keep working, plus `use crate::openrouter::Client;`.
- Replace the struct and its first `impl` with:

```rust
pub struct OpenRouterEngine {
    client: Client,
    model: String,
    audio_samples_sent: AtomicUsize,
}

impl OpenRouterEngine {
    pub fn new(model: &str, api_key: &str) -> Result<Self> {
        if !ALLOWED_MODELS.contains(&model) && !TRANSCRIPTION_MODELS.contains(&model) {
            return Err(Error::OpenRouter(format!(
                "model '{model}' is not on the open-weight allowlist: {}, {}",
                TRANSCRIPTION_MODELS.join(", "),
                ALLOWED_MODELS.join(", ")
            )));
        }
        Ok(Self {
            client: Client::new(api_key, Duration::from_secs(60))?,
            model: model.into(),
            audio_samples_sent: AtomicUsize::new(0),
        })
    }

    /// Overrides the API base URL; only meant for pointing tests at a mock server.
    pub fn with_base_url(mut self, url: &str) -> Self {
        self.client = self.client.with_base_url(url);
        self
    }

    pub fn with_backoff(mut self, backoff: Duration) -> Self {
        self.client = self.client.with_backoff(backoff);
        self
    }

    pub fn usage(&self) -> Usage {
        let (prompt_tokens, completion_tokens) = self.client.tokens();
        Usage {
            audio_seconds: self.audio_samples_sent.load(Ordering::Relaxed) as f64
                / SAMPLE_RATE as f64,
            prompt_tokens,
            completion_tokens,
        }
    }

    fn is_transcription(&self) -> bool {
        TRANSCRIPTION_MODELS.contains(&self.model.as_str())
    }
}
```

- Replace `AsrEngine::transcribe` with:

```rust
    fn transcribe(&self, clip: &[f32], opts: &AsrOptions) -> Result<String> {
        // Counted once per call, not per HTTP attempt: retries resend the same audio.
        self.audio_samples_sent
            .fetch_add(clip.len(), Ordering::Relaxed);
        let wav = wav_bytes_16k(clip);
        if self.is_transcription() {
            let body = transcription_body(&self.model, opts, &wav);
            Ok(self
                .client
                .call("audio/transcriptions", "/text", &body)?
                .trim()
                .to_owned())
        } else {
            let body = request_body(&self.model, &instruction(opts), &wav);
            Ok(clean_output(&self.client.call(
                "chat/completions",
                "/choices/0/message/content",
                &body,
            )?))
        }
    }
```

- Fix imports: keep `std::sync::atomic::{AtomicUsize, Ordering}` and `std::time::Duration`; remove `AtomicU64` and `std::thread::sleep` if now unused. Keep everything else in the file (constants, `Usage`, body builders, `clean_output`, tests) unchanged.

In `core/annotator-core/src/lib.rs`, add `pub mod openrouter;` in alphabetical order.

- [ ] **Step 4: Run the tests and clippy**

Run: `cargo test -p annotator-core openrouter 2>&1 | grep "test result"` and `cargo clippy -p annotator-core --all-targets 2>&1 | grep -E "^(warning|error)"`
Expected: same N as Step 1, all passing; no clippy output.

- [ ] **Step 5: Stage**

```bash
git add core/annotator-core/src/openrouter.rs core/annotator-core/src/asr/openrouter.rs core/annotator-core/src/lib.rs
```
Commit message: `refactor(core): share the OpenRouter HTTP client between engines`

---

### Task 2: `notes` module

**Files:**
- Create: `core/annotator-core/src/notes/mod.rs`
- Modify: `core/annotator-core/src/error.rs`, `core/annotator-core/src/lib.rs`, `core/annotator-core/src/transcript.rs`

- [ ] **Step 1: Add the error variant, the module and `Transcript::from_json`**

`error.rs`, after `OpenRouter`:
```rust
    #[error("notes: {0}")]
    Notes(String),
```

`lib.rs`: add `pub mod notes;` in alphabetical order.

`transcript.rs`, inside `impl Transcript`, after `to_json`:
```rust
    pub fn from_json(text: &str) -> serde_json::Result<Self> {
        serde_json::from_str(text)
    }
```
and in its test module:
```rust
    #[test]
    fn json_roundtrips() {
        let t = Transcript {
            version: SCHEMA_VERSION,
            audio: AudioInfo { inputs: vec!["a.wav".into()], duration_s: 1.0 },
            engine: EngineInfo { asr: "x".into(), diarizer: "y".into() },
            segments: vec![seg("spk0", 0.0, 1.0, "halo")],
        };
        assert_eq!(Transcript::from_json(&t.to_json()).unwrap(), t);
    }
```

- [ ] **Step 2: Write the module with failing tests**

`core/annotator-core/src/notes/mod.rs` with the types, the signatures and the tests below; give `generate`, `transcript_text`, `system_prompt`, `parse_reply` and `Notes::to_markdown` the body `todo!()` for now.

```rust
//! Meeting notes from a transcript with an LLM (spec 2026-10-03-meeting-notes-design.md).

use serde::{Deserialize, Serialize};

use crate::transcript::{Segment, format_timestamp};
use crate::{Error, Result};

/// Prompts above this many estimated tokens are refused; map-reduce comes with the local engine.
pub const MAX_PROMPT_TOKENS: usize = 100_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum NotesLang {
    Id,
    En,
}

impl NotesLang {
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "id" => Some(Self::Id),
            "en" => Some(Self::En),
            _ => None,
        }
    }

    fn name(self) -> &'static str {
        match self {
            Self::Id => "Indonesian",
            Self::En => "English",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Notes {
    pub lang: NotesLang,
    pub summary: String,
    pub decisions: Vec<String>,
    pub action_items: Vec<ActionItem>,
    pub topics: Vec<Topic>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ActionItem {
    pub task: String,
    pub owner: Option<String>,
    pub due: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Topic {
    pub title: String,
    #[serde(default)]
    pub points: Vec<String>,
}

pub trait LlmEngine: Send + Sync {
    fn complete(&self, system: &str, user: &str) -> Result<String>;
    fn name(&self) -> String;
}

/// The model's reply: `Notes` without `lang`, which `generate` sets.
#[derive(Deserialize)]
struct Reply {
    summary: String,
    #[serde(default)]
    decisions: Vec<String>,
    #[serde(default)]
    action_items: Vec<ActionItem>,
    #[serde(default)]
    topics: Vec<Topic>,
}

/// Writes notes for `segments`, whose `speaker` holds the display name. Asks once more when
/// the first reply is not valid JSON.
pub fn generate(segments: &[Segment], lang: NotesLang, llm: &dyn LlmEngine) -> Result<Notes> {
    todo!()
}

/// One `[mm:ss] Name: text` line per run of consecutive segments of one speaker.
pub fn transcript_text(segments: &[Segment]) -> String {
    todo!()
}

fn system_prompt(lang: NotesLang) -> String {
    todo!()
}

/// Reads the first `{` to the last `}` of `reply`, so code fences and chatter around it pass.
fn parse_reply(reply: &str) -> std::result::Result<Reply, String> {
    todo!()
}

impl Notes {
    /// Section headings in the notes' language: summary, decisions, action items, topics.
    pub fn headings(&self) -> [&'static str; 4] {
        match self.lang {
            NotesLang::Id => ["Ringkasan", "Keputusan", "Action item", "Topik"],
            NotesLang::En => ["Summary", "Decisions", "Action items", "Topics"],
        }
    }

    pub fn to_json(&self) -> String {
        serde_json::to_string_pretty(self).expect("notes are always serializable")
    }

    /// `##` sections; empty lists are left out.
    pub fn to_markdown(&self) -> String {
        todo!()
    }
}

impl ActionItem {
    /// "task — owner, due" with only the known parts.
    pub fn line(&self) -> String {
        let who_when: Vec<&str> = [self.owner.as_deref(), self.due.as_deref()]
            .into_iter()
            .flatten()
            .collect();
        if who_when.is_empty() {
            self.task.clone()
        } else {
            format!("{} — {}", self.task, who_when.join(", "))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    /// Returns the queued replies in order and records every (system, user) pair.
    struct FakeLlm {
        replies: Mutex<Vec<String>>,
        calls: Mutex<Vec<(String, String)>>,
    }

    impl FakeLlm {
        fn new(replies: &[&str]) -> Self {
            Self {
                replies: Mutex::new(replies.iter().map(|r| r.to_string()).collect()),
                calls: Mutex::new(Vec::new()),
            }
        }
        fn calls(&self) -> Vec<(String, String)> {
            self.calls.lock().unwrap().clone()
        }
    }

    impl LlmEngine for FakeLlm {
        fn complete(&self, system: &str, user: &str) -> Result<String> {
            self.calls
                .lock()
                .unwrap()
                .push((system.to_owned(), user.to_owned()));
            let mut replies = self.replies.lock().unwrap();
            if replies.is_empty() {
                return Err(Error::Notes("no reply queued".into()));
            }
            Ok(replies.remove(0))
        }
        fn name(&self) -> String {
            "fake".into()
        }
    }

    fn seg(speaker: &str, start: f64, text: &str) -> Segment {
        Segment {
            speaker: speaker.into(),
            start,
            end: start + 1.0,
            text: text.into(),
        }
    }

    const REPLY: &str = r#"{"summary": "Tim membahas promo.",
        "decisions": ["Promo mulai 1 November"],
        "action_items": [{"task": "Kirim deck", "owner": "Budi", "due": "Jumat"}],
        "topics": [{"title": "Promo", "points": ["Paket Hemat"]}]}"#;

    #[test]
    fn transcript_text_merges_consecutive_lines_of_one_speaker() {
        let text = transcript_text(&[
            seg("Rina", 0.0, "Halo semua."),
            seg("Rina", 2.0, " Kita mulai. "),
            seg("Budi", 65.0, "Oke."),
            seg("Budi", 66.0, "   "),
            seg("Rina", 70.0, "Lanjut."),
        ]);
        assert_eq!(
            text,
            "[00:00] Rina: Halo semua. Kita mulai.\n[01:05] Budi: Oke.\n[01:10] Rina: Lanjut."
        );
    }

    #[test]
    fn generate_reads_fenced_json_and_sets_the_language() {
        let llm = FakeLlm::new(&[&format!("Here you go:\n```json\n{REPLY}\n```")]);
        let notes = generate(&[seg("Budi", 0.0, "Saya kirim deck Jumat.")], NotesLang::Id, &llm).unwrap();
        assert_eq!(notes.lang, NotesLang::Id);
        assert_eq!(notes.decisions, ["Promo mulai 1 November"]);
        assert_eq!(notes.action_items[0].owner.as_deref(), Some("Budi"));
        let calls = llm.calls();
        assert_eq!(calls.len(), 1);
        assert!(calls[0].0.contains("Indonesian"), "{}", calls[0].0);
        assert!(calls[0].1.contains("[00:00] Budi: Saya kirim deck Jumat."), "{}", calls[0].1);
    }

    #[test]
    fn generate_asks_again_once_after_an_unreadable_reply() {
        let llm = FakeLlm::new(&["Sorry, I cannot.", REPLY]);
        let notes = generate(&[seg("Rina", 0.0, "Halo.")], NotesLang::En, &llm).unwrap();
        assert_eq!(notes.lang, NotesLang::En);
        let calls = llm.calls();
        assert_eq!(calls.len(), 2);
        assert!(calls[0].0.contains("English"));
        assert!(calls[1].1.contains("could not be read as JSON"), "{}", calls[1].1);
    }

    #[test]
    fn generate_fails_after_two_unreadable_replies() {
        let llm = FakeLlm::new(&["nope", "{\"summary\": 3}"]);
        let err = generate(&[seg("Rina", 0.0, "Halo.")], NotesLang::Id, &llm).unwrap_err();
        assert!(err.to_string().contains("unexpected format"), "{err}");
    }

    #[test]
    fn missing_lists_and_nulls_become_defaults() {
        let llm = FakeLlm::new(&[
            r#"{"summary": "S", "action_items": [{"task": "T", "owner": null}], "topics": [{"title": "X"}]}"#,
        ]);
        let notes = generate(&[seg("Rina", 0.0, "Halo.")], NotesLang::Id, &llm).unwrap();
        assert!(notes.decisions.is_empty());
        assert_eq!(notes.action_items[0], ActionItem { task: "T".into(), owner: None, due: None });
        assert!(notes.topics[0].points.is_empty());
    }

    #[test]
    fn empty_and_too_long_transcripts_are_refused_without_a_call() {
        let llm = FakeLlm::new(&[REPLY]);
        let err = generate(&[seg("Rina", 0.0, "  ")], NotesLang::Id, &llm).unwrap_err();
        assert!(err.to_string().contains("empty"), "{err}");
        let long = "kata ".repeat(70_000); // 350,000 chars, about 116,000 tokens
        let err = generate(&[seg("Rina", 0.0, &long)], NotesLang::Id, &llm).unwrap_err();
        assert!(err.to_string().contains("too long"), "{err}");
        assert!(llm.calls().is_empty());
    }

    #[test]
    fn markdown_lists_sections_and_skips_empty_ones() {
        let notes = Notes {
            lang: NotesLang::Id,
            summary: "Ringkas.".into(),
            decisions: vec![],
            action_items: vec![
                ActionItem { task: "Kirim deck".into(), owner: Some("Budi".into()), due: Some("Jumat".into()) },
                ActionItem { task: "Cek SSL".into(), owner: None, due: None },
            ],
            topics: vec![Topic { title: "Promo".into(), points: vec!["Paket Hemat".into()] }],
        };
        assert_eq!(
            notes.to_markdown(),
            "## Ringkasan\n\nRingkas.\n\n## Action item\n\n- Kirim deck — Budi, Jumat\n- Cek SSL\n\n## Topik\n\n### Promo\n\n- Paket Hemat\n"
        );
    }
}
```

- [ ] **Step 3: Run the tests to see them fail**

Run: `cargo test -p annotator-core notes:: 2>&1 | grep -E "test result|panicked" | head`
Expected: FAIL (`not yet implemented` panics); `json_roundtrips` passes.

- [ ] **Step 4: Implement**

Replace the `todo!()` bodies:

```rust
pub fn generate(segments: &[Segment], lang: NotesLang, llm: &dyn LlmEngine) -> Result<Notes> {
    let text = transcript_text(segments);
    if text.is_empty() {
        return Err(Error::Notes("the transcript is empty".into()));
    }
    // About three characters per token for Indonesian and English text.
    let tokens = text.chars().count() / 3;
    if tokens > MAX_PROMPT_TOKENS {
        return Err(Error::Notes(format!(
            "the transcript is too long for notes (about {tokens} tokens, limit {MAX_PROMPT_TOKENS})"
        )));
    }
    let system = system_prompt(lang);
    let user = format!("Transcript:\n{text}");
    let reply = match parse_reply(&llm.complete(&system, &user)?) {
        Ok(reply) => reply,
        Err(e) => {
            let again = format!(
                "{user}\n\nYour previous reply could not be read as JSON ({e}). Reply with the JSON object only."
            );
            parse_reply(&llm.complete(&system, &again)?).map_err(|e| {
                Error::Notes(format!("the model returned notes in an unexpected format: {e}"))
            })?
        }
    };
    Ok(Notes {
        lang,
        summary: reply.summary,
        decisions: reply.decisions,
        action_items: reply.action_items,
        topics: reply.topics,
    })
}

pub fn transcript_text(segments: &[Segment]) -> String {
    let mut lines: Vec<String> = Vec::new();
    let mut last: Option<&str> = None;
    for seg in segments {
        let text = seg.text.trim();
        if text.is_empty() {
            continue;
        }
        if last == Some(seg.speaker.as_str())
            && let Some(line) = lines.last_mut()
        {
            line.push(' ');
            line.push_str(text);
        } else {
            lines.push(format!("[{}] {}: {text}", format_timestamp(seg.start), seg.speaker));
            last = Some(seg.speaker.as_str());
        }
    }
    lines.join("\n")
}

fn system_prompt(lang: NotesLang) -> String {
    format!(
        "You write meeting notes from a transcript. Reply with one JSON object and nothing else:\n\
         {{\"summary\": string, \"decisions\": [string], \
         \"action_items\": [{{\"task\": string, \"owner\": string or null, \"due\": string or null}}], \
         \"topics\": [{{\"title\": string, \"points\": [string]}}]}}\n\
         Rules:\n\
         - Write in {}. Keep English terms as the speakers used them.\n\
         - Use only what the transcript says. Do not invent facts, names or dates.\n\
         - summary: 3 to 5 sentences.\n\
         - decisions: what the meeting agreed on. If a decision was changed later, give only the final one.\n\
         - action_items: owner only if that person is named in the transcript, else null; \
         due only if a deadline is stated, else null.\n\
         - topics: the main subjects in the order discussed, each with its key points.\n\
         - Use empty lists when there is nothing to report.",
        lang.name()
    )
}

fn parse_reply(reply: &str) -> std::result::Result<Reply, String> {
    let (Some(start), Some(end)) = (reply.find('{'), reply.rfind('}')) else {
        return Err("no JSON object in the reply".into());
    };
    if end < start {
        return Err("no JSON object in the reply".into());
    }
    serde_json::from_str(&reply[start..=end]).map_err(|e| e.to_string())
}
```

and in `impl Notes`:

```rust
    pub fn to_markdown(&self) -> String {
        let [summary, decisions, actions, topics] = self.headings();
        let mut out = format!("## {summary}\n\n{}\n", self.summary.trim());
        if !self.decisions.is_empty() {
            out.push_str(&format!("\n## {decisions}\n\n"));
            for d in &self.decisions {
                out.push_str(&format!("- {d}\n"));
            }
        }
        if !self.action_items.is_empty() {
            out.push_str(&format!("\n## {actions}\n\n"));
            for a in &self.action_items {
                out.push_str(&format!("- {}\n", a.line()));
            }
        }
        if !self.topics.is_empty() {
            out.push_str(&format!("\n## {topics}\n"));
            for t in &self.topics {
                out.push_str(&format!("\n### {}\n\n", t.title));
                for p in &t.points {
                    out.push_str(&format!("- {p}\n"));
                }
            }
        }
        out
    }
```

- [ ] **Step 5: Run the tests and clippy**

Run: `cargo test -p annotator-core 2>&1 | grep -E "test result|FAILED"` and `cargo clippy -p annotator-core --all-targets 2>&1 | grep -E "^(warning|error)"`
Expected: all pass; no clippy output. Run `cargo fmt -p annotator-core` (the test code above is not rustfmt-formatted).

- [ ] **Step 6: Stage**

```bash
git add core/annotator-core/src/notes/mod.rs core/annotator-core/src/error.rs core/annotator-core/src/lib.rs core/annotator-core/src/transcript.rs
```
Commit message: `feat(core): generate meeting notes from a transcript with an LLM`

---

### Task 3: OpenRouter LLM for notes

**Files:**
- Create: `core/annotator-core/src/notes/openrouter.rs`
- Modify: `core/annotator-core/src/notes/mod.rs` (add `pub mod openrouter;` below the module doc comment)

- [ ] **Step 1: Write the failing tests**

`core/annotator-core/src/notes/openrouter.rs` with the API below, `todo!()` in `new`, `complete` and `chat_body`, and these tests:

```rust
//! Notes through OpenRouter's chat completions, open-weight models only.

use std::time::Duration;

use serde_json::{Value, json};

use super::LlmEngine;
use crate::openrouter::Client;
use crate::{Error, Result};

/// Open-weight chat models allowed for notes (checked 2026-10-03). The comparison in spec §6
/// picks the default; changing this list is a code change.
pub const NOTES_MODELS: &[&str] = &[
    "qwen/qwen3-235b-a22b-2507",
    "deepseek/deepseek-v3.2",
    "google/gemma-4-31b-it",
    "openai/gpt-oss-120b",
];
pub const NOTES_MODEL: &str = "qwen/qwen3-235b-a22b-2507";
/// One call writes a whole meeting's notes, which takes far longer than a speech clip.
const TIMEOUT: Duration = Duration::from_secs(180);

pub struct OpenRouterLlm {
    client: Client,
    model: String,
}

impl OpenRouterLlm {
    pub fn new(model: &str, api_key: &str) -> Result<Self> {
        todo!()
    }

    /// Overrides the API base URL; only meant for pointing tests at a mock server.
    pub fn with_base_url(mut self, url: &str) -> Self {
        self.client = self.client.with_base_url(url);
        self
    }

    pub fn with_backoff(mut self, backoff: Duration) -> Self {
        self.client = self.client.with_backoff(backoff);
        self
    }

    /// Prompt and completion tokens so far.
    pub fn tokens(&self) -> (u64, u64) {
        self.client.tokens()
    }
}

pub fn chat_body(model: &str, system: &str, user: &str) -> Value {
    todo!()
}

impl LlmEngine for OpenRouterLlm {
    fn complete(&self, system: &str, user: &str) -> Result<String> {
        todo!()
    }

    fn name(&self) -> String {
        format!("openrouter:{}", self.model)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use httpmock::prelude::*;

    #[test]
    fn only_allowlisted_models_and_a_key_are_accepted() {
        assert!(matches!(
            OpenRouterLlm::new("openai/gpt-4o", "k"),
            Err(Error::OpenRouter(_))
        ));
        assert!(matches!(
            OpenRouterLlm::new(NOTES_MODEL, " "),
            Err(Error::OpenRouter(_))
        ));
        assert!(NOTES_MODELS.contains(&NOTES_MODEL));
        assert!(OpenRouterLlm::new(NOTES_MODEL, "k").is_ok());
    }

    #[test]
    fn sends_system_and_user_messages_and_returns_the_content() {
        let server = MockServer::start();
        let m = server.mock(|when, then| {
            when.method(POST)
                .path("/chat/completions")
                .header("authorization", "Bearer test-key")
                .json_body_includes(r#"{"model":"qwen/qwen3-235b-a22b-2507","temperature":0.2}"#)
                .json_body_includes(r#"{"messages":[{"role":"system","content":"SYS"},{"role":"user","content":"USER"}]}"#);
            then.status(200).json_body(json!({
                "choices": [{"message": {"role": "assistant", "content": "{\"summary\": \"x\"}"}}],
                "usage": {"prompt_tokens": 100, "completion_tokens": 20}
            }));
        });
        let llm = OpenRouterLlm::new(NOTES_MODEL, "test-key")
            .unwrap()
            .with_base_url(&server.base_url())
            .with_backoff(Duration::ZERO);
        assert_eq!(llm.complete("SYS", "USER").unwrap(), "{\"summary\": \"x\"}");
        assert_eq!(llm.tokens(), (100, 20));
        assert_eq!(llm.name(), "openrouter:qwen/qwen3-235b-a22b-2507");
        m.assert();
    }
}
```

- [ ] **Step 2: Run to see them fail**

Run: `cargo test -p annotator-core notes::openrouter 2>&1 | grep -E "test result|panicked"`
Expected: FAIL (`not yet implemented`).

- [ ] **Step 3: Implement**

```rust
    pub fn new(model: &str, api_key: &str) -> Result<Self> {
        if !NOTES_MODELS.contains(&model) {
            return Err(Error::OpenRouter(format!(
                "model '{model}' is not on the open-weight notes allowlist: {}",
                NOTES_MODELS.join(", ")
            )));
        }
        Ok(Self {
            client: Client::new(api_key, TIMEOUT)?,
            model: model.into(),
        })
    }
```

```rust
pub fn chat_body(model: &str, system: &str, user: &str) -> Value {
    json!({
        "model": model,
        "temperature": 0.2,
        "messages": [
            {"role": "system", "content": system},
            {"role": "user", "content": user}
        ]
    })
}
```

```rust
    fn complete(&self, system: &str, user: &str) -> Result<String> {
        self.client.call(
            "chat/completions",
            "/choices/0/message/content",
            &chat_body(&self.model, system, user),
        )
    }
```

- [ ] **Step 4: Run the tests and clippy**

Run: `cargo test -p annotator-core 2>&1 | grep -E "test result|FAILED"`, `cargo clippy -p annotator-core --all-targets 2>&1 | grep -E "^(warning|error)"`, `cargo fmt -p annotator-core`
Expected: all pass, no clippy output.

- [ ] **Step 5: Stage**

```bash
git add core/annotator-core/src/notes/openrouter.rs core/annotator-core/src/notes/mod.rs
```
Commit message: `feat(core): notes through OpenRouter with an open-weight allowlist`

---

### Task 4: CLI `annotator notes`

**Files:**
- Modify: `core/annotator-cli/src/main.rs`

- [ ] **Step 1: Add the subcommand**

Imports:
```rust
use annotator_core::notes::openrouter::{NOTES_MODEL, OpenRouterLlm};
use annotator_core::notes::{self, LlmEngine, NotesLang};
use annotator_core::transcript::{Transcript, format_timestamp};
```
(replace the existing `use annotator_core::transcript::format_timestamp;`).

In `enum Command`, after `Live`:
```rust
    /// Write meeting notes from a transcript JSON through OpenRouter
    Notes {
        /// Transcript JSON written by `transcribe`
        transcript: PathBuf,
        /// Language of the notes: id or en
        #[arg(long, default_value = "id")]
        lang: String,
        /// OpenRouter model id (open-weight notes allowlist)
        #[arg(long)]
        model: Option<String>,
        /// Output directory
        #[arg(long, default_value = ".")]
        out: PathBuf,
    },
```

In `main`'s match:
```rust
        Command::Notes {
            transcript,
            lang,
            model,
            out,
        } => write_notes(&transcript, &lang, model.as_deref(), &out),
```

New function after `live`:
```rust
fn write_notes(path: &Path, lang: &str, model: Option<&str>, out: &Path) -> Result<()> {
    let lang = NotesLang::parse(lang)
        .with_context(|| format!("unknown notes language '{lang}' (use id or en)"))?;
    let text = std::fs::read_to_string(path).with_context(|| format!("reading {}", path.display()))?;
    let transcript =
        Transcript::from_json(&text).with_context(|| format!("parsing {}", path.display()))?;
    let key = std::env::var("OPENROUTER_API_KEY").unwrap_or_default();
    let llm = OpenRouterLlm::new(model.unwrap_or(NOTES_MODEL), &key)?;
    let started = Instant::now();
    let result = notes::generate(&transcript.segments, lang, &llm);
    let (prompt, completion) = llm.tokens();
    eprintln!(
        "OpenRouter usage: {prompt} prompt + {completion} completion tokens ({}) in {:.1} s",
        llm.name(),
        started.elapsed().as_secs_f64()
    );
    let notes = result?;
    std::fs::create_dir_all(out)?;
    let stem = path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("transcript");
    let (json, md) = (
        out.join(format!("{stem}.notes.json")),
        out.join(format!("{stem}.notes.md")),
    );
    std::fs::write(&json, notes.to_json())?;
    std::fs::write(&md, notes.to_markdown())?;
    eprintln!("wrote {} and {}", json.display(), md.display());
    Ok(())
}
```

- [ ] **Step 2: Build, test, clippy**

Run: `cargo build -p annotator-cli 2>&1 | tail -1`, `cargo test -p annotator-cli 2>&1 | grep "test result"`, `cargo clippy -p annotator-cli --all-targets 2>&1 | grep -E "^(warning|error)"`
Expected: builds, tests pass, no clippy output.

- [ ] **Step 3: Check the error paths without a network call**

Run: `./target/debug/annotator notes /nonexistent.json; echo "exit $?"`. Expected: `reading /nonexistent.json`, exit 1.
Run: `mkdir -p target/tmp && echo '{}' > target/tmp/bad.json && ./target/debug/annotator notes target/tmp/bad.json; echo "exit $?"`. Expected: `parsing target/tmp/bad.json`, exit 1.
Run: `./target/debug/annotator notes target/tmp/bad.json --lang fr; echo "exit $?"`. Expected: `unknown notes language 'fr'`, exit 1.

(The comparison tool exercises the live call in Task 6.)

- [ ] **Step 4: Stage**

```bash
git add core/annotator-cli/src/main.rs
```
Commit message: `feat(cli): annotator notes writes notes from a transcript`

---

### Task 5: Synthetic test transcripts

**Files:**
- Create: `eval/notes/sales-weekly.json`, `eval/notes/sales-weekly.expected.json`
- Create: `eval/notes/standup.json`, `eval/notes/standup.expected.json`
- Create: `eval/notes/messy.json`, `eval/notes/messy.expected.json`

Each transcript uses the pipeline's schema, with display names as `speaker`:
```json
{
  "version": 1,
  "audio": {"inputs": ["synthetic"], "duration_s": 1200.0},
  "engine": {"asr": "synthetic", "diarizer": "synthetic"},
  "segments": [{"speaker": "Rina", "start": 0.0, "end": 6.2, "text": "..."}]
}
```
Segments are 2-15 s long, in time order, with realistic gaps; `duration_s` equals the last segment's `end` rounded up. Speech is natural spoken style (fillers like "eh", "jadi", "oke", interruptions, short replies). Every expected decision and action item below must be stated clearly enough that a careful reader would list it, but spread through the conversation, not announced as a list. All names and companies are fictional.

The `expected` files are exactly as given here. Matching (Task 6) checks that all `keywords` of an item appear, after normalization (lowercase, punctuation removed), in one decision or one action item of the notes. Keywords are names and terms that stay the same in Indonesian and English notes, so they must appear in the transcript in exactly this form.

- [ ] **Step 1: `sales-weekly`**: weekly sales meeting, about 20 minutes (`duration_s` 1150-1250, about 2,500 words), speakers Rina (sales lead, chairs), Budi, Sari, Dimas. Indonesian with English business terms ("deck", "pipeline", "follow up", "target"). Content: last month's numbers by region, the "Paket Hemat" bundle promo, ad spend on Tokopedia Ads, an overdue invoice from PT Maju Jaya, stock for the Surabaya warehouse, reporting through a Looker dashboard. Numbers spoken as words in some places and digits in others.

`eval/notes/sales-weekly.expected.json`:
```json
{
  "langs": ["id"],
  "decisions": [
    {"id": "d1", "text": "Paket Hemat launches on 1 November", "keywords": ["paket hemat", "november"]},
    {"id": "d2", "text": "Tokopedia Ads spend is capped at 50 juta per month", "keywords": ["tokopedia ads"]},
    {"id": "d3", "text": "The weekly sales report moves to the Looker dashboard, due every Monday", "keywords": ["looker"]}
  ],
  "action_items": [
    {"id": "a1", "text": "Budi sends the updated pricing deck to CV Sinar Abadi by Friday", "keywords": ["deck", "sinar"], "owner": "Budi"},
    {"id": "a2", "text": "Sari follows up the overdue invoice with PT Maju Jaya", "keywords": ["maju jaya"], "owner": "Sari"},
    {"id": "a3", "text": "Dimas prepares the stock data for the Surabaya warehouse by Wednesday", "keywords": ["surabaya"], "owner": "Dimas"},
    {"id": "a4", "text": "Rina sets up a meeting with marketing about the Paket Hemat launch", "keywords": ["marketing"], "owner": "Rina"}
  ]
}
```

- [ ] **Step 2: `standup`**: project stand-up, about 10 minutes (`duration_s` 550-650, about 1,300 words), speakers Kevin (tech lead), Ayu, Fajar. Mostly English with some Indonesian. Content: release v2.3, a login bug on Android, API docs, choosing Sentry over Datadog for error tracking, an SSL certificate that expires soon. The SSL renewal is raised as "someone has to" and nobody takes it; Ayu's and Fajar's tasks have no deadline.

`eval/notes/standup.expected.json`:
```json
{
  "langs": ["id", "en"],
  "decisions": [
    {"id": "d1", "text": "Release v2.3 moves to next Tuesday", "keywords": ["2.3"]},
    {"id": "d2", "text": "Error tracking uses Sentry instead of Datadog", "keywords": ["sentry"]}
  ],
  "action_items": [
    {"id": "a1", "text": "Ayu fixes the login bug on Android", "keywords": ["android"], "owner": "Ayu"},
    {"id": "a2", "text": "Fajar updates the API docs", "keywords": ["api"], "owner": "Fajar"},
    {"id": "a3", "text": "Someone renews the SSL certificate (no owner named)", "keywords": ["ssl"], "owner": null}
  ]
}
```

- [ ] **Step 3: `messy`**: office facilities meeting, about 25 minutes (`duration_s` 1450-1550, about 3,000 words), speakers Hendra (chairs), Lusi, Wawan, Tika. Indonesian. Content: whether to move the office from Kuningan to BSD (first agreed, reversed about 15 minutes later after Lusi reports the BSD costs, and the final decision is to stay in Kuningan), outsourcing cleaning to PT Bersih Prima, parking problems, plus off-topic chatter (lunch, last night's football) of about 3 minutes in total. Add ASR-style errors: numbers as digits ("3 vendor", "15 juta"), Lusi's name once transcribed as "Lussy", a few misheard words ("perpanjang an", "parkiran" vs "parkir").

`eval/notes/messy.expected.json`:
```json
{
  "langs": ["id"],
  "decisions": [
    {"id": "d1", "text": "The office stays in Kuningan (the earlier move to BSD is reversed)", "keywords": ["kuningan"]},
    {"id": "d2", "text": "Cleaning is outsourced to PT Bersih Prima", "keywords": ["bersih prima"]}
  ],
  "action_items": [
    {"id": "a1", "text": "Lusi negotiates the lease extension with building management by the end of the month", "keywords": ["sewa"], "owner": "Lusi"},
    {"id": "a2", "text": "Wawan collects quotes from three cleaning vendors", "keywords": ["vendor"], "owner": "Wawan"},
    {"id": "a3", "text": "Tika surveys employees about parking", "keywords": ["parkir"], "owner": "Tika"}
  ]
}
```

- [ ] **Step 4: Validate the files**

Run from `eval/`:
```bash
uv run python -c "
import json, pathlib, re
for t in ['sales-weekly', 'standup', 'messy']:
    d = json.loads(pathlib.Path(f'notes/{t}.json').read_text())
    e = json.loads(pathlib.Path(f'notes/{t}.expected.json').read_text())
    segs = d['segments']
    assert all(a['start'] <= b['start'] for a, b in zip(segs, segs[1:])), t
    text = ' '.join(s['text'] for s in segs).lower()
    norm = re.sub(r'[^\w\s]', ' ', text)
    for item in e['decisions'] + e['action_items']:
        for k in item['keywords']:
            assert re.sub(r'[^\w\s]', ' ', k.lower()) in norm, (t, k)
    print(t, len(segs), 'segments', len(text.split()), 'words', d['audio']['duration_s'], 's')
"
```
Expected: three lines, word counts near the targets, no assertion error.

- [ ] **Step 5: Stage**

```bash
git add eval/notes/
```
Commit message: `test(eval): synthetic meeting transcripts for notes`

---

### Task 6: Model comparison tool

**Files:**
- Create: `eval/meeting_eval/notes.py`, `eval/tests/test_notes.py`

- [ ] **Step 1: Write the failing tests**

`eval/tests/test_notes.py`:
```python
from meeting_eval.notes import blind, found, invented_owners, parse_usage, recall

NOTES = {
    "lang": "id",
    "summary": "S",
    "decisions": ["Paket Hemat diluncurkan 1 November.", "Laporan pakai Looker."],
    "action_items": [
        {"task": "Kirim deck harga ke CV Sinar Abadi", "owner": "Budi", "due": "Jumat"},
        {"task": "Cek stok Surabaya", "owner": "Pak Joko", "due": None},
        {"task": "Perpanjang SSL", "owner": None, "due": None},
    ],
    "topics": [],
}
EXPECTED = {
    "decisions": [
        {"id": "d1", "keywords": ["paket hemat", "november"]},
        {"id": "d2", "keywords": ["tokopedia ads"]},
        {"id": "d3", "keywords": ["looker"]},
    ],
    "action_items": [
        {"id": "a1", "keywords": ["deck", "sinar"], "owner": "Budi"},
        {"id": "a2", "keywords": ["maju jaya"], "owner": "Sari"},
    ],
}
TRANSCRIPT = {"segments": [
    {"speaker": "Budi", "start": 0.0, "end": 1.0, "text": "Saya kirim deck ke Sinar."},
    {"speaker": "Rina", "start": 1.0, "end": 2.0, "text": "Dimas, stok Surabaya ya."},
]}


def test_found_needs_every_keyword_after_normalization():
    assert found(["paket hemat", "november"], "Paket Hemat diluncurkan 1 November.")
    assert not found(["paket hemat", "desember"], "Paket Hemat diluncurkan 1 November.")
    assert found(["2.3"], "Rilis v2.3 mundur")


def test_recall_matches_items_within_one_entry():
    assert recall(NOTES, EXPECTED) == {"decisions": (2, 3), "actions": (1, 2)}


def test_recall_does_not_join_keywords_across_entries():
    notes = {**NOTES, "decisions": ["Paket Hemat", "mulai November"]}
    assert recall(notes, EXPECTED)["decisions"] == (1, 3)


def test_invented_owners_are_names_not_in_the_transcript():
    assert invented_owners(NOTES, TRANSCRIPT) == ["Pak Joko"]


def test_parse_usage_reads_the_cli_line():
    stderr = "OpenRouter usage: 1200 prompt + 300 completion tokens (openrouter:x/y) in 12.5 s\nwrote a and b\n"
    assert parse_usage(stderr) == (1200, 300, 12.5)


def test_blind_labels_are_shuffled_per_transcript_and_mapped_back():
    results = {
        ("t1", "id"): {"m1": NOTES, "m2": NOTES},
        ("t2", "id"): {"m1": NOTES, "m2": NOTES},
    }
    page, mapping = blind(results, seed=1)
    assert set(mapping) == {"t1/id", "t2/id"}
    for labels in mapping.values():
        assert sorted(labels) == ["A", "B"] and sorted(labels.values()) == ["m1", "m2"]
    assert "## t1 (id)" in page and "### A" in page and "m1" not in page
```

Run from `eval/`: `uv run pytest tests/test_notes.py -q`
Expected: FAIL with `ModuleNotFoundError: No module named 'meeting_eval.notes'`.

- [ ] **Step 2: Implement**

`eval/meeting_eval/notes.py`:
```python
"""Compares notes models on the synthetic transcripts in eval/notes (meeting-notes spec §6).

Usage (from eval/, with OPENROUTER_API_KEY in the environment):
    uv run python -m meeting_eval.notes --cli ../target/release/annotator --out <dir>

Prints recall, invented owners, latency and cost per run, and writes <dir>/blind.md (models as
A-D) and <dir>/mapping.json (which label is which model).
"""
import argparse
import json
import random
import re
import subprocess
import time
from pathlib import Path

import httpx

from meeting_eval.metrics import normalize_text

NOTES_DIR = Path(__file__).resolve().parent.parent / "notes"
TRANSCRIPTS = ("sales-weekly", "standup", "messy")
MODELS = (
    "qwen/qwen3-235b-a22b-2507",
    "deepseek/deepseek-v3.2",
    "google/gemma-4-31b-it",
    "openai/gpt-oss-120b",
)
USAGE = re.compile(r"OpenRouter usage: (\d+) prompt \+ (\d+) completion tokens .* in ([\d.]+) s")


def found(keywords: list[str], text: str) -> bool:
    norm = normalize_text(text)
    return all(normalize_text(k) in norm for k in keywords)


def action_text(item: dict) -> str:
    return " ".join(filter(None, [item["task"], item.get("owner"), item.get("due")]))


def recall(notes: dict, expected: dict) -> dict:
    """(found, total) per section; an item is found when one entry holds all its keywords."""
    decisions = notes["decisions"]
    actions = [action_text(a) for a in notes["action_items"]]
    hit = lambda item, entries: any(found(item["keywords"], e) for e in entries)  # noqa: E731
    return {
        "decisions": (sum(hit(d, decisions) for d in expected["decisions"]), len(expected["decisions"])),
        "actions": (sum(hit(a, actions) for a in expected["action_items"]), len(expected["action_items"])),
    }


def invented_owners(notes: dict, transcript: dict) -> list[str]:
    """Owners with a word that appears nowhere in the transcript (speaker names or text)."""
    corpus = set(normalize_text(" ".join(f"{s['speaker']} {s['text']}" for s in transcript["segments"])).split())
    owners = [a["owner"] for a in notes["action_items"] if a.get("owner")]
    return [o for o in owners if not set(normalize_text(o).split()) <= corpus]


def parse_usage(stderr: str) -> tuple[int, int, float]:
    m = USAGE.search(stderr)
    if not m:
        raise ValueError(f"no usage line in CLI output: {stderr[-500:]}")
    return int(m.group(1)), int(m.group(2)), float(m.group(3))


def prices(models: tuple[str, ...]) -> dict[str, tuple[float, float]]:
    """USD per prompt and per completion token, from OpenRouter's public model list."""
    data = httpx.get("https://openrouter.ai/api/v1/models", timeout=30).json()["data"]
    by_id = {m["id"]: m["pricing"] for m in data}
    return {m: (float(by_id[m]["prompt"]), float(by_id[m]["completion"])) for m in models if m in by_id}


def run(cli: Path, transcript: Path, model: str, lang: str, out: Path) -> tuple[dict, tuple[int, int, float]]:
    out.mkdir(parents=True, exist_ok=True)
    p = subprocess.run(
        [str(cli), "notes", str(transcript), "--lang", lang, "--model", model, "--out", str(out)],
        capture_output=True, text=True,
    )
    if p.returncode != 0:
        raise RuntimeError(f"{model} on {transcript.name}: {p.stderr.strip()[-500:]}")
    notes = json.loads((out / f"{transcript.stem}.notes.json").read_text(encoding="utf-8"))
    return notes, parse_usage(p.stderr)


def to_markdown(notes: dict) -> str:
    lines = [notes["summary"], "", "**Decisions**"]
    lines += [f"- {d}" for d in notes["decisions"]]
    lines += ["", "**Action items**"]
    lines += [f"- {a['task']} — {a.get('owner') or '?'}, {a.get('due') or '?'}" for a in notes["action_items"]]
    lines += ["", "**Topics**"]
    for t in notes["topics"]:
        lines.append(f"- {t['title']}: " + "; ".join(t["points"]))
    return "\n".join(lines)


def blind(results: dict, seed: int = 0) -> tuple[str, dict]:
    """Markdown with each transcript's notes under shuffled labels A, B, ..., plus the mapping."""
    rng = random.Random(seed)
    parts, mapping = [], {}
    for (name, lang), by_model in results.items():
        models = sorted(by_model)
        rng.shuffle(models)
        labels = {chr(ord("A") + i): m for i, m in enumerate(models)}
        mapping[f"{name}/{lang}"] = labels
        parts.append(f"## {name} ({lang})\n")
        for label, model in labels.items():
            parts.append(f"### {label}\n\n{to_markdown(by_model[model])}\n")
    return "\n".join(parts), mapping


def main() -> None:
    p = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    p.add_argument("--cli", type=Path, required=True)
    p.add_argument("--out", type=Path, required=True)
    p.add_argument("--models", nargs="+", default=list(MODELS))
    args = p.parse_args()
    price = prices(tuple(args.models))
    results: dict = {}
    print(f"{'transcript':<13} {'lang':<4} {'model':<28} {'dec':>5} {'act':>5} {'inv':>3} {'sec':>6} {'cost $':>8}")
    for name in TRANSCRIPTS:
        transcript = json.loads((NOTES_DIR / f"{name}.json").read_text(encoding="utf-8"))
        expected = json.loads((NOTES_DIR / f"{name}.expected.json").read_text(encoding="utf-8"))
        for lang in expected["langs"]:
            for model in args.models:
                out = args.out / name / lang / model.replace("/", "_")
                started = time.monotonic()
                try:
                    notes, (pt, ct, _) = run(args.cli, NOTES_DIR / f"{name}.json", model, lang, out)
                except RuntimeError as e:
                    print(f"{name:<13} {lang:<4} {model:<28} FAILED: {e}")
                    continue
                seconds = time.monotonic() - started
                results.setdefault((name, lang), {})[model] = notes
                r = recall(notes, expected)
                inv = len(invented_owners(notes, transcript))
                pin, pout = price.get(model, (0.0, 0.0))
                print(
                    f"{name:<13} {lang:<4} {model:<28} {r['decisions'][0]}/{r['decisions'][1]:<3} "
                    f"{r['actions'][0]}/{r['actions'][1]:<3} {inv:>3} {seconds:6.1f} {pt * pin + ct * pout:8.4f}",
                    flush=True,
                )
    page, mapping = blind(results)
    (args.out / "blind.md").write_text(page, encoding="utf-8")
    (args.out / "mapping.json").write_text(json.dumps(mapping, indent=2), encoding="utf-8")
    print(f"wrote {args.out / 'blind.md'} and {args.out / 'mapping.json'}")


if __name__ == "__main__":
    main()
```

- [ ] **Step 3: Run the tests**

Run from `eval/`: `uv run pytest tests/test_notes.py -q` then `uv run pytest -q 2>&1 | tail -2`
Expected: the 6 new tests pass; the full suite passes (89 + 6 passed, 6 skipped).

If `test_found_needs_every_keyword_after_normalization` fails on `"2.3"`, check what `normalize_text("v2.3")` returns and adjust only the test keyword's expectation, not `normalize_text` (it is shared by other metrics).

- [ ] **Step 4: Stage**

```bash
git add eval/meeting_eval/notes.py eval/tests/test_notes.py
```
Commit message: `feat(eval): compare notes models on synthetic transcripts`

---

### Task 7: Choose the default model (controller and user)

This task is not for a subagent, because it needs the API key, publishing an Artifact and the user's judgement.

- [ ] **Step 1: Run the comparison**

```bash
export PATH="/opt/homebrew/opt/rustup/bin:$PATH"
cargo build --release -p annotator-cli
cd eval && set -a; . "$HOME/Library/Application Support/meeting-annotator/.env"; set +a
uv run python -m meeting_eval.notes --cli ../target/release/annotator --out "$CLAUDE_JOB_DIR/tmp/notes-cmp"
```
Expected: 16 rows (4 models × 4 transcript/language runs), then `wrote …/blind.md and …/mapping.json`. A failed row is reported, not fatal; re-run that model once with `--models <id>` and a different `--out` before counting it as a failure. A row failing with `response without text` is not transient. Reasoning models (`gpt-oss-120b`, `deepseek-v3.2`) can put the answer in `reasoning` with `content: null`. The speech path avoids this by sending `"reasoning": {"enabled": false}` (`asr/openrouter.rs`, `request_body`). In that case, add the same field to `chat_body` (and its test), rebuild and re-run all models so they stay comparable.

- [ ] **Step 2: Publish the blind page**

Build a self-contained HTML page from `blind.md` (one tab or section per transcript, the four labelled notes side by side, no model names) and publish it as a private Artifact. Ask the user (AskUserQuestion, one question per transcript/language) which label is best.

- [ ] **Step 3: Set the default**

Map the user's picks through `mapping.json`. The model picked most often becomes `NOTES_MODEL`; ties go to the better recall total, then the lower cost. In `core/annotator-core/src/notes/openrouter.rs`, set `NOTES_MODEL` to the winner and `NOTES_MODELS` to `[winner, runner-up]`. Update the test JSON body in `sends_system_and_user_messages_and_returns_the_content` (model id and `name()` assertion) to the new default. In `eval/meeting_eval/notes.py`, leave `MODELS` as the four candidates (it is the comparison list).

Run: `cargo test -p annotator-core notes 2>&1 | grep "test result"`. Expected: pass.

- [ ] **Step 4: Record and commit**

Add to spec §8 (`docs/superpowers/specs/2026-10-03-meeting-notes-design.md`, replacing the "To be filled in" sentence): the comparison table (recall, invented owners, seconds, cost per run), the user's picks per transcript, the chosen default and runner-up.

Commit message: `feat(core): pick the default notes model from the blind comparison`

---

### Task 8: App storage for notes

**Files:**
- Modify: `app/src-tauri/src/library.rs`

- [ ] **Step 1: Write the failing tests**

In `library.rs`'s test module add:
```rust
    fn sample_notes() -> annotator_core::notes::Notes {
        use annotator_core::notes::{ActionItem, Notes, NotesLang};
        Notes {
            lang: NotesLang::Id,
            summary: "Ringkas.".into(),
            decisions: vec!["Mulai November".into()],
            action_items: vec![ActionItem { task: "Kirim deck".into(), owner: Some("Budi".into()), due: None }],
            topics: vec![],
        }
    }

    #[test]
    fn notes_are_saved_loaded_and_edited() {
        let (_dir, lib) = lib();
        let m = lib.create("T", Source::Recorded, "wav", None, Status::Ready).unwrap();
        assert_eq!(lib.load_notes(&m.id).unwrap(), None);
        let stored = StoredNotes { notes: sample_notes(), model: "m".into(), created_at: 7, edited: false };
        lib.save_notes(&m.id, &stored).unwrap();
        assert_eq!(lib.load_notes(&m.id).unwrap(), Some(stored.clone()));

        let mut changed = sample_notes();
        changed.summary = "Baru.".into();
        let edited = lib.edit_notes(&m.id, changed.clone()).unwrap();
        assert!(edited.edited);
        assert_eq!(edited.notes, changed);
        assert_eq!(edited.model, "m");
        assert_eq!(lib.load_notes(&m.id).unwrap(), Some(edited));
    }

    #[test]
    fn editing_missing_notes_fails() {
        let (_dir, lib) = lib();
        let m = lib.create("T", Source::Recorded, "wav", None, Status::Ready).unwrap();
        assert!(lib.edit_notes(&m.id, sample_notes()).is_err());
    }
```

Run: `cd app/src-tauri && cargo test notes 2>&1 | grep -E "^error" | head -3`
Expected: compile errors (`StoredNotes`, `save_notes`, … not found).

- [ ] **Step 2: Implement**

Near the other constants:
```rust
const NOTES: &str = "notes.json";
```

After `Speaker`:
```rust
/// Notes of a meeting with how they were made; `edited` once the user changed them.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct StoredNotes {
    pub notes: annotator_core::notes::Notes,
    pub model: String,
    pub created_at: u64,
    pub edited: bool,
}
```
(add `Deserialize` to the `serde` import if it is not there yet).

In `impl Library`, after `save_transcript_locked`:
```rust
    pub fn load_notes(&self, id: &str) -> Result<Option<StoredNotes>> {
        let path = self.dir(id)?.join(NOTES);
        if !path.exists() {
            return Ok(None);
        }
        let text = fs::read_to_string(&path).with_context(|| format!("read {}", path.display()))?;
        Ok(Some(
            serde_json::from_str(&text).with_context(|| format!("parse {}", path.display()))?,
        ))
    }

    pub fn save_notes(&self, id: &str, notes: &StoredNotes) -> Result<()> {
        let _guard = self.lock.lock().unwrap();
        let json = serde_json::to_string_pretty(notes)?;
        write_atomic(&self.dir(id)?.join(NOTES), json.as_bytes())
    }

    /// Replaces the notes' content with the user's edit and marks them edited.
    pub fn edit_notes(&self, id: &str, notes: annotator_core::notes::Notes) -> Result<StoredNotes> {
        let mut stored = self
            .load_notes(id)?
            .ok_or_else(|| anyhow!("This meeting has no notes yet."))?;
        stored.notes = notes;
        stored.edited = true;
        self.save_notes(id, &stored)?;
        Ok(stored)
    }
```
(use the `anyhow!` macro the way the file already imports it; add `anyhow` to the `use anyhow::{...}` list if missing).

- [ ] **Step 3: Run the tests and clippy**

Run: `cargo test 2>&1 | grep -E "test result|FAILED"` and `cargo clippy --all-targets 2>&1 | grep -E "^(warning|error)"` (in `app/src-tauri`)
Expected: all pass, no clippy output.

- [ ] **Step 4: Stage**

```bash
git add app/src-tauri/src/library.rs
```
Commit message: `feat(app): store meeting notes next to the transcript`

---

### Task 9: Notes in exports

**Files:**
- Modify: `app/src-tauri/src/export.rs`, `app/src-tauri/src/commands.rs` (`export_meeting` only)

- [ ] **Step 1: Write the failing tests**

In `export.rs`'s tests, change every existing `export(&m, &t, Format::X, &path)` call to `export(&m, &t, None, Format::X, &path)`, then add:
```rust
    fn notes() -> annotator_core::notes::Notes {
        use annotator_core::notes::{ActionItem, Notes, NotesLang};
        Notes {
            lang: NotesLang::Id,
            summary: "Tim sepakat.".into(),
            decisions: vec!["Mulai November".into()],
            action_items: vec![ActionItem { task: "Kirim deck".into(), owner: Some("Budi".into()), due: None }],
            topics: vec![],
        }
    }

    #[test]
    fn markdown_puts_notes_before_the_transcript() {
        let (dir, m, t) = setup();
        let path = dir.path().join("out.md");
        export(&m, &t, Some(&notes()), Format::Markdown, &path).unwrap();
        let md = std::fs::read_to_string(path).unwrap();
        assert!(
            md.starts_with("# Weekly sync\n\n## Ringkasan\n\nTim sepakat.\n"),
            "{md}"
        );
        let (notes_at, transcript_at) = (md.find("- Kirim deck — Budi").unwrap(), md.find("## Transcript\n\n**Budi**").unwrap());
        assert!(notes_at < transcript_at, "{md}");
    }

    #[test]
    fn json_has_a_notes_object_only_with_notes() {
        let (dir, m, t) = setup();
        let path = dir.path().join("out.json");
        export(&m, &t, Some(&notes()), Format::Json, &path).unwrap();
        let v: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(v["notes"]["summary"], "Tim sepakat.");
        assert_eq!(v["segments"][0]["speaker"], "Budi");
        export(&m, &t, None, Format::Json, &path).unwrap();
        let v: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        assert!(v.get("notes").is_none());
    }

    #[test]
    fn docx_contains_the_notes() {
        let (dir, m, t) = setup();
        let path = dir.path().join("out.docx");
        export(&m, &t, Some(&notes()), Format::Docx, &path).unwrap();
        let mut zip = zip::ZipArchive::new(std::fs::File::open(&path).unwrap()).unwrap();
        let mut xml = String::new();
        zip.by_name("word/document.xml").unwrap().read_to_string(&mut xml).unwrap();
        for needle in ["Ringkasan", "Tim sepakat.", "Keputusan", "• Mulai November", "• Kirim deck — Budi", "Transcript", "Budi [00:00]"] {
            assert!(xml.contains(needle), "missing {needle:?}");
        }
    }
```

Run: `cargo test export 2>&1 | grep -E "^error" | head -3` (in `app/src-tauri`). Expected: compile errors on the new argument.

- [ ] **Step 2: Implement**

```rust
use annotator_core::notes::Notes;
```

```rust
pub fn export(meta: &Meta, t: &Transcript, notes: Option<&Notes>, format: Format, path: &Path) -> Result<()> {
    let t = named(meta, t);
    match format {
        Format::Markdown => {
            let body = match notes {
                Some(n) => format!("{}\n## Transcript\n\n{}", n.to_markdown(), t.to_markdown()),
                None => t.to_markdown(),
            };
            fs::write(path, format!("# {}\n\n{body}", meta.title))
                .with_context(|| format!("write {}", path.display()))?
        }
        Format::Json => {
            let mut v = serde_json::to_value(&t)?;
            if let Some(n) = notes {
                v["notes"] = serde_json::to_value(n)?;
            }
            fs::write(path, serde_json::to_string_pretty(&v)?)
                .with_context(|| format!("write {}", path.display()))?
        }
        Format::Docx => {
            let file = File::create(path).with_context(|| format!("write {}", path.display()))?;
            docx(&meta.title, &t, notes)
                .build()
                .pack(file)
                .map_err(|e| anyhow!("write {}: {e}", path.display()))?
        }
    }
    Ok(())
}
```

In `docx`, take `notes: Option<&Notes>`; right after the title paragraph:
```rust
    if let Some(n) = notes {
        doc = notes_paragraphs(doc, n).add_paragraph(heading("Transcript"));
    }
```
and add:
```rust
fn heading(text: &str) -> Paragraph {
    Paragraph::new().add_run(Run::new().add_text(text).bold().size(26))
}

fn bullet(text: &str) -> Paragraph {
    Paragraph::new().add_run(Run::new().add_text(format!("• {text}")))
}

/// The same sections as `Notes::to_markdown`.
fn notes_paragraphs(mut doc: Docx, n: &Notes) -> Docx {
    let [summary, decisions, actions, topics] = n.headings();
    doc = doc
        .add_paragraph(heading(summary))
        .add_paragraph(Paragraph::new().add_run(Run::new().add_text(n.summary.trim())));
    if !n.decisions.is_empty() {
        doc = doc.add_paragraph(heading(decisions));
        for d in &n.decisions {
            doc = doc.add_paragraph(bullet(d));
        }
    }
    if !n.action_items.is_empty() {
        doc = doc.add_paragraph(heading(actions));
        for a in &n.action_items {
            doc = doc.add_paragraph(bullet(&a.line()));
        }
    }
    if !n.topics.is_empty() {
        doc = doc.add_paragraph(heading(topics));
        for t in &n.topics {
            doc = doc.add_paragraph(Paragraph::new().add_run(Run::new().add_text(&t.title).bold()));
            for p in &t.points {
                doc = doc.add_paragraph(bullet(p));
            }
        }
    }
    doc
}
```
Make `docx`'s existing local `let mut doc = ...` keep working with the new `if let`. Update the module doc comment to "Transcript and notes export ...".

In `commands.rs`, `export_meeting` passes the stored notes (`load_notes` comes from Task 8):
```rust
    let notes = state.library.load_notes(&id).map_err(err)?;
    export::export(&meta, &transcript, notes.as_ref().map(|n| &n.notes), format, Path::new(&path)).map_err(err)
```

- [ ] **Step 3: Run tests and clippy**

Run (in `app/src-tauri`): `cargo test 2>&1 | grep -E "test result|FAILED"`, `cargo clippy --all-targets 2>&1 | grep -E "^(warning|error)"`, `cargo fmt --all`
Expected: all pass, no clippy output.

- [ ] **Step 4: Stage**

```bash
git add app/src-tauri/src/export.rs app/src-tauri/src/commands.rs
```
Commit message: `feat(app): include notes in Markdown, JSON and Word export`

---

### Task 10: App commands

**Files:**
- Modify: `app/src-tauri/src/commands.rs`, `app/src-tauri/src/lib.rs`

- [ ] **Step 1: Write the failing test**

In `commands.rs`'s existing `#[cfg(test)] mod tests`, add:
```rust
    use annotator_core::notes::{LlmEngine, NotesLang};

    struct EchoLlm;
    impl LlmEngine for EchoLlm {
        /// Puts the transcript it was given into the summary.
        fn complete(&self, _system: &str, user: &str) -> annotator_core::Result<String> {
            Ok(serde_json::json!({"summary": user, "decisions": [], "action_items": [], "topics": []}).to_string())
        }
        fn name(&self) -> String {
            "echo".into()
        }
    }

    #[test]
    fn notes_use_display_names_and_are_saved() {
        let dir = tempfile::tempdir().unwrap();
        let lib = Library::new(dir.path().join("meetings"));
        let m = lib.create("T", Source::Recorded, "wav", None, Status::Ready).unwrap();
        lib.save_transcript(&m.id, &crate::library::tests::transcript(&["spk0", "spk1"])).unwrap();
        lib.rename_speaker(&m.id, "spk0", "Budi").unwrap();

        let stored = make_notes(&lib, &m.id, NotesLang::En, &EchoLlm, "some/model").unwrap();
        assert!(stored.notes.summary.contains("Budi: text 0"), "{}", stored.notes.summary);
        assert!(stored.notes.summary.contains("Speaker 2: text 1"), "{}", stored.notes.summary);
        assert_eq!(stored.notes.lang, NotesLang::En);
        assert_eq!(stored.model, "some/model");
        assert!(!stored.edited);
        assert_eq!(lib.load_notes(&m.id).unwrap(), Some(stored));
    }

    #[test]
    fn notes_need_a_transcript() {
        let dir = tempfile::tempdir().unwrap();
        let lib = Library::new(dir.path().join("meetings"));
        let m = lib.create("T", Source::Recorded, "wav", None, Status::Ready).unwrap();
        assert!(make_notes(&lib, &m.id, NotesLang::Id, &EchoLlm, "m").is_err());
    }
```
(`serde_json` is already an app dependency.)

Run: `cargo test notes_ 2>&1 | grep -E "^error" | head -3` (in `app/src-tauri`)
Expected: `cannot find function make_notes`.

- [ ] **Step 2: Implement**

Imports in `commands.rs`:
```rust
use std::collections::HashSet;
use annotator_core::notes::openrouter::{NOTES_MODEL, OpenRouterLlm};
use annotator_core::notes::{self, LlmEngine, Notes, NotesLang};
use crate::library::StoredNotes;
```
(merge `StoredNotes` into the existing `use crate::library::{...}` line.)

`AppState` gains:
```rust
    /// Meetings whose notes are being generated, so a second request is refused.
    pub notes_busy: Mutex<HashSet<String>>,
```
and `app/src-tauri/src/lib.rs` initializes it in `AppState { ... }` with `notes_busy: Mutex::new(HashSet::new()),` (import `std::collections::HashSet`).

`MeetingDetail` gains `notes: Option<StoredNotes>,`; in `detail`, add `let notes = lib.load_notes(id)?;` and the field.

New functions (after `export_meeting`):
```rust
/// Writes notes for a meeting's transcript with the user's speaker names, and saves them.
fn make_notes(
    lib: &Library,
    id: &str,
    lang: NotesLang,
    llm: &dyn LlmEngine,
    model: &str,
) -> anyhow::Result<StoredNotes> {
    let meta = lib.load(id)?;
    let transcript = lib
        .load_transcript(id)?
        .ok_or_else(|| anyhow::anyhow!("This meeting has no transcript yet."))?;
    let named = library::named(&meta, &transcript);
    let stored = StoredNotes {
        notes: notes::generate(&named.segments, lang, llm)?,
        model: model.to_owned(),
        created_at: std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_secs()),
        edited: false,
    };
    lib.save_notes(id, &stored)?;
    Ok(stored)
}

#[tauri::command(async)]
pub fn generate_notes(state: State<'_, AppState>, id: String, lang: NotesLang) -> Res<StoredNotes> {
    let setup::Asr::OpenRouter { api_key } = &state.asr else {
        return Err("Notes need an OpenRouter API key (OPENROUTER_API_KEY).".into());
    };
    if !state.notes_busy.lock().unwrap().insert(id.clone()) {
        return Err("Notes for this meeting are already being generated.".into());
    }
    let result = OpenRouterLlm::new(NOTES_MODEL, api_key)
        .map_err(anyhow::Error::from)
        .and_then(|llm| make_notes(&state.library, &id, lang, &llm, NOTES_MODEL));
    state.notes_busy.lock().unwrap().remove(&id);
    result.map_err(err)
}

#[tauri::command]
pub fn save_notes(state: State<AppState>, id: String, notes: Notes) -> Res<StoredNotes> {
    state.library.edit_notes(&id, notes).map_err(err)
}
```

Register in `lib.rs`'s `generate_handler!`: `commands::generate_notes, commands::save_notes,` after `commands::export_meeting`.

- [ ] **Step 3: Run tests and clippy**

Run (in `app/src-tauri`): `cargo test 2>&1 | grep -E "test result|FAILED"` and `cargo clippy --all-targets 2>&1 | grep -E "^(warning|error)"`
Expected: all pass, no clippy output.

- [ ] **Step 4: Stage**

```bash
git add app/src-tauri/src/commands.rs app/src-tauri/src/lib.rs
```
Commit message: `feat(app): generate and save meeting notes`

---

### Task 11: Notes panel in the UI

No frontend test runner exists; the check is `tsc` plus the manual check in Task 12.

**Files:**
- Create: `app/src/components/NotesPanel.tsx`
- Modify: `app/src/api.ts`, `app/src/strings.ts`, `app/src/components/TranscriptPane.tsx`, `app/src/styles.css`

- [ ] **Step 1: API types and calls**

`api.ts`, after `Speaker`:
```ts
export type NotesLang = "id" | "en";

export interface ActionItem {
  task: string;
  owner: string | null;
  due: string | null;
}

export interface Topic {
  title: string;
  points: string[];
}

export interface Notes {
  lang: NotesLang;
  summary: string;
  decisions: string[];
  action_items: ActionItem[];
  topics: Topic[];
}

export interface StoredNotes {
  notes: Notes;
  model: string;
  created_at: number;
  edited: boolean;
}
```
`MeetingDetail` gains `notes: StoredNotes | null;`. In `api`, after `exportMeeting`:
```ts
  generateNotes: (id: string, lang: NotesLang) => invoke<StoredNotes>("generate_notes", { id, lang }),
  saveNotes: (id: string, notes: Notes) => invoke<StoredNotes>("save_notes", { id, notes }),
```

- [ ] **Step 2: Strings**

`strings.ts`, after `confirmDeleteBody`:
```ts
  notes: "Notes",
  notesLanguage: "Notes language",
  notesLangs: { id: "Indonesian", en: "English" },
  generateNotes: "Generate notes",
  regenerateNotes: "Regenerate",
  generatingNotes: "Generating notes…",
  confirmRegenerateTitle: "Regenerate notes?",
  confirmRegenerateBody: "Your edits to the notes will be replaced.",
  notesOwner: "owner",
  notesDue: "due",
  notesHeadings: {
    id: { summary: "Ringkasan", decisions: "Keputusan", actions: "Action item", topics: "Topik" },
    en: { summary: "Summary", decisions: "Decisions", actions: "Action items", topics: "Topics" },
  },
```

- [ ] **Step 3: The panel**

`app/src/components/NotesPanel.tsx`:
```tsx
import { useState } from "react";
import { api, type Notes, type NotesLang, type StoredNotes } from "../api";
import { S } from "../strings";
import { Confirm } from "./Confirm";

interface Props {
  id: string;
  stored: StoredNotes | null;
  onError: (e: unknown) => void;
  onChange: (stored: StoredNotes) => void;
}

/** Generate, show and edit a meeting's notes (meeting-notes spec §4.4). */
export function NotesPanel({ id, stored, onError, onChange }: Props) {
  const [lang, setLang] = useState<NotesLang>(stored?.notes.lang ?? "id");
  const [busy, setBusy] = useState(false);
  const [confirming, setConfirming] = useState(false);

  async function generate() {
    setConfirming(false);
    setBusy(true);
    try {
      onChange(await api.generateNotes(id, lang));
    } catch (e) {
      onError(e);
    }
    setBusy(false);
  }

  const save = (notes: Notes) => api.saveNotes(id, notes).then(onChange).catch(onError);

  return (
    <section className="notes">
      <div className="row">
        <h3>{S.notes}</h3>
        <div className="row-actions">
          <select aria-label={S.notesLanguage} value={lang} disabled={busy} onChange={(e) => setLang(e.target.value as NotesLang)}>
            <option value="id">{S.notesLangs.id}</option>
            <option value="en">{S.notesLangs.en}</option>
          </select>
          <button
            className={stored ? "secondary" : "primary"}
            disabled={busy}
            onClick={() => (stored?.edited ? setConfirming(true) : generate())}
          >
            {busy ? S.generatingNotes : stored ? S.regenerateNotes : S.generateNotes}
          </button>
        </div>
      </div>
      {stored && <NotesBody notes={stored.notes} onSave={save} />}
      {confirming && (
        <Confirm
          title={S.confirmRegenerateTitle}
          body={S.confirmRegenerateBody}
          confirmLabel={S.regenerateNotes}
          onConfirm={generate}
          onCancel={() => setConfirming(false)}
        />
      )}
    </section>
  );
}

/** Replaces item `i`, or removes it when `value` is null. */
function replaced<T>(list: T[], i: number, value: T | null): T[] {
  return value === null ? list.filter((_, j) => j !== i) : list.map((x, j) => (j === i ? value : x));
}

function NotesBody({ notes, onSave }: { notes: Notes; onSave: (notes: Notes) => void }) {
  const h = S.notesHeadings[notes.lang];
  return (
    <div className="notes-body">
      <h4>{h.summary}</h4>
      <Editable text={notes.summary} onSave={(summary) => onSave({ ...notes, summary })} />

      {notes.decisions.length > 0 && (
        <>
          <h4>{h.decisions}</h4>
          <ul>
            {notes.decisions.map((d, i) => (
              <li key={i}>
                <Editable text={d} onSave={(t) => onSave({ ...notes, decisions: replaced(notes.decisions, i, t || null) })} />
              </li>
            ))}
          </ul>
        </>
      )}

      {notes.action_items.length > 0 && (
        <>
          <h4>{h.actions}</h4>
          <ul>
            {notes.action_items.map((a, i) => {
              const set = (item: typeof a | null) => onSave({ ...notes, action_items: replaced(notes.action_items, i, item) });
              return (
                <li key={i}>
                  <Editable text={a.task} onSave={(task) => set(task ? { ...a, task } : null)} />
                  <span className="action-meta">
                    {" — "}
                    <Editable text={a.owner ?? ""} placeholder={S.notesOwner} onSave={(owner) => set({ ...a, owner: owner || null })} />
                    {", "}
                    <Editable text={a.due ?? ""} placeholder={S.notesDue} onSave={(due) => set({ ...a, due: due || null })} />
                  </span>
                </li>
              );
            })}
          </ul>
        </>
      )}

      {notes.topics.length > 0 && (
        <>
          <h4>{h.topics}</h4>
          {notes.topics.map((t, i) => {
            const set = (topic: typeof t | null) => onSave({ ...notes, topics: replaced(notes.topics, i, topic) });
            return (
              <div key={i} className="notes-topic">
                <strong>
                  <Editable text={t.title} onSave={(title) => set(title ? { ...t, title } : null)} />
                </strong>
                <ul>
                  {t.points.map((p, j) => (
                    <li key={j}>
                      <Editable text={p} onSave={(point) => set({ ...t, points: replaced(t.points, j, point || null) })} />
                    </li>
                  ))}
                </ul>
              </div>
            );
          })}
        </>
      )}
    </div>
  );
}

/** Text edited in place: Enter or blur saves the trimmed text, Escape restores it. */
function Editable({ text, placeholder, onSave }: { text: string; placeholder?: string; onSave: (text: string) => void }) {
  return (
    <span
      // Keyed on the text so an outside change remounts the node instead of fighting the edit.
      key={text}
      className="editable"
      contentEditable="plaintext-only"
      suppressContentEditableWarning
      spellCheck={false}
      data-placeholder={placeholder}
      onKeyDown={(e) => {
        if (e.key === "Enter") {
          e.preventDefault();
          e.currentTarget.blur();
        } else if (e.key === "Escape") {
          e.currentTarget.textContent = text;
          e.currentTarget.blur();
        }
      }}
      onBlur={(e) => {
        const value = (e.currentTarget.textContent ?? "").trim();
        if (value !== text) onSave(value);
      }}
    >
      {text}
    </span>
  );
}
```

- [ ] **Step 4: Show it in the transcript pane**

`TranscriptPane.tsx`: `import { NotesPanel } from "./NotesPanel";`. Between the `<audio …/>` element and `<ol className="segments">`:
```tsx
      <NotesPanel
        id={id}
        stored={detail.notes}
        onError={onError}
        onChange={(notes) => setDetail((d) => d && { ...d, notes })}
      />
```

- [ ] **Step 5: Styles**

`styles.css`, after the `.text:focus` rule:
```css
.notes { display: grid; gap: 6px; background: var(--surface); border: 1px solid var(--line); border-radius: 8px; padding: 12px 14px; }
.notes h3 { margin: 0; }
.notes-body h4 { margin: 10px 0 4px; font-size: 11px; text-transform: uppercase; letter-spacing: 0.08em; color: var(--muted); font-weight: 500; }
.notes-body ul { margin: 0; padding-left: 18px; display: grid; gap: 2px; }
.notes-topic { margin-top: 4px; }
.editable { padding: 0 3px; border-radius: 3px; }
.editable:focus { outline: 1.5px solid var(--progress); }
.editable:empty::before { content: attr(data-placeholder); color: var(--muted); }
.action-meta { color: var(--muted); }
```

- [ ] **Step 6: Type-check**

Run (in `app/`): `npx tsc --noEmit && echo ok`
Expected: `ok`.

- [ ] **Step 7: Stage**

```bash
git add app/src/api.ts app/src/strings.ts app/src/components/NotesPanel.tsx app/src/components/TranscriptPane.tsx app/src/styles.css
```
Commit message: `feat(app): notes panel above the transcript`

---

### Task 12: Verification, docs and manual check

- [ ] **Step 1: Full checks**

```bash
export PATH="/opt/homebrew/opt/rustup/bin:$PATH"
cargo test --workspace 2>&1 | grep -E "test result|FAILED"
cargo clippy --workspace --all-targets 2>&1 | grep -E "^(warning|error)"
cargo fmt --all -- --check && echo fmt-ok
(cd app && npx tsc --noEmit && echo tsc-ok)
(cd eval && uv run pytest -q 2>&1 | tail -1)
```
Expected: all tests pass, no clippy output, `fmt-ok`, `tsc-ok`, pytest passes.

- [ ] **Step 2: Spec "As built"**

In `docs/superpowers/specs/2026-10-03-meeting-notes-design.md`: set **Status** to `Implemented (manual check pending)`; in §8 (below the comparison results from Task 7), record the deviation (`generate` takes segments with display names; no `Line` type) and anything else that changed during implementation.

Commit message: `docs: meeting notes as built`

- [ ] **Step 3: Build the app and hand over the manual check (user)**

```bash
cd app && npx tauri build --debug --bundles app
```
The rebuild resets the system-audio and possibly microphone permission (see memory `rebuild-resets-audio-permission`). The user then:
1. Opens a transcribed meeting, picks Indonesian, presses **Generate notes**; notes appear in about a minute.
2. Edits a decision, clears an action item (it disappears), edits an owner.
3. Presses **Regenerate** with English. A confirmation appears because the notes were edited, and after the user confirms, English notes replace them.
4. Exports Markdown and Word; both show the notes before the transcript.

Record the outcome in spec §8 and set the status to `Implemented`.
