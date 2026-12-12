pub mod openrouter;

use std::collections::HashSet;

use serde::{Deserialize, Serialize};

use crate::pipeline::CancelToken;
use crate::transcript::{Segment, format_timestamp};
use crate::{Error, Result};

/// Transcripts above this many estimated tokens are split before notes generation.
pub const MAX_PROMPT_TOKENS: usize = 100_000;
const MAX_CHUNKS: usize = 50;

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

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct ActionItem {
    pub task: String,
    #[serde(alias = "owner")]
    pub assignee: Option<String>,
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
    fn complete_cancel(&self, system: &str, user: &str, _cancel: &CancelToken) -> Result<String> {
        self.complete(system, user)
    }
    fn name(&self) -> String;
}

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
    generate_cancel(segments, lang, llm, &CancelToken::default())
}

pub fn generate_cancel(
    segments: &[Segment],
    lang: NotesLang,
    llm: &dyn LlmEngine,
    cancel: &CancelToken,
) -> Result<Notes> {
    generate_with_budget(segments, lang, llm, cancel, MAX_PROMPT_TOKENS)
}

pub fn generate_with_budget(
    segments: &[Segment],
    lang: NotesLang,
    llm: &dyn LlmEngine,
    cancel: &CancelToken,
    max_prompt_tokens: usize,
) -> Result<Notes> {
    cancel.check()?;
    let text = transcript_text(segments);
    if text.is_empty() {
        return Err(Error::Notes("the transcript is empty".into()));
    }
    let system = system_prompt(lang);
    if text.chars().count() / 3 <= max_prompt_tokens {
        return complete_notes(&system, &format!("Transcript:\n{text}"), lang, llm, cancel);
    }

    let chunks = transcript_chunks(&text, max_prompt_tokens.saturating_mul(3))?;
    let map_system = format!(
        "{system}\nThis transcript is one part of a longer meeting. Keep these notes concise. \
         Record any decisions or action items that the speakers revise or cancel so the final notes can reconcile them."
    );
    let mut mapped = Vec::with_capacity(chunks.len());
    for chunk in chunks {
        mapped.push(complete_notes(
            &map_system,
            &format!("Transcript:\n{chunk}"),
            lang,
            llm,
            cancel,
        )?);
    }
    let combined = serde_json::to_string(&mapped).expect("notes are always serializable");
    if combined.chars().count() / 3 > MAX_PROMPT_TOKENS {
        return Err(Error::Notes(
            "the partial notes are too long to merge in one request".into(),
        ));
    }
    let reduce_system = format!(
        "{system}\nUse the partial notes as your source. Merge them into one set of meeting notes. \
         The parts are in transcript order. Deduplicate decisions and action items. \
         Keep only final decisions and remove superseded or cancelled action items. \
         Merge related topics and order them by first mention."
    );
    let mut notes = complete_notes(
        &reduce_system,
        &format!("Partial notes in transcript order:\n{combined}"),
        lang,
        llm,
        cancel,
    )?;
    let mut decisions = HashSet::new();
    notes
        .decisions
        .retain(|decision| decisions.insert(decision.clone()));
    let mut action_items = HashSet::new();
    notes
        .action_items
        .retain(|item| action_items.insert(item.clone()));
    Ok(notes)
}

fn transcript_chunks(text: &str, max_chars: usize) -> Result<Vec<String>> {
    let too_long = || {
        Error::Notes(format!(
            "the transcript is too long for notes (limit {MAX_CHUNKS} chunks)"
        ))
    };
    if max_chars == 0 {
        return Err(too_long());
    }
    let mut chunks: Vec<String> = Vec::new();
    let mut last_chars = 0;
    let mut push = |line: &str, chars: usize| {
        if let Some(last) = chunks.last_mut()
            && last_chars + 1 + chars <= max_chars
        {
            last.push('\n');
            last.push_str(line);
            last_chars += 1 + chars;
        } else {
            if chunks.len() == MAX_CHUNKS {
                return Err(too_long());
            }
            chunks.push(line.to_owned());
            last_chars = chars;
        }
        Ok(())
    };
    for line in text.lines().filter(|line| !line.trim().is_empty()) {
        let chars = line.chars().count();
        if chars <= max_chars {
            push(line, chars)?;
            continue;
        }
        let label = line
            .strip_prefix('[')
            .and_then(|line| line.split_once(": "))
            .map_or("", |(label, _)| &line[..label.len() + 3]);
        let label_chars = label.chars().count();
        let (label, label_chars) = if label_chars <= max_chars / 2 {
            (label, label_chars)
        } else {
            ("", 0)
        };
        let mut rest = &line[label.len()..];
        while !rest.is_empty() {
            let Some((end, next)) = rest.char_indices().nth(max_chars - label_chars) else {
                let fragment = format!("{label}{rest}");
                push(&fragment, fragment.chars().count())?;
                break;
            };
            let end = if next.is_whitespace() {
                end
            } else {
                rest[..end]
                    .rfind(char::is_whitespace)
                    .filter(|&i| i != 0)
                    .unwrap_or(end)
            };
            let fragment = format!("{label}{}", rest[..end].trim_end());
            push(&fragment, fragment.chars().count())?;
            rest = rest[end..].trim_start();
        }
    }
    Ok(chunks)
}

fn complete_notes(
    system: &str,
    user: &str,
    lang: NotesLang,
    llm: &dyn LlmEngine,
    cancel: &CancelToken,
) -> Result<Notes> {
    let complete = |user: &str| {
        cancel.check()?;
        let result = llm.complete_cancel(system, user, cancel);
        cancel.check()?;
        result
    };
    let reply = match parse_reply(&complete(user)?) {
        Ok(reply) => reply,
        Err(e) => {
            let again = format!(
                "{user}\n\nYour previous reply could not be read as JSON ({e}). Reply with the JSON object only."
            );
            parse_reply(&complete(&again)?).map_err(Error::NotesFormat)?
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

/// One `[mm:ss] Name: text` line per run of consecutive segments of one speaker.
pub fn transcript_text(segments: &[Segment]) -> String {
    let mut lines: Vec<String> = Vec::new();
    let mut last: Option<&str> = None;
    for seg in segments {
        let text = seg.text.trim();
        if seg.failed || text.is_empty() {
            continue;
        }
        if last == Some(seg.speaker.as_str())
            && let Some(line) = lines.last_mut()
        {
            line.push(' ');
            line.push_str(text);
        } else {
            lines.push(format!(
                "[{}] {}: {text}",
                format_timestamp(seg.start),
                seg.speaker
            ));
            last = Some(seg.speaker.as_str());
        }
    }
    lines.join("\n")
}

fn system_prompt(lang: NotesLang) -> String {
    format!(
        "You write meeting notes from a transcript. Reply with one JSON object and nothing else:\n\
         {{\"summary\": string, \"decisions\": [string], \
         \"action_items\": [{{\"task\": string, \"assignee\": string or null, \"due\": string or null}}], \
         \"topics\": [{{\"title\": string, \"points\": [string]}}]}}\n\
         Rules:\n\
         - Write in {}. Keep English terms as the speakers used them.\n\
         - Use only what the transcript says. Do not invent facts, names or dates.\n\
         - summary: 3 to 5 sentences.\n\
         - decisions: what the meeting agreed on. If a decision was changed later, give only the final one.\n\
         - action_items: assignee only if that person is named in the transcript, else null; \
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
}

impl ActionItem {
    /// "task — assignee, due" with only the known parts.
    pub fn line(&self) -> String {
        let who_when: Vec<&str> = [self.assignee.as_deref(), self.due.as_deref()]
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
            failed: false,
        }
    }

    const REPLY: &str = r#"{"summary": "Tim membahas promo.",
        "decisions": ["Promo mulai 1 November"],
        "action_items": [{"task": "Kirim deck", "assignee": "Budi", "due": "Jumat"}],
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
    fn transcript_text_leaves_out_clips_that_were_not_transcribed() {
        let text = transcript_text(&[
            seg("Rina", 0.0, "Halo semua."),
            Segment::failed("Rina".into(), 2.0, 3.0),
            seg("Rina", 4.0, "Kita mulai."),
        ]);
        assert_eq!(text, "[00:00] Rina: Halo semua. Kita mulai.");
    }

    #[test]
    fn generate_reads_fenced_json_and_sets_the_language() {
        let llm = FakeLlm::new(&[&format!("Here you go:\n```json\n{REPLY}\n```")]);
        let notes = generate(
            &[seg("Budi", 0.0, "Saya kirim deck Jumat.")],
            NotesLang::Id,
            &llm,
        )
        .unwrap();
        assert_eq!(notes.lang, NotesLang::Id);
        assert_eq!(notes.decisions, ["Promo mulai 1 November"]);
        assert_eq!(notes.action_items[0].assignee.as_deref(), Some("Budi"));
        let calls = llm.calls();
        assert_eq!(calls.len(), 1);
        assert!(calls[0].0.contains("Indonesian"), "{}", calls[0].0);
        assert!(
            calls[0].1.contains("[00:00] Budi: Saya kirim deck Jumat."),
            "{}",
            calls[0].1
        );
    }

    #[test]
    fn generate_asks_again_once_after_an_unreadable_reply() {
        let llm = FakeLlm::new(&["Sorry, I cannot.", REPLY]);
        let notes = generate(&[seg("Rina", 0.0, "Halo.")], NotesLang::En, &llm).unwrap();
        assert_eq!(notes.lang, NotesLang::En);
        let calls = llm.calls();
        assert_eq!(calls.len(), 2);
        assert!(calls[0].0.contains("English"));
        assert!(
            calls[1].1.contains("could not be read as JSON"),
            "{}",
            calls[1].1
        );
    }

    #[test]
    fn generate_fails_after_two_unreadable_replies() {
        let llm = FakeLlm::new(&["nope", "{\"summary\": 3}"]);
        let err = generate(&[seg("Rina", 0.0, "Halo.")], NotesLang::Id, &llm).unwrap_err();
        assert!(err.to_string().contains("unexpected format"), "{err}");
    }

    #[test]
    fn cancellation_during_the_first_reply_prevents_a_format_retry() {
        struct Cancels;
        impl LlmEngine for Cancels {
            fn complete(&self, _: &str, _: &str) -> Result<String> {
                panic!("expected the cancellable call");
            }

            fn complete_cancel(&self, _: &str, _: &str, cancel: &CancelToken) -> Result<String> {
                assert!(
                    !cancel.is_cancelled(),
                    "cancelled calls must not be retried"
                );
                cancel.cancel();
                Ok("invalid JSON".into())
            }

            fn name(&self) -> String {
                "cancels".into()
            }
        }
        let cancel = CancelToken::default();
        let segments = [seg("A", 0.0, "Start the meeting")];
        for _ in 0..2 {
            assert!(matches!(
                generate_cancel(&segments, NotesLang::En, &Cancels, &cancel),
                Err(Error::Cancelled)
            ));
        }
    }

    #[test]
    fn missing_lists_and_nulls_become_defaults() {
        let llm = FakeLlm::new(&[
            r#"{"summary": "S", "action_items": [{"task": "T", "assignee": null}], "topics": [{"title": "X"}]}"#,
        ]);
        let notes = generate(&[seg("Rina", 0.0, "Halo.")], NotesLang::Id, &llm).unwrap();
        assert!(notes.decisions.is_empty());
        assert_eq!(
            notes.action_items[0],
            ActionItem {
                task: "T".into(),
                assignee: None,
                due: None
            }
        );
        assert!(notes.topics[0].points.is_empty());
    }

    #[test]
    fn action_items_saved_with_an_owner_key_still_load() {
        let item: ActionItem =
            serde_json::from_str(r#"{"task": "T", "owner": "Budi", "due": null}"#).unwrap();
        assert_eq!(item.assignee.as_deref(), Some("Budi"));
    }

    #[test]
    fn empty_transcripts_and_more_than_fifty_chunks_are_refused_without_a_call() {
        let llm = FakeLlm::new(&[REPLY]);
        let err = generate(&[seg("Rina", 0.0, "  ")], NotesLang::Id, &llm).unwrap_err();
        assert!(err.to_string().contains("empty"), "{err}");
        let long = "kata ".repeat(25);
        let segments: Vec<_> = (0..=MAX_CHUNKS)
            .map(|i| seg(if i % 2 == 0 { "Rina" } else { "Budi" }, i as f64, &long))
            .collect();
        let err = generate_with_budget(&segments, NotesLang::Id, &llm, &CancelToken::default(), 50)
            .unwrap_err();
        assert!(err.to_string().contains("50 chunks"), "{err}");
        assert!(llm.calls().is_empty());
    }

    #[test]
    fn a_transcript_at_the_budget_uses_the_original_prompt_and_json_retry() {
        let segments = [seg("Rina", 0.0, &"kata ".repeat(25))];
        let transcript = transcript_text(&segments);
        let budget = transcript.chars().count() / 3;
        let llm = FakeLlm::new(&["not JSON", REPLY]);
        generate_with_budget(
            &segments,
            NotesLang::Id,
            &llm,
            &CancelToken::default(),
            budget,
        )
        .unwrap();
        let calls = llm.calls();
        assert_eq!(calls.len(), 2);
        assert_eq!(
            calls[0],
            (
                system_prompt(NotesLang::Id),
                format!("Transcript:\n{transcript}")
            )
        );
        assert!(calls[1].1.contains("could not be read as JSON"));
    }

    #[test]
    fn maps_whole_transcript_lines_then_reduces_partial_notes_in_order() {
        let segments = [
            seg("Rina", 0.0, &"Plan for Friday. ".repeat(7)),
            seg("Budi", 50.0, &"Move it to Monday. ".repeat(6)),
        ];
        let llm = FakeLlm::new(&[
            r#"{"summary":"Part one","decisions":["Ship Friday"]}"#,
            r#"{"summary":"Part two","decisions":["Ship Monday"]}"#,
            r#"{"summary":"Combined","decisions":["Ship Monday","Ship Monday"],"action_items":[{"task":"Notify the team"},{"task":"Notify the team"}],"topics":[{"title":"Release"}]}"#,
        ]);
        let notes =
            generate_with_budget(&segments, NotesLang::En, &llm, &CancelToken::default(), 50)
                .unwrap();
        let calls = llm.calls();
        assert_eq!(calls.len(), 3);
        for ((system, user), segment) in calls[..2].iter().zip(&segments) {
            assert_eq!(
                user,
                &format!(
                    "Transcript:\n{}",
                    transcript_text(std::slice::from_ref(segment))
                )
            );
            assert!(system.contains("one part of a longer meeting"));
        }
        let (system, user) = &calls[2];
        assert!(system.contains("English"));
        assert!(system.contains("Deduplicate decisions and action items"));
        assert!(system.contains("Keep only final decisions"));
        assert!(system.contains("order them by first mention"));
        let partial: Vec<Notes> = serde_json::from_str(user.split_once('\n').unwrap().1).unwrap();
        assert_eq!(partial[0].decisions, ["Ship Friday"]);
        assert_eq!(partial[1].decisions, ["Ship Monday"]);
        assert_eq!(notes.lang, NotesLang::En);
        assert_eq!(notes.summary, "Combined");
        assert_eq!(notes.decisions, ["Ship Monday"]);
        assert_eq!(notes.action_items.len(), 1);
        assert_eq!(notes.action_items[0].task, "Notify the team");
        assert_eq!(notes.topics[0].title, "Release");
    }

    #[test]
    fn splits_long_speaker_segments_on_words_and_preserves_unicode() {
        let chunks = transcript_chunks("[00:11] Rina: café שלום selamat pagi", 28).unwrap();
        assert_eq!(
            chunks,
            ["[00:11] Rina: café שלום", "[00:11] Rina: selamat pagi"]
        );
        assert_eq!(
            transcript_chunks("こんにちは", 3).unwrap(),
            ["こんに", "ちは"]
        );
    }

    #[test]
    fn cancelling_during_a_map_call_skips_the_remaining_maps_and_reduce() {
        struct Cancels(FakeLlm);
        impl LlmEngine for Cancels {
            fn complete(&self, system: &str, user: &str) -> Result<String> {
                self.0.complete(system, user)
            }

            fn complete_cancel(
                &self,
                system: &str,
                user: &str,
                cancel: &CancelToken,
            ) -> Result<String> {
                let result = self.complete(system, user);
                if self.0.calls.lock().unwrap().len() == 2 {
                    cancel.cancel();
                }
                result
            }

            fn name(&self) -> String {
                "cancel-on-second-map".into()
            }
        }
        let llm = Cancels(FakeLlm::new(&[REPLY, REPLY]));
        let segments = [seg("Rina", 0.0, &"kata ".repeat(100))];
        let cancel = CancelToken::default();
        assert!(matches!(
            generate_with_budget(&segments, NotesLang::Id, &llm, &cancel, 50),
            Err(Error::Cancelled)
        ));
        assert_eq!(llm.0.calls().len(), 2);
        assert!(
            llm.0
                .calls()
                .iter()
                .all(|(system, _)| system.contains("one part of a longer meeting"))
        );
    }

    #[test]
    fn markdown_lists_sections_and_skips_empty_ones() {
        let notes = Notes {
            lang: NotesLang::Id,
            summary: "Ringkas.".into(),
            decisions: vec![],
            action_items: vec![
                ActionItem {
                    task: "Kirim deck".into(),
                    assignee: Some("Budi".into()),
                    due: Some("Jumat".into()),
                },
                ActionItem {
                    task: "Cek SSL".into(),
                    assignee: None,
                    due: None,
                },
            ],
            topics: vec![Topic {
                title: "Promo".into(),
                points: vec!["Paket Hemat".into()],
            }],
        };
        assert_eq!(
            notes.to_markdown(),
            "## Ringkasan\n\nRingkas.\n\n## Action item\n\n- Kirim deck — Budi, Jumat\n- Cek SSL\n\n## Topik\n\n### Promo\n\n- Paket Hemat\n"
        );
    }
}
