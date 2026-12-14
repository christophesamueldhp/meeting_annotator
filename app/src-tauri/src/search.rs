use std::cmp::Reverse;
use std::collections::BTreeSet;

use annotator_core::notes::Notes;
use annotator_core::transcript::Segment;
use serde::Serialize;

use crate::library::{AnnotationTag, Library, Meta, named};

const DEFAULT_LIMIT: usize = 50;
const MAX_LIMIT: usize = 100;
const TRANSCRIPT_LIMIT: usize = 5;
const SNIPPET_LENGTH: usize = 144;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum SearchKind {
    Title,
    Speaker,
    Transcript,
    Notes,
    Scratchpad,
    Marker,
    Bookmark,
}

impl SearchKind {
    fn priority(self) -> u8 {
        match self {
            Self::Title => 0,
            Self::Speaker => 1,
            Self::Marker | Self::Bookmark => 2,
            Self::Notes => 3,
            Self::Scratchpad => 4,
            Self::Transcript => 5,
        }
    }

    fn is_mark(self) -> bool {
        matches!(self, Self::Marker | Self::Bookmark)
    }
}

#[derive(Debug, PartialEq, Serialize)]
pub struct SearchHit {
    pub meeting_id: String,
    pub meeting_title: String,
    pub created_at: u64,
    pub kind: SearchKind,
    pub snippet: String,
    pub speaker: Option<String>,
    pub timestamp_s: Option<f64>,
    pub segment_index: Option<usize>,
    pub tag: Option<AnnotationTag>,
}

struct Query {
    tokens: Vec<String>,
    tags: Vec<AnnotationTag>,
    meeting_tags: Vec<String>,
    phrase: String,
}

impl Query {
    fn parse(input: &str) -> Self {
        let mut tokens = Vec::new();
        let mut tags = Vec::new();
        let mut meeting_tags = Vec::new();
        for token in input.split_whitespace().map(fold) {
            let tag = match token.as_str() {
                "#key" => Some(AnnotationTag::Key),
                "#decision" => Some(AnnotationTag::Decision),
                "#action" => Some(AnnotationTag::Action),
                "#question" => Some(AnnotationTag::Question),
                _ => None,
            };
            if let Some(tag) = tag {
                tags.push(tag);
            } else if let Some(tag) = token
                .strip_prefix("tag:")
                .map(|tag| tag.trim_start_matches('#'))
                .filter(|tag| !tag.is_empty())
            {
                meeting_tags.push(tag.to_owned());
            } else {
                tokens.push(token);
            }
        }
        let phrase = tokens.join(" ");
        Self {
            tokens,
            tags,
            meeting_tags,
            phrase,
        }
    }

    fn matches_meeting(&self, meta: &Meta) -> bool {
        self.meeting_tags
            .iter()
            .all(|filter| meta.tags.iter().any(|tag| fold(tag) == *filter))
    }
}

fn fold(text: &str) -> String {
    text.chars().flat_map(char::to_lowercase).collect()
}

fn snippet(text: &str, first_match: Option<usize>) -> String {
    let match_char = first_match
        .and_then(|offset| {
            let mut bytes = 0;
            text.chars().position(|ch| {
                bytes += ch.to_lowercase().map(char::len_utf8).sum::<usize>();
                bytes > offset
            })
        })
        .unwrap_or(0);
    let start = match_char.saturating_sub(36);
    let mut chars = text.chars().skip(start);
    let excerpt: String = chars.by_ref().take(SNIPPET_LENGTH).collect();
    let rest = chars.next().is_some();
    let excerpt = excerpt.split_whitespace().collect::<Vec<_>>().join(" ");
    format!(
        "{}{}{}",
        if start > 0 { "…" } else { "" },
        excerpt,
        if rest { "…" } else { "" }
    )
}

#[derive(Default)]
struct Evidence<'a> {
    speaker: Option<&'a str>,
    timestamp_s: Option<f64>,
    segment_index: Option<usize>,
    tag: Option<AnnotationTag>,
}

impl<'a> Evidence<'a> {
    fn segment(index: usize, segment: &'a Segment) -> Self {
        Self {
            speaker: Some(&segment.speaker),
            timestamp_s: Some(segment.start),
            segment_index: Some(index),
            tag: None,
        }
    }
}

struct RankedHit {
    exact: bool,
    hit: SearchHit,
}

impl RankedHit {
    fn rank(&self) -> (Reverse<bool>, u8, Reverse<u64>) {
        (
            Reverse(self.exact),
            self.hit.kind.priority(),
            Reverse(self.hit.created_at),
        )
    }
}

struct MeetingSearch<'a> {
    meta: &'a Meta,
    query: &'a Query,
    hits: Vec<RankedHit>,
}

impl MeetingSearch<'_> {
    fn add(&mut self, kind: SearchKind, text: &str, evidence: Evidence<'_>) {
        if self.query.tags.iter().any(|&tag| evidence.tag != Some(tag)) {
            return;
        }
        let text = text.trim();
        let folded = fold(text);
        let speaker = evidence
            .speaker
            .filter(|_| kind != SearchKind::Notes)
            .map(fold)
            .unwrap_or_default();
        let tag = evidence.tag.filter(|_| kind.is_mark());
        let tag_name = tag.map(AnnotationTag::as_str).unwrap_or_default();
        let mut first_match = None;
        for token in &self.query.tokens {
            if let Some(offset) = folded.find(token) {
                first_match = Some(first_match.map_or(offset, |first: usize| first.min(offset)));
            } else if !(speaker.contains(token)
                || tag_name.contains(token)
                || kind == SearchKind::Title
                    && self.meta.tags.iter().any(|tag| fold(tag).contains(token)))
            {
                return;
            }
        }
        let exact = !self.query.phrase.is_empty() && folded == self.query.phrase;
        let excerpt = if text.is_empty() && tag.is_some() {
            format!("#{tag_name}")
        } else {
            snippet(text, first_match)
        };
        self.hits.push(RankedHit {
            exact,
            hit: SearchHit {
                meeting_id: self.meta.id.clone(),
                meeting_title: self.meta.title.clone(),
                created_at: self.meta.created_at,
                kind,
                snippet: excerpt,
                speaker: evidence.speaker.map(str::to_owned),
                timestamp_s: evidence.timestamp_s,
                segment_index: evidence.segment_index,
                tag,
            },
        });
    }

    fn notes(&mut self, notes: &Notes, segments: &[Segment]) {
        fn citation<'a>(sources: &[usize], segments: &'a [Segment]) -> Evidence<'a> {
            sources
                .iter()
                .find_map(|&index| {
                    segments
                        .get(index)
                        .map(|segment| Evidence::segment(index, segment))
                })
                .unwrap_or_default()
        }

        self.add(SearchKind::Notes, &notes.summary, Evidence::default());
        for (index, decision) in notes.decisions.iter().enumerate() {
            let sources = notes
                .decision_sources
                .get(index)
                .map_or(&[][..], Vec::as_slice);
            self.add(
                SearchKind::Notes,
                decision,
                Evidence {
                    tag: Some(AnnotationTag::Decision),
                    ..citation(sources, segments)
                },
            );
        }
        for action in &notes.action_items {
            let text = [
                Some(action.task.as_str()),
                action.assignee.as_deref(),
                action.due.as_deref(),
            ]
            .into_iter()
            .flatten()
            .collect::<Vec<_>>()
            .join(" · ");
            self.add(
                SearchKind::Notes,
                &text,
                Evidence {
                    tag: Some(AnnotationTag::Action),
                    ..citation(&action.sources, segments)
                },
            );
        }
        for topic in &notes.topics {
            let text = std::iter::once(topic.title.as_str())
                .chain(topic.points.iter().map(String::as_str))
                .collect::<Vec<_>>()
                .join(" · ");
            self.add(SearchKind::Notes, &text, citation(&topic.sources, segments));
        }
    }

    fn meeting(library: &Library, meta: &Meta, query: &Query) -> Vec<RankedHit> {
        let mut search = MeetingSearch {
            meta,
            query,
            hits: Vec::new(),
        };
        let id = &meta.id;
        search.add(SearchKind::Title, &meta.title, Evidence::default());
        if query.tokens.is_empty() && query.tags.is_empty() {
            return search.hits;
        }
        for name in meta.speaker_names.values().collect::<BTreeSet<_>>() {
            search.add(
                SearchKind::Speaker,
                name,
                Evidence {
                    speaker: Some(name),
                    ..Evidence::default()
                },
            );
        }

        let transcript = library
            .load_transcript(id)
            .ok()
            .flatten()
            .map(|t| named(meta, &t));
        let segments = transcript
            .as_ref()
            .map_or(&[][..], |t| t.segments.as_slice());
        if query.tags.is_empty() {
            let first = search.hits.len();
            for (index, segment) in segments.iter().enumerate() {
                search.add(
                    SearchKind::Transcript,
                    &segment.text,
                    Evidence::segment(index, segment),
                );
            }
            search.hits[first..].sort_by_key(RankedHit::rank);
            search.hits.truncate(first + TRANSCRIPT_LIMIT);
        }
        if let Some(stored) = library
            .load_notes(id)
            .ok()
            .flatten()
            .filter(|stored| !stored.outdated)
        {
            search.notes(&stored.notes, segments);
        }
        if let Ok(annotations) = library.load_annotations(id) {
            for line in annotations.scratchpad.lines() {
                search.add(SearchKind::Scratchpad, line, Evidence::default());
            }
            for marker in annotations.live_markers {
                search.add(
                    SearchKind::Marker,
                    &marker.label,
                    Evidence {
                        timestamp_s: Some(marker.time),
                        tag: Some(marker.tag),
                        ..Evidence::default()
                    },
                );
            }
            for bookmark in annotations.bookmarks {
                let index = bookmark.segment_index;
                let segment = segments.get(index);
                let text = [
                    bookmark.note.as_str(),
                    segment.map_or("", |s| s.text.as_str()),
                ]
                .into_iter()
                .filter(|text| !text.trim().is_empty())
                .collect::<Vec<_>>()
                .join(" · ");
                search.add(
                    SearchKind::Bookmark,
                    &text,
                    Evidence {
                        speaker: segment.map(|s| s.speaker.as_str()),
                        timestamp_s: Some(segment.map_or(bookmark.start, |s| s.start)),
                        segment_index: Some(index),
                        tag: Some(bookmark.tag),
                    },
                );
            }
        }
        search.hits
    }
}

pub fn search(
    library: &Library,
    input: &str,
    limit: Option<usize>,
) -> anyhow::Result<Vec<SearchHit>> {
    let limit = limit.unwrap_or(DEFAULT_LIMIT).min(MAX_LIMIT);
    let query = Query::parse(input);
    if limit == 0
        || (query.tokens.is_empty() && query.tags.is_empty() && query.meeting_tags.is_empty())
    {
        return Ok(Vec::new());
    }
    let mut hits = Vec::new();
    for meta in library
        .list()?
        .into_iter()
        .filter(|meta| query.matches_meeting(meta))
    {
        hits.extend(MeetingSearch::meeting(library, &meta, &query));
    }
    hits.sort_by_key(RankedHit::rank);
    Ok(hits
        .into_iter()
        .take(limit)
        .map(|ranked| ranked.hit)
        .collect())
}

#[cfg(test)]
mod tests {
    use std::fs;

    use annotator_core::notes::{ActionItem, NoteTemplate, NotesLang, Topic};

    use super::*;
    use crate::library::tests::transcript;
    use crate::library::{
        LiveMarker, MeetingAnnotations, SegmentBookmark, Source, Status, StoredNotes,
    };

    fn create(library: &Library, title: &str, created_at: u64) -> Meta {
        let mut meta = library
            .create(title, Source::Imported, "wav", None, Status::Ready)
            .unwrap();
        meta.created_at = created_at;
        meta.speaker_names
            .insert("spk0".into(), "Rina Wijaya".into());
        library.save(&meta).unwrap();
        meta
    }

    #[test]
    fn meeting_tag_filters_compose_with_text_and_annotations() {
        let dir = tempfile::tempdir().unwrap();
        let library = Library::new(dir.path());
        let meeting = fixture(&library);
        let other = fixture(&library);
        library
            .set_tags(&meeting.id, &["#Team Sync".into(), "Équipe".into()])
            .unwrap();
        library
            .set_tags(&other.id, &["team-sync-weekly".into()])
            .unwrap();

        let filtered = search(&library, "tag:#TEAM-SYNC tag:ÉQUIPE", None).unwrap();
        assert_eq!(filtered.len(), 1);
        assert_eq!(filtered[0].kind, SearchKind::Title);
        assert_eq!(filtered[0].meeting_id, meeting.id);
        assert!(search(&library, "tag:team", None).unwrap().is_empty());
        assert!(
            search(&library, "tag:team-sync tag:unknown", None)
                .unwrap()
                .is_empty()
        );

        let actions = search(&library, "tag:team-sync #ACTION renewal", None).unwrap();
        assert_eq!(actions.len(), 1);
        assert_eq!(actions[0].meeting_id, meeting.id);
        assert_eq!(actions[0].kind, SearchKind::Notes);
        assert!(actions[0].snippet.contains("Send the renewal quote"));

        let text = search(&library, "pricing équipe", None).unwrap();
        assert_eq!(text.len(), 1);
        assert_eq!(text[0].meeting_id, meeting.id);
    }

    fn fixture(library: &Library) -> Meta {
        let meta = create(library, "Pricing review", 20);
        let mut t = transcript(&["spk1", "spk0", "spk1"]);
        t.segments[1].start = 84.25;
        t.segments[1].end = 91.0;
        t.segments[1].text = "Confirm the Jakarta renewal pricing on Friday.".into();
        library.save_transcript(&meta.id, &t).unwrap();
        library
            .save_notes(
                &meta.id,
                &StoredNotes {
                    notes: Notes {
                        lang: NotesLang::En,
                        template: NoteTemplate::General,
                        summary: "Summarized the budget proposal".into(),
                        decisions: vec!["Approve pricing tiers".into()],
                        decision_sources: vec![vec![1, 2]],
                        action_items: vec![ActionItem {
                            task: "Send the renewal quote".into(),
                            assignee: Some("Maya".into()),
                            due: Some("Monday".into()),
                            sources: vec![2],
                        }],
                        topics: vec![Topic {
                            title: "Pilot regions".into(),
                            points: vec!["Add Bandung in January".into()],
                            sources: vec![1],
                        }],
                    },
                    model: "test".into(),
                    created_at: 22,
                    edited: false,
                    outdated: false,
                    redacted_items: 0,
                    focus: None,
                },
            )
            .unwrap();
        library
            .save_annotations(
                &meta.id,
                &MeetingAnnotations {
                    scratchpad: "Follow up with finance\nCheck contract attachments".into(),
                    live_markers: vec![
                        LiveMarker {
                            id: "decision".into(),
                            time: 85.5,
                            tag: AnnotationTag::Decision,
                            label: "Pricing discussion".into(),
                            created_at: 20,
                        },
                        LiveMarker {
                            id: "question".into(),
                            time: 89.0,
                            tag: AnnotationTag::Question,
                            label: "Who checks renewal eligibility?".into(),
                            created_at: 20,
                        },
                    ],
                    bookmarks: vec![
                        SegmentBookmark {
                            segment_index: 1,
                            start: 84.25,
                            tag: AnnotationTag::Decision,
                            note: "Compare enterprise rates".into(),
                            created_at: 20,
                        },
                        SegmentBookmark {
                            segment_index: 2,
                            start: 2.0,
                            tag: AnnotationTag::Key,
                            note: "Follow the renewal checklist".into(),
                            created_at: 20,
                        },
                    ],
                    ..MeetingAnnotations::default()
                },
            )
            .unwrap();
        meta
    }

    #[test]
    fn searches_each_meeting_field_and_preserves_jump_targets() {
        let dir = tempfile::tempdir().unwrap();
        let library = Library::new(dir.path());
        let meta = fixture(&library);
        let find = |query: &str, kind| {
            search(&library, query, None)
                .unwrap()
                .into_iter()
                .find(|hit| hit.kind == kind)
                .unwrap()
        };

        let title = find("REVIEW pricing", SearchKind::Title);
        assert_eq!(
            (&title.meeting_id, &title.meeting_title, title.created_at),
            (&meta.id, &meta.title, 20)
        );
        assert_eq!(
            find("rina wijaya", SearchKind::Speaker).speaker.as_deref(),
            Some("Rina Wijaya")
        );
        let transcript = find("FRIDAY\tRiNa  jakarta", SearchKind::Transcript);
        assert_eq!(
            (transcript.segment_index, transcript.timestamp_s),
            (Some(1), Some(84.25))
        );
        assert_eq!(transcript.speaker.as_deref(), Some("Rina Wijaya"));
        assert!(
            search(&library, "rina nonexistent", None)
                .unwrap()
                .is_empty()
        );
        assert!(
            search(&library, "finance attachments", None)
                .unwrap()
                .is_empty()
        );

        let summary = find("budget proposal", SearchKind::Notes);
        assert_eq!((summary.segment_index, summary.timestamp_s), (None, None));
        let decision = find("approve tiers", SearchKind::Notes);
        assert_eq!(
            (decision.segment_index, decision.timestamp_s),
            (Some(1), Some(84.25))
        );
        let action = find("monday MAYA quote", SearchKind::Notes);
        assert_eq!(
            (action.segment_index, action.timestamp_s),
            (Some(2), Some(2.0))
        );
        assert_eq!(
            find("pilot bandung", SearchKind::Notes).segment_index,
            Some(1)
        );
        assert_eq!(
            find("attachments", SearchKind::Scratchpad).snippet,
            "Check contract attachments"
        );
        let marker = find("pricing discussion", SearchKind::Marker);
        assert_eq!(
            (marker.segment_index, marker.timestamp_s, marker.tag),
            (None, Some(85.5), Some(AnnotationTag::Decision))
        );
        let bookmark = find("enterprise Jakarta", SearchKind::Bookmark);
        assert_eq!(
            (bookmark.segment_index, bookmark.timestamp_s),
            (Some(1), Some(84.25))
        );
        assert_eq!(bookmark.tag, Some(AnnotationTag::Decision));

        let mut notes = library.load_notes(&title.meeting_id).unwrap().unwrap();
        notes.outdated = true;
        library.save_notes(&title.meeting_id, &notes).unwrap();
        assert!(
            search(&library, "budget proposal", None)
                .unwrap()
                .is_empty()
        );
    }

    #[test]
    fn filters_tags_with_or_without_text() {
        let dir = tempfile::tempdir().unwrap();
        let library = Library::new(dir.path());
        fixture(&library);
        let hits = search(&library, "#DECISION pricing", None).unwrap();
        assert_eq!(
            hits.iter().map(|hit| hit.kind).collect::<Vec<_>>(),
            [SearchKind::Marker, SearchKind::Bookmark, SearchKind::Notes]
        );
        for (query, kind, tag) in [
            ("#action Monday", SearchKind::Notes, None),
            (
                "#question",
                SearchKind::Marker,
                Some(AnnotationTag::Question),
            ),
            (
                "#key renewal",
                SearchKind::Bookmark,
                Some(AnnotationTag::Key),
            ),
        ] {
            let hits = search(&library, query, None).unwrap();
            assert_eq!(hits.len(), 1, "{query}");
            assert_eq!((hits[0].kind, hits[0].tag), (kind, tag));
        }
        assert!(search(&library, "#question #key", None).unwrap().is_empty());
        assert!(
            search(&library, "#action Bandung", None)
                .unwrap()
                .is_empty()
        );
    }

    #[test]
    fn snippets_keep_unicode_matches_and_omit_distant_text() {
        let dir = tempfile::tempdir().unwrap();
        let library = Library::new(dir.path());
        let meta = create(&library, "Review", 20);
        let text = format!(
            "{} RÉNCANA rapat 🦀 {} ",
            "İé🧑. ".repeat(40),
            "lanjutan ".repeat(40)
        );
        library
            .save_annotations(
                &meta.id,
                &MeetingAnnotations {
                    scratchpad: text,
                    ..MeetingAnnotations::default()
                },
            )
            .unwrap();
        let hits = search(&library, "réncana RAPAT", None).unwrap();
        assert_eq!(hits.len(), 1);
        let snippet = &hits[0].snippet;
        assert!(snippet.starts_with('…') && snippet.ends_with('…'));
        assert!(snippet.contains("RÉNCANA rapat 🦀"));
        assert!(snippet.chars().count() <= SNIPPET_LENGTH + 2);
        assert!(search(&library, " \t\n ", None).unwrap().is_empty());
    }

    #[test]
    fn ranks_exact_hits_caps_transcripts_and_ignores_corrupt_or_deleted_meetings() {
        let dir = tempfile::tempdir().unwrap();
        let library = Library::new(dir.path());
        let first = create(&library, "Weekly review", 10);
        let newer = create(&library, "Roadmap", 50);
        let newest = create(&library, "Roadmap planning", 60);
        let corrupt = create(&library, "Roadmap archive", 30);
        for name in ["transcript.json", "notes.json", "annotations.json"] {
            fs::write(dir.path().join(&corrupt.id).join(name), "{").unwrap();
        }
        let bad_meta = create(&library, "Roadmap damaged", 70);
        fs::write(dir.path().join(&bad_meta.id).join("meta.json"), "{").unwrap();

        let mut t = transcript(&["spk0"; 12]);
        for segment in &mut t.segments {
            segment.text = "Discuss the roadmap".into();
        }
        t.segments[11].text = "Roadmap".into();
        library.save_transcript(&first.id, &t).unwrap();
        library.save_transcript(&newer.id, &t).unwrap();
        let hits = search(&library, "roadmap", None).unwrap();
        assert_eq!(hits.len(), 13);
        assert_eq!(hits[0].meeting_id, newer.id);
        let titles = hits
            .iter()
            .filter(|hit| hit.kind == SearchKind::Title)
            .map(|hit| hit.meeting_id.as_str())
            .collect::<Vec<_>>();
        assert_eq!(titles, [&newer.id, &newest.id, &corrupt.id]);
        for meta in [&first, &newer] {
            let transcript_hits = hits
                .iter()
                .filter(|hit| hit.meeting_id == meta.id && hit.kind == SearchKind::Transcript)
                .collect::<Vec<_>>();
            assert_eq!(transcript_hits.len(), TRANSCRIPT_LIMIT);
            assert_eq!(transcript_hits[0].segment_index, Some(11));
        }
        assert_eq!(search(&library, "roadmap", Some(2)).unwrap(), hits[..2]);
        assert!(search(&library, "roadmap", Some(0)).unwrap().is_empty());
        library.delete(&newer.id).unwrap();
        assert!(
            search(&library, "roadmap", None)
                .unwrap()
                .iter()
                .all(|hit| hit.meeting_id != newer.id)
        );
    }

    #[test]
    fn applies_default_and_maximum_limits() {
        let dir = tempfile::tempdir().unwrap();
        let library = Library::new(dir.path());
        let meta = create(&library, "Review", 20);
        library
            .save_annotations(
                &meta.id,
                &MeetingAnnotations {
                    scratchpad: (0..120).map(|index| format!("Pilot {index}\n")).collect(),
                    ..MeetingAnnotations::default()
                },
            )
            .unwrap();
        assert_eq!(search(&library, "pilot", None).unwrap().len(), 50);
        assert_eq!(search(&library, "pilot", Some(120)).unwrap().len(), 100);
    }
}
