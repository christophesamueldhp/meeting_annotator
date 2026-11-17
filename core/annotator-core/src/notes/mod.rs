//! Meeting notes from a transcript with an LLM (spec 2026-10-03-meeting-notes-design.md).

pub mod openrouter;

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
            parse_reply(&llm.complete(&system, &again)?).map_err(Error::NotesFormat)?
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

/// Reads the first `{` to the last `}` of `reply`, so code fences and chatter around it pass.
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
            failed: false,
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
        assert_eq!(notes.action_items[0].owner.as_deref(), Some("Budi"));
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
    fn missing_lists_and_nulls_become_defaults() {
        let llm = FakeLlm::new(&[
            r#"{"summary": "S", "action_items": [{"task": "T", "owner": null}], "topics": [{"title": "X"}]}"#,
        ]);
        let notes = generate(&[seg("Rina", 0.0, "Halo.")], NotesLang::Id, &llm).unwrap();
        assert!(notes.decisions.is_empty());
        assert_eq!(
            notes.action_items[0],
            ActionItem {
                task: "T".into(),
                owner: None,
                due: None
            }
        );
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
                ActionItem {
                    task: "Kirim deck".into(),
                    owner: Some("Budi".into()),
                    due: Some("Jumat".into()),
                },
                ActionItem {
                    task: "Cek SSL".into(),
                    owner: None,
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
