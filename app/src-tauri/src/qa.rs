use std::cmp::Reverse;
use std::collections::{HashMap, HashSet};

use annotator_core::pipeline::CancelToken;
use annotator_core::qa::QaSource;
use annotator_core::transcript::Segment;
use anyhow::Result;

use crate::inbox::keyed_actions;
use crate::library::{Library, MeetingAnnotations, Meta, Status, display_name};

const MAX_PASSAGES: usize = 24;
const MAX_MEETINGS: usize = 8;
const EVIDENCE_BUDGET: usize = 16_000;

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Kind {
    Summary,
    Opening,
    Note,
    Annotation,
    Transcript,
}

#[derive(Default)]
struct Anchor<'a> {
    segment: Option<(usize, &'a Segment, &'a str)>,
    time: Option<f64>,
}

impl<'a> Anchor<'a> {
    fn at_segment(index: usize, segment: &'a Segment, speaker: &'a str) -> Self {
        Self {
            segment: Some((index, segment, speaker)),
            time: Some(segment.start),
        }
    }

    fn from_sources(
        sources: &[usize],
        segments: &'a [Segment],
        speakers: &'a HashMap<&'a str, String>,
    ) -> Self {
        sources
            .iter()
            .find_map(|&index| {
                let segment = segments.get(index).filter(|segment| !segment.failed)?;
                let speaker = speakers
                    .get(segment.speaker.as_str())
                    .map_or(segment.speaker.as_str(), String::as_str);
                Some(Self::at_segment(index, segment, speaker))
            })
            .unwrap_or_default()
    }
}

struct Passage {
    score: usize,
    kind: Kind,
    cost: usize,
    source: QaSource,
}

impl Passage {
    fn rank(&self) -> (Reverse<usize>, Kind, Reverse<u64>) {
        (
            Reverse(self.score),
            self.kind,
            Reverse(self.source.created_at),
        )
    }
}

struct Evidence<'a> {
    meta: &'a Meta,
    terms: &'a QuestionTerms,
    word_buf: &'a mut String,
    passages: Vec<Passage>,
}

impl Evidence<'_> {
    fn add(&mut self, kind: Kind, excerpt: String, anchor: Anchor<'_>, context_score: usize) {
        let speaker = anchor.segment.map_or("", |(_, _, speaker)| speaker);
        let score =
            (2 * self.terms.overlap([excerpt.as_str(), speaker], self.word_buf)).max(context_score);
        self.add_scored(kind, excerpt, anchor, score);
    }

    fn add_scored(&mut self, kind: Kind, mut excerpt: String, anchor: Anchor<'_>, score: usize) {
        let text = excerpt.trim();
        if text.is_empty() {
            return;
        }
        if text.len() != excerpt.len() {
            excerpt = text.to_owned();
        }
        let speaker = anchor.segment.map(|(_, _, speaker)| speaker);
        let cost = 100
            + json_text_len(&excerpt)
            + json_text_len(&self.meta.title)
            + speaker.map_or(0, json_text_len);
        if cost > EVIDENCE_BUDGET {
            return;
        }
        self.passages.push(Passage {
            score,
            kind,
            cost,
            source: QaSource {
                source_id: 0,
                meeting_id: self.meta.id.clone(),
                meeting_title: self.meta.title.clone(),
                created_at: self.meta.created_at,
                speaker: speaker.map(str::to_owned),
                timestamp_s: anchor.time,
                segment_index: anchor.segment.map(|(index, _, _)| index),
                excerpt,
            },
        });
    }
}

fn json_text_len(text: &str) -> usize {
    text.bytes()
        .map(|byte| match byte {
            b'"' | b'\\' | b'\n' | b'\r' | b'\t' | 8 | 12 => 2,
            0..=31 => 6,
            _ => 1,
        })
        .sum()
}

fn normalize_word<'a>(raw: &str, buf: &'a mut String) -> &'a str {
    buf.clear();
    for ch in raw.chars() {
        for lower in ch.to_lowercase() {
            buf.push(lower);
        }
    }
    match buf.as_str() {
        "decision" | "decisions" | "keputusan" => "decision",
        "action" | "actions" | "tindakan" => "action",
        "items" => "item",
        "blocked" | "blocker" | "blockers" | "hambatan" | "kendala" => "blocked",
        "client" | "clients" | "klien" => "client",
        other => other,
    }
}

const STOP: &[&str] = &[
    "a",
    "an",
    "and",
    "are",
    "about",
    "across",
    "all",
    "at",
    "be",
    "can",
    "could",
    "did",
    "do",
    "for",
    "from",
    "give",
    "happened",
    "how",
    "in",
    "is",
    "it",
    "last",
    "me",
    "meeting",
    "meetings",
    "my",
    "of",
    "on",
    "or",
    "our",
    "recent",
    "recently",
    "still",
    "summarize",
    "summarise",
    "summary",
    "tell",
    "the",
    "this",
    "to",
    "was",
    "were",
    "what",
    "when",
    "where",
    "which",
    "who",
    "with",
    "would",
    "you",
    "ada",
    "apa",
    "apakah",
    "atau",
    "bagaimana",
    "baru",
    "bisa",
    "dalam",
    "dan",
    "dari",
    "dengan",
    "di",
    "ini",
    "itu",
    "kapan",
    "ke",
    "kemarin",
    "kita",
    "mana",
    "masih",
    "minta",
    "pada",
    "rapat",
    "ringkas",
    "ringkasan",
    "saja",
    "saya",
    "semua",
    "siapa",
    "soal",
    "tentang",
    "terakhir",
    "tolong",
    "untuk",
    "yang",
];

struct QuestionTerms {
    index: HashMap<String, usize>,
}

impl QuestionTerms {
    fn parse(question: &str, buf: &mut String) -> Self {
        let mut index = HashMap::new();
        for raw in question.split(|ch: char| !ch.is_alphanumeric()) {
            if raw.is_empty() {
                continue;
            }
            let word = normalize_word(raw, buf);
            if !STOP.contains(&word) && !index.contains_key(word) {
                let next = index.len();
                index.insert(word.to_owned(), next);
            }
        }
        Self { index }
    }

    fn overlap<'a>(&self, texts: impl IntoIterator<Item = &'a str>, buf: &mut String) -> usize {
        let total = self.index.len();
        if total == 0 {
            return 0;
        }
        if total <= 64 {
            let mut seen = 0u64;
            let all = if total == 64 {
                u64::MAX
            } else {
                (1u64 << total) - 1
            };
            for text in texts {
                for raw in text.split(|ch: char| !ch.is_alphanumeric()) {
                    if raw.is_empty() {
                        continue;
                    }
                    let word = normalize_word(raw, buf);
                    if let Some(&bit) = self.index.get(word) {
                        seen |= 1u64 << bit;
                        if seen == all {
                            return total;
                        }
                    }
                }
            }
            seen.count_ones() as usize
        } else {
            let mut seen = vec![false; total];
            let mut count = 0;
            for text in texts {
                for raw in text.split(|ch: char| !ch.is_alphanumeric()) {
                    if raw.is_empty() {
                        continue;
                    }
                    let word = normalize_word(raw, buf);
                    if let Some(&idx) = self.index.get(word)
                        && !seen[idx]
                    {
                        seen[idx] = true;
                        count += 1;
                        if count == total {
                            return total;
                        }
                    }
                }
            }
            count
        }
    }
}

fn segment_text(segment: &Segment) -> Option<&str> {
    let text = segment.text.trim();
    (!segment.failed && !text.is_empty()).then_some(text)
}

fn scratchpad_time(line: &str) -> Option<f64> {
    let (stamp, _) = line.strip_prefix('[')?.split_once(']')?;
    let (clock, seconds) = stamp.rsplit_once(':')?;
    let seconds = seconds.parse::<u32>().ok().filter(|&value| value < 60)?;
    let minutes = if let Some((hours, minutes)) = clock.split_once(':') {
        let hours = hours.parse::<u32>().ok()?;
        let minutes = minutes.parse::<u32>().ok().filter(|&value| value < 60)?;
        60.0 * f64::from(hours) + f64::from(minutes)
    } else {
        f64::from(clock.parse::<u32>().ok()?)
    };
    Some(60.0 * minutes + f64::from(seconds))
}

fn passages(
    lib: &Library,
    meta: &Meta,
    terms: &QuestionTerms,
    single: bool,
    word_buf: &mut String,
) -> Vec<Passage> {
    let id = &meta.id;
    let annotations = lib.load_annotations_cached(id).ok();
    let annotations_empty = annotations
        .as_deref()
        .is_none_or(MeetingAnnotations::is_empty);
    if !single && meta.status != Status::Ready && annotations_empty {
        return Vec::new();
    }
    let transcript = lib.load_transcript_cached(id).ok().flatten();
    let segments = transcript
        .as_deref()
        .map_or(&[][..], |t| t.segments.as_slice());
    let mut speakers: HashMap<&str, String> = HashMap::new();
    for segment in segments {
        speakers
            .entry(segment.speaker.as_str())
            .or_insert_with(|| display_name(meta, &segment.speaker));
    }
    let completed_actions = annotations
        .as_deref()
        .map_or(&[][..], |a| a.completed_actions.as_slice());
    let mut evidence = Evidence {
        meta,
        terms,
        word_buf,
        passages: Vec::new(),
    };
    if let Some(stored) = lib
        .load_notes_cached(id)
        .ok()
        .flatten()
        .filter(|stored| !stored.outdated)
    {
        let notes = &stored.notes;
        evidence.add(Kind::Summary, notes.summary.clone(), Anchor::default(), 0);
        for (index, text) in notes.decisions.iter().enumerate() {
            if text.trim().is_empty() {
                continue;
            }
            let sources = notes
                .decision_sources
                .get(index)
                .map_or(&[][..], Vec::as_slice);
            evidence.add(
                Kind::Note,
                format!("Decision: {text}"),
                Anchor::from_sources(sources, segments, &speakers),
                0,
            );
        }
        for (item, key) in keyed_actions(&notes.action_items).flatten() {
            if item.task.trim().is_empty() {
                continue;
            }
            let status = if completed_actions.contains(&key) {
                "Completed"
            } else {
                "Open"
            };
            let owner = item
                .assignee
                .as_deref()
                .map(|name| format!(" · Assignee: {name}"))
                .unwrap_or_default();
            let due = item
                .due
                .as_deref()
                .map(|date| format!(" · Due: {date}"))
                .unwrap_or_default();
            evidence.add(
                Kind::Note,
                format!("{status} action item: {}{owner}{due}", item.task),
                Anchor::from_sources(&item.sources, segments, &speakers),
                0,
            );
        }
        for topic in &notes.topics {
            let text = std::iter::once(topic.title.as_str())
                .chain(topic.points.iter().map(String::as_str))
                .filter(|text| !text.trim().is_empty())
                .collect::<Vec<_>>()
                .join(" · ");
            evidence.add(
                Kind::Note,
                text,
                Anchor::from_sources(&topic.sources, segments, &speakers),
                0,
            );
        }
    }
    if let Some(annotations) = annotations.as_deref() {
        for line in annotations
            .scratchpad
            .lines()
            .map(str::trim)
            .filter(|line| !line.is_empty())
        {
            evidence.add(
                Kind::Annotation,
                format!("Scratchpad: {line}"),
                Anchor {
                    time: scratchpad_time(line),
                    ..Anchor::default()
                },
                0,
            );
        }
        for marker in &annotations.live_markers {
            evidence.add(
                Kind::Annotation,
                format!("Live {} marker: {}", marker.tag.as_str(), marker.label),
                Anchor {
                    time: Some(marker.time),
                    ..Anchor::default()
                },
                0,
            );
        }
        for bookmark in &annotations.bookmarks {
            let mut anchor = Anchor::from_sources(&[bookmark.segment_index], segments, &speakers);
            let text = anchor
                .segment
                .and_then(|(_, segment, _)| segment_text(segment))
                .unwrap_or_default();
            anchor.time = anchor.time.or(Some(bookmark.start));
            evidence.add(
                Kind::Annotation,
                format!(
                    "{} bookmark: {} {text}",
                    bookmark.tag.as_str(),
                    bookmark.note
                ),
                anchor,
                0,
            );
        }
    }
    let scores = segments
        .iter()
        .map(|segment| {
            segment_text(segment).map_or(0, |text| {
                let speaker = speakers[segment.speaker.as_str()].as_str();
                terms.overlap([text, speaker], evidence.word_buf)
            })
        })
        .collect::<Vec<_>>();
    let mut opening = true;
    for (index, segment) in segments.iter().enumerate() {
        if let Some(text) = segment_text(segment) {
            let adjacent = index
                .checked_sub(1)
                .and_then(|previous| scores.get(previous))
                .into_iter()
                .chain(scores.get(index + 1))
                .copied()
                .max()
                .unwrap_or(0);
            let kind = if opening {
                Kind::Opening
            } else {
                Kind::Transcript
            };
            let previous_count = evidence.passages.len();
            let speaker = speakers[segment.speaker.as_str()].as_str();
            evidence.add_scored(
                kind,
                text.into(),
                Anchor::at_segment(index, segment, speaker),
                (2 * scores[index]).max((2 * adjacent).saturating_sub(1)),
            );
            opening = opening && previous_count == evidence.passages.len();
        }
    }
    evidence.passages.sort_by_key(Passage::rank);
    evidence.passages
}

pub fn collect_sources(
    lib: &Library,
    question: &str,
    meeting_id: Option<&str>,
) -> Result<(Vec<QaSource>, usize)> {
    collect(lib, question, meeting_id, &CancelToken::default())
}

pub(crate) fn collect(
    lib: &Library,
    question: &str,
    meeting_id: Option<&str>,
    cancel: &CancelToken,
) -> Result<(Vec<QaSource>, usize)> {
    let mut word_buf = String::with_capacity(64);
    let terms = QuestionTerms::parse(question, &mut word_buf);
    let mut primary = Vec::new();
    let mut secondary = Vec::new();
    if let Some(id) = meeting_id {
        secondary = passages(lib, &lib.load(id)?, &terms, true, &mut word_buf);
        if secondary.len() > MAX_PASSAGES
            || secondary.iter().map(|item| item.cost).sum::<usize>() > EVIDENCE_BUDGET
        {
            if let Some(index) = secondary.iter().position(|item| item.kind == Kind::Summary) {
                primary.push(secondary.remove(index));
            }
            if let Some(index) = secondary
                .iter()
                .position(|item| item.kind == Kind::Annotation)
            {
                primary.push(secondary.remove(index));
            }
        }
    } else {
        let mut meetings = Vec::new();
        for meta in lib.list()? {
            if cancel.is_cancelled() {
                return Err(annotator_core::Error::Cancelled.into());
            }
            let mut items = passages(lib, &meta, &terms, false, &mut word_buf);
            let Some(best) = items.first() else { continue };
            let score = best.score + 2 * terms.overlap([meta.title.as_str()], &mut word_buf);
            if score == 0 {
                items.sort_by_key(|item| item.kind);
                items.truncate(2);
            } else if best.score > 0 {
                items.retain(|item| item.score > 0);
            }
            items.truncate(MAX_PASSAGES);
            meetings.push((Reverse(score), Reverse(meta.created_at), items));
        }
        meetings.sort_by_key(|(score, date, _)| (*score, *date));
        meetings.truncate(MAX_MEETINGS);
        let best_score = meetings.first().map(|(score, ..)| score.0).unwrap_or(0);
        for (Reverse(score), _, items) in meetings {
            if score == 0 && best_score > 0 {
                break;
            }
            let mut items = items.into_iter();
            primary.extend(items.next());
            secondary.extend(items);
        }
        secondary.sort_by_key(Passage::rank);
    }
    let mut remaining = EVIDENCE_BUDGET;
    let mut sources = Vec::new();
    for item in primary.into_iter().chain(secondary) {
        if sources.len() == MAX_PASSAGES {
            break;
        }
        if item.cost <= remaining {
            remaining -= item.cost;
            let mut source = item.source;
            source.source_id = sources.len() + 1;
            sources.push(source);
        }
    }
    let count = sources
        .iter()
        .map(|item| &item.meeting_id)
        .collect::<HashSet<_>>()
        .len();
    Ok((sources, count))
}

#[cfg(test)]
mod tests {
    use annotator_core::notes::{ActionItem, NoteTemplate, Notes, NotesLang, Topic};
    use annotator_core::transcript::FAILED_CLIP_TEXT;

    use super::*;
    use crate::library::tests::transcript;
    use crate::library::{
        AnnotationTag, LiveMarker, MeetingAnnotations, SegmentBookmark, Source, StoredNotes,
    };

    fn meeting(lib: &Library, title: &str, created_at: u64, lines: &[&str]) -> Meta {
        let mut meta = lib
            .create(title, Source::Recorded, "wav", None, Status::Ready)
            .unwrap();
        meta.created_at = created_at;
        meta.speaker_names
            .insert("SPEAKER_00".into(), "Dina".into());
        lib.save(&meta).unwrap();
        let mut transcript = transcript(&vec!["SPEAKER_00"; lines.len()]);
        for (segment, &line) in transcript.segments.iter_mut().zip(lines) {
            segment.text = line.into();
            segment.failed = line == FAILED_CLIP_TEXT;
        }
        lib.save_transcript(&meta.id, &transcript).unwrap();
        meta
    }

    fn notes(lib: &Library, meta: &Meta, outdated: bool) {
        let notes = Notes {
            lang: NotesLang::En,
            template: NoteTemplate::General,
            summary: "Pilot planning summary.".into(),
            decisions: vec!["Invite the pilot team.".into()],
            decision_sources: vec![vec![1, 8, 2]],
            action_items: vec![ActionItem {
                task: "Send the release checklist.".into(),
                assignee: Some("Dina".into()),
                due: Some("Friday".into()),
                sources: vec![2],
            }],
            topics: vec![Topic {
                title: "Rollout plan".into(),
                points: vec!["Pilot first.".into()],
                sources: vec![0],
            }],
        };
        lib.save_notes(
            &meta.id,
            &StoredNotes {
                model: "test".into(),
                created_at: meta.created_at,
                edited: false,
                outdated,
                redacted_items: 0,
                focus: None,
                notes,
            },
        )
        .unwrap();
    }

    #[test]
    fn reads_current_notes_and_annotations_and_resolves_original_segment_indices() {
        let dir = tempfile::tempdir().unwrap();
        let lib = Library::new(dir.path());
        let meta = meeting(
            &lib,
            "Team planning",
            10,
            &["Introduction", FAILED_CLIP_TEXT, "Pilot confirmed"],
        );
        meeting(&lib, "Other meeting", 20, &["Pilot rejected"]);
        notes(&lib, &meta, false);
        lib.save_annotations(
            &meta.id,
            &MeetingAnnotations {
                scratchpad: "[00:01] Check inventory".into(),
                completed_actions: vec![r#"["Send the release checklist.",0]"#.into()],
                live_markers: vec![LiveMarker {
                    id: "marker".into(),
                    time: 0.8,
                    tag: AnnotationTag::Key,
                    label: "Budget check".into(),
                    created_at: 11,
                }],
                bookmarks: vec![SegmentBookmark {
                    segment_index: 2,
                    start: 9.0,
                    tag: AnnotationTag::Decision,
                    note: "Approval confirmed".into(),
                    created_at: 11,
                }],
            },
        )
        .unwrap();

        let (sources, count) =
            collect_sources(&lib, "Apa keputusan tentang pilot?", Some(&meta.id)).unwrap();
        assert_eq!(count, 1);
        assert_eq!(sources.len(), 9);
        assert!(sources.iter().all(|source| source.meeting_id == meta.id));
        let find = |text: &str| {
            sources
                .iter()
                .find(|source| source.excerpt.contains(text))
                .unwrap()
        };
        assert!(find("summary").segment_index.is_none());
        let decision = find("Invite the pilot");
        assert_eq!(decision.segment_index, Some(2));
        assert_eq!(decision.timestamp_s, Some(2.0));
        assert_eq!(decision.speaker.as_deref(), Some("Dina"));
        assert!(
            find("Completed action item")
                .excerpt
                .contains("Due: Friday")
        );
        assert_eq!(find("Rollout plan").segment_index, Some(0));
        assert_eq!(find("Budget check").timestamp_s, Some(0.8));
        assert_eq!(find("Approval confirmed").segment_index, Some(2));
        let scratchpad = find("Check inventory");
        assert_eq!(scratchpad.timestamp_s, Some(1.0));
        assert_eq!(scratchpad.segment_index, None);
        assert!(
            !sources
                .iter()
                .any(|source| source.excerpt.contains(FAILED_CLIP_TEXT))
        );

        notes(&lib, &meta, true);
        let (sources, _) = collect_sources(&lib, "pilot", Some(&meta.id)).unwrap();
        assert!(
            !sources
                .iter()
                .any(|source| source.excerpt.contains("Invite the pilot"))
        );
    }

    #[test]
    fn ranks_a_match_and_its_neighbors_above_newer_unrelated_meetings() {
        let dir = tempfile::tempdir().unwrap();
        let lib = Library::new(dir.path());
        let mut lines = vec!["Unrelated detail"; 60];
        lines[47..=49].copy_from_slice(&[
            "Regional handoff",
            "Use a dedicated escrow account.",
            "Follow up Friday",
        ]);
        let relevant = meeting(&lib, "Finance", 5, &lines);
        meeting(&lib, "Standup", 10, &["The dashboard is ready."]);
        let (sources, count) = collect_sources(&lib, "Apa keputusan soal ESCROW?", None).unwrap();
        assert_eq!(count, 1);
        assert_eq!(sources.first().unwrap().meeting_id, relevant.id);
        assert_eq!(sources.first().unwrap().segment_index, Some(48));
        assert_eq!(
            sources
                .iter()
                .filter_map(|source| source.segment_index)
                .collect::<Vec<_>>(),
            [48, 47, 49]
        );
    }

    #[test]
    fn bounds_recent_summary_fallback_and_skips_unreadable_files() {
        let dir = tempfile::tempdir().unwrap();
        let lib = Library::new(dir.path());
        assert_eq!(
            collect_sources(&lib, "Summarize recent meetings", None).unwrap(),
            (vec![], 0)
        );
        let mut ids = Vec::new();
        for date in 1..=12 {
            let meta = meeting(&lib, &format!("Team {date}"), date, &["Opening point"]);
            if date % 2 == 0 {
                notes(&lib, &meta, false);
            }
            ids.push(meta.id);
        }
        let broken = meeting(&lib, "Broken", 13, &["Unavailable"]);
        std::fs::write(dir.path().join(broken.id).join("transcript.json"), "{").unwrap();
        let (sources, count) = collect_sources(&lib, "Summarize recent meetings", None).unwrap();
        assert_eq!(count, MAX_MEETINGS);
        assert_eq!(sources[0].meeting_id, ids[11]);
        assert!(sources[0].excerpt.contains("summary"));
        assert!(
            sources
                .iter()
                .all(|source| source.created_at >= 5 && source.created_at <= 12)
        );
        assert!(sources.len() <= MAX_PASSAGES);
        assert!(
            sources
                .iter()
                .enumerate()
                .all(|(index, source)| source.source_id == index + 1)
        );
    }

    #[test]
    fn a_long_meeting_keeps_relevant_evidence_and_annotations_within_budget() {
        let dir = tempfile::tempdir().unwrap();
        let lib = Library::new(dir.path());
        let long = "é".repeat(600);
        let mut lines = vec![long.as_str(); 50];
        lines[40] = "The finance team chose escrow.";
        let meta = meeting(&lib, "Finance", 10, &lines);
        notes(&lib, &meta, false);
        lib.save_annotations(
            &meta.id,
            &MeetingAnnotations {
                scratchpad: "Double-check wire instructions".into(),
                ..MeetingAnnotations::default()
            },
        )
        .unwrap();
        let (sources, count) =
            collect_sources(&lib, "What did finance say about escrow?", Some(&meta.id)).unwrap();
        assert_eq!(count, 1);
        assert!(
            sources
                .iter()
                .any(|source| source.segment_index == Some(40))
        );
        assert!(
            sources
                .iter()
                .any(|source| source.excerpt.starts_with("Scratchpad:"))
        );
        assert!(sources.len() <= MAX_PASSAGES);
        let cost = sources
            .iter()
            .map(|source| {
                100 + json_text_len(&source.excerpt)
                    + json_text_len(&source.meeting_title)
                    + source.speaker.as_deref().map_or(0, json_text_len)
            })
            .sum::<usize>();
        assert!(cost <= EVIDENCE_BUDGET);
    }

    #[test]
    fn question_terms_overlap_handles_synonyms_unicode_and_over_64_terms() {
        let mut buf = String::new();
        let terms = QuestionTerms::parse("Keputusan soal hambatan klien Équipe", &mut buf);
        assert_eq!(
            terms.overlap(["Decisions on client blockers for équipe"], &mut buf),
            4
        );
        assert_eq!(terms.overlap(["decisions decisions"], &mut buf), 1);

        let empty = QuestionTerms::parse("What is the summary?", &mut buf);
        assert_eq!(empty.overlap(["Anything here"], &mut buf), 0);

        let many_question = (0..80)
            .map(|i| format!("term{i}"))
            .collect::<Vec<_>>()
            .join(" ");
        let many = QuestionTerms::parse(&many_question, &mut buf);
        assert_eq!(many.overlap(["term0 term63 term64 term79 term0"], &mut buf), 4);
    }
}
