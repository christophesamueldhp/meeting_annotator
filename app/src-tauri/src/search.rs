use std::cmp::Reverse;
use std::collections::{BTreeSet, HashMap};
use std::sync::Arc;

use annotator_core::notes::Notes;
use annotator_core::transcript::Segment;
use serde::Serialize;

use crate::library::{AnnotationTag, Library, Meta, display_name};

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
    fn segment(index: usize, segment: &'a Segment, speaker: &'a str) -> Self {
        Self {
            speaker: Some(speaker),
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

struct SearchEntry {
    kind: SearchKind,
    text: String,
    folded: String,
    speaker: Option<String>,
    folded_speaker: String,
    timestamp_s: Option<f64>,
    segment_index: Option<usize>,
    filter_tag: Option<AnnotationTag>,
}

impl SearchEntry {
    fn new(kind: SearchKind, text: &str, evidence: Evidence<'_>) -> Self {
        let text = text.trim();
        let folded_speaker = evidence
            .speaker
            .filter(|_| kind != SearchKind::Notes)
            .map(fold)
            .unwrap_or_default();
        Self {
            kind,
            folded: fold(text),
            text: text.to_owned(),
            speaker: evidence.speaker.map(str::to_owned),
            folded_speaker,
            timestamp_s: evidence.timestamp_s,
            segment_index: evidence.segment_index,
            filter_tag: evidence.tag,
        }
    }
}

pub(crate) struct SearchDoc {
    meeting_id: String,
    meeting_title: String,
    created_at: u64,
    folded_tags: Vec<String>,
    title: SearchEntry,
    speakers: Vec<SearchEntry>,
    transcript: Vec<SearchEntry>,
    other: Vec<SearchEntry>,
}

impl SearchDoc {
    fn build(library: &Library, meta: &Meta) -> Self {
        let id = &meta.id;
        let folded_tags = meta.tags.iter().map(|tag| fold(tag)).collect();
        let title = SearchEntry::new(SearchKind::Title, &meta.title, Evidence::default());
        let speakers = meta
            .speaker_names
            .values()
            .collect::<BTreeSet<_>>()
            .into_iter()
            .map(|name| {
                SearchEntry::new(
                    SearchKind::Speaker,
                    name,
                    Evidence {
                        speaker: Some(name),
                        ..Evidence::default()
                    },
                )
            })
            .collect();

        let loaded_transcript = library.load_transcript_cached(id).ok().flatten();
        let segments = loaded_transcript
            .as_deref()
            .map_or(&[][..], |t| t.segments.as_slice());
        let mut display_names: HashMap<&str, String> = HashMap::new();
        for segment in segments {
            display_names
                .entry(segment.speaker.as_str())
                .or_insert_with(|| display_name(meta, &segment.speaker));
        }

        let transcript = segments
            .iter()
            .enumerate()
            .map(|(index, segment)| {
                let speaker = display_names
                    .get(segment.speaker.as_str())
                    .map_or(segment.speaker.as_str(), String::as_str);
                SearchEntry::new(
                    SearchKind::Transcript,
                    &segment.text,
                    Evidence::segment(index, segment, speaker),
                )
            })
            .collect();

        let mut other = Vec::new();
        if let Some(stored) = library
            .load_notes_cached(id)
            .ok()
            .flatten()
            .filter(|stored| !stored.outdated)
        {
            Self::push_notes(&mut other, &stored.notes, segments, &display_names);
        }
        if let Ok(annotations) = library.load_annotations_cached(id) {
            for line in annotations.scratchpad.lines() {
                other.push(SearchEntry::new(
                    SearchKind::Scratchpad,
                    line,
                    Evidence::default(),
                ));
            }
            for marker in &annotations.live_markers {
                other.push(SearchEntry::new(
                    SearchKind::Marker,
                    &marker.label,
                    Evidence {
                        timestamp_s: Some(marker.time),
                        tag: Some(marker.tag),
                        ..Evidence::default()
                    },
                ));
            }
            for bookmark in &annotations.bookmarks {
                let index = bookmark.segment_index;
                let segment = segments.get(index);
                let speaker = segment.map(|segment| {
                    display_names
                        .get(segment.speaker.as_str())
                        .map_or(segment.speaker.as_str(), String::as_str)
                });
                let text = [
                    bookmark.note.as_str(),
                    segment.map_or("", |s| s.text.as_str()),
                ]
                .into_iter()
                .filter(|text| !text.trim().is_empty())
                .collect::<Vec<_>>()
                .join(" · ");
                other.push(SearchEntry::new(
                    SearchKind::Bookmark,
                    &text,
                    Evidence {
                        speaker,
                        timestamp_s: Some(segment.map_or(bookmark.start, |s| s.start)),
                        segment_index: Some(index),
                        tag: Some(bookmark.tag),
                    },
                ));
            }
        }
        Self {
            meeting_id: meta.id.clone(),
            meeting_title: meta.title.clone(),
            created_at: meta.created_at,
            folded_tags,
            title,
            speakers,
            transcript,
            other,
        }
    }

    fn push_notes(
        entries: &mut Vec<SearchEntry>,
        notes: &Notes,
        segments: &[Segment],
        display_names: &HashMap<&str, String>,
    ) {
        fn citation<'a>(
            sources: &[usize],
            segments: &'a [Segment],
            display_names: &'a HashMap<&'a str, String>,
        ) -> Evidence<'a> {
            sources
                .iter()
                .find_map(|&index| {
                    segments.get(index).map(|segment| {
                        let speaker = display_names
                            .get(segment.speaker.as_str())
                            .map_or(segment.speaker.as_str(), String::as_str);
                        Evidence::segment(index, segment, speaker)
                    })
                })
                .unwrap_or_default()
        }

        entries.push(SearchEntry::new(
            SearchKind::Notes,
            &notes.summary,
            Evidence::default(),
        ));
        for (index, decision) in notes.decisions.iter().enumerate() {
            let sources = notes
                .decision_sources
                .get(index)
                .map_or(&[][..], Vec::as_slice);
            entries.push(SearchEntry::new(
                SearchKind::Notes,
                decision,
                Evidence {
                    tag: Some(AnnotationTag::Decision),
                    ..citation(sources, segments, display_names)
                },
            ));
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
            entries.push(SearchEntry::new(
                SearchKind::Notes,
                &text,
                Evidence {
                    tag: Some(AnnotationTag::Action),
                    ..citation(&action.sources, segments, display_names)
                },
            ));
        }
        for topic in &notes.topics {
            let text = std::iter::once(topic.title.as_str())
                .chain(topic.points.iter().map(String::as_str))
                .collect::<Vec<_>>()
                .join(" · ");
            entries.push(SearchEntry::new(
                SearchKind::Notes,
                &text,
                citation(&topic.sources, segments, display_names),
            ));
        }
    }

    fn match_entry(
        &self,
        entry: &SearchEntry,
        query: &Query,
        match_meeting_tags: bool,
    ) -> Option<RankedHit> {
        if query.tags.iter().any(|&tag| entry.filter_tag != Some(tag)) {
            return None;
        }
        let hit_tag = entry.filter_tag.filter(|_| entry.kind.is_mark());
        let tag_name = hit_tag.map(AnnotationTag::as_str).unwrap_or_default();
        let mut first_match = None;
        for token in &query.tokens {
            if let Some(offset) = entry.folded.find(token) {
                first_match = Some(first_match.map_or(offset, |first: usize| first.min(offset)));
            } else if !(entry.folded_speaker.contains(token)
                || tag_name.contains(token)
                || (match_meeting_tags
                    && self.folded_tags.iter().any(|tag| tag.contains(token))))
            {
                return None;
            }
        }
        let exact = !query.phrase.is_empty() && entry.folded == query.phrase;
        let excerpt = if entry.text.is_empty() && hit_tag.is_some() {
            format!("#{tag_name}")
        } else {
            snippet(&entry.text, first_match)
        };
        Some(RankedHit {
            exact,
            hit: SearchHit {
                meeting_id: self.meeting_id.clone(),
                meeting_title: self.meeting_title.clone(),
                created_at: self.created_at,
                kind: entry.kind,
                snippet: excerpt,
                speaker: entry.speaker.clone(),
                timestamp_s: entry.timestamp_s,
                segment_index: entry.segment_index,
                tag: hit_tag,
            },
        })
    }

    fn search(&self, query: &Query) -> Vec<RankedHit> {
        let mut hits = Vec::new();
        if let Some(hit) = self.match_entry(&self.title, query, true) {
            hits.push(hit);
        }
        for entry in &self.speakers {
            if let Some(hit) = self.match_entry(entry, query, false) {
                hits.push(hit);
            }
        }
        if query.tags.is_empty() {
            let first = hits.len();
            for entry in &self.transcript {
                if let Some(hit) = self.match_entry(entry, query, false) {
                    hits.push(hit);
                }
            }
            hits[first..].sort_by_key(RankedHit::rank);
            hits.truncate(first + TRANSCRIPT_LIMIT);
        }
        for entry in &self.other {
            if let Some(hit) = self.match_entry(entry, query, false) {
                hits.push(hit);
            }
        }
        hits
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
        if query.tokens.is_empty() && query.tags.is_empty() {
            hits.push(RankedHit {
                exact: false,
                hit: SearchHit {
                    meeting_id: meta.id,
                    meeting_title: meta.title.clone(),
                    created_at: meta.created_at,
                    kind: SearchKind::Title,
                    snippet: snippet(meta.title.trim(), None),
                    speaker: None,
                    timestamp_s: None,
                    segment_index: None,
                    tag: None,
                },
            });
            continue;
        }
        let doc = library.cached_search_doc(&meta.id, || Ok(Arc::new(SearchDoc::build(library, &meta))))?;
        hits.extend(doc.search(&query));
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

    #[test]
    fn search_cache_hits_on_unchanged_files_and_invalidates_on_disk_edits_and_deletion() {
        let dir = tempfile::tempdir().unwrap();
        let library = Library::new(dir.path());
        let meta = fixture(&library);

        assert_eq!(search(&library, "jakarta", None).unwrap().len(), 2);
        let cached = library
            .cached_search_doc(&meta.id, || panic!("unchanged search doc was rebuilt"))
            .unwrap();
        assert_eq!(cached.meeting_id, meta.id);

        let folder = dir.path().join(&meta.id);
        let mut updated_transcript = library.load_transcript(&meta.id).unwrap().unwrap();
        updated_transcript.segments[1].text = "Updated Surabaya roadmap.".into();
        fs::write(
            folder.join("transcript.json"),
            serde_json::to_vec(&updated_transcript).unwrap(),
        )
        .unwrap();
        assert!(search(&library, "jakarta", None).unwrap().is_empty());
        assert_eq!(search(&library, "surabaya", None).unwrap().len(), 2);

        let mut updated_notes = library.load_notes(&meta.id).unwrap().unwrap();
        updated_notes.notes.summary = "Revised Bali expansion".into();
        fs::write(
            folder.join("notes.json"),
            serde_json::to_vec(&updated_notes).unwrap(),
        )
        .unwrap();
        assert_eq!(search(&library, "bali", None).unwrap().len(), 1);

        let mut updated_annotations = library.load_annotations(&meta.id).unwrap();
        updated_annotations.scratchpad = "Check Medan logistics".into();
        fs::write(
            folder.join("annotations.json"),
            serde_json::to_vec(&updated_annotations).unwrap(),
        )
        .unwrap();
        assert_eq!(search(&library, "medan", None).unwrap().len(), 1);

        let mut updated_meta = library.load(&meta.id).unwrap();
        updated_meta.tags = vec!["finance-q4".into()];
        fs::write(
            folder.join("meta.json"),
            serde_json::to_vec(&updated_meta).unwrap(),
        )
        .unwrap();
        assert_eq!(search(&library, "pricing finance-q4", None).unwrap().len(), 1);

        fs::remove_dir_all(&folder).unwrap();
        assert!(search(&library, "surabaya", None).unwrap().is_empty());
        assert!(
            library
                .cached_search_doc(&meta.id, || Ok(Arc::new(SearchDoc::build(&library, &meta))))
                .is_ok()
        );
    }
}
