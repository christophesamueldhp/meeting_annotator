use std::collections::{BTreeMap, BTreeSet};

use annotator_app::commands::{ApiKeySource, ProcessingInfo, detail};
use annotator_app::inbox::InboxActionItem;
use annotator_app::jobs::{JobEvent, Jobs};
use annotator_app::library::{
    AnnotationTag, Library, LiveMarker, MeetingAnnotations, MeetingView, Meta, SegmentBookmark,
    Source, Status, StoredNotes,
};
use annotator_app::live::DraftLine;
use annotator_app::recorder::{AudioDeviceInfo, AudioDevices, Problem, Track};
use annotator_app::search::{SearchHit, SearchKind};
use annotator_app::session::RecordingPause;
use annotator_app::settings::Settings;
use annotator_app::setup::{DownloadProgress, MissingModel};
use annotator_core::notes::{ActionItem, NoteTemplate, Notes, NotesLang, Topic};
use annotator_core::qa::{QaAnswer, QaCitation};
use serde::Serialize;
use serde_json::{Value, json, to_value};

const API: &str = include_str!("../../src/api.ts");

fn quoted_literal(source: &str) -> &str {
    source
        .trim_start()
        .strip_prefix('"')
        .and_then(|rest| rest.split_once('"'))
        .unwrap_or_else(|| panic!("Expected a string literal in {source:?}"))
        .0
}

fn ts_calls(callee: &str) -> BTreeSet<&'static str> {
    API.split(&format!("{callee}<"))
        .skip(1)
        .map(|call| {
            let mut depth = 1;
            let end = call
                .char_indices()
                .find_map(|(i, ch)| {
                    match ch {
                        '<' => depth += 1,
                        '>' => depth -= 1,
                        _ => {}
                    }
                    (depth == 0).then_some(i)
                })
                .expect("end of TypeScript type arguments");
            quoted_literal(
                call[end + 1..]
                    .trim_start()
                    .strip_prefix('(')
                    .expect("TypeScript call arguments"),
            )
        })
        .collect()
}

#[test]
fn typescript_invokes_every_registered_command() {
    let handlers = include_str!("../src/lib.rs")
        .split_once("tauri::generate_handler![")
        .expect("Tauri command registration")
        .1
        .split_once(']')
        .expect("end of Tauri command registration")
        .0;
    let registered = handlers
        .split(',')
        .map(str::trim)
        .filter(|path| !path.is_empty())
        .map(|path| path.rsplit("::").next().expect("command name"))
        .collect::<BTreeSet<_>>();
    assert!(!registered.is_empty(), "No Rust commands found");
    assert_eq!(ts_calls("invoke"), registered);
}

#[test]
fn transcript_edit_command_arguments_match_typescript() {
    for call in [
        r#"invoke<MeetingDetail>("split_segment", { id, index, splitAt })"#,
        r#"invoke<MeetingDetail>("merge_segment", { id, index })"#,
        r#"invoke<MeetingDetail>("retry_segment", { id, index, hint })"#,
        r#"invoke<MeetingDetail>("edit_segment_text", { id, index, text, restoreFailed })"#,
    ] {
        assert!(API.contains(call), "Missing {call}");
    }
}

#[test]
fn transcript_import_and_export_formats_match_typescript() {
    assert!(API.contains(r#"invoke<Meta>("import_transcript", { path })"#));
    let formats = API.split_once("export type ExportFormat =").unwrap().1;
    let formats = formats
        .split_once(';')
        .unwrap()
        .0
        .split('|')
        .map(quoted_literal);
    use annotator_app::export::Format;
    let accepted = formats.map(|format| serde_json::from_value::<Format>(json!(format)).unwrap());
    assert_eq!(
        accepted.collect::<Vec<_>>(),
        [Format::Markdown, Format::Json, Format::Docx, Format::Html]
    );
}

#[test]
fn clip_and_calendar_export_commands_match_typescript() {
    for call in [
        r#"invoke<void>("export_audio_clip", { id, index, path })"#,
        r#"invoke<number>("export_action_items_ics", { path, meetingId })"#,
    ] {
        assert!(API.contains(call), "Missing {call}");
    }
}

#[test]
fn recording_pause_commands_and_payload_match_typescript() {
    for call in [
        r#"invoke<RecordingPause>("pause_recording")"#,
        r#"invoke<RecordingPause>("resume_recording")"#,
    ] {
        assert!(API.contains(call), "Missing {call}");
    }
    for paused in [true, false] {
        let payload = RecordingPause {
            paused,
            elapsed_s: 12.75,
        };
        assert_interface("RecordingPause", payload);
        assert_eq!(
            to_value(payload).unwrap(),
            json!({"paused": paused, "elapsed_s": 12.75})
        );
    }
    assert!(API.contains("paused: boolean;\n  elapsed_s: number;"));
}

#[test]
fn mini_hud_and_notes_settings_match_typescript() {
    for call in [
        r#"invoke<boolean>("set_mini_hud", { enabled })"#,
        r#"invoke<string[]>("list_notes_models", { baseUrl })"#,
        "notes_api_base_url: string | null;",
        "notes_model: string | null;",
    ] {
        assert!(API.contains(call), "Missing {call}");
    }
    let defaults = to_value(Settings::default()).unwrap();
    assert_eq!(defaults.get("notes_api_base_url"), Some(&Value::Null));
    assert_eq!(defaults.get("notes_model"), Some(&Value::Null));
}

#[test]
fn typescript_listens_to_every_declared_event() {
    let declared = include_str!("../src/commands.rs")
        .lines()
        .filter_map(|line| line.trim().strip_prefix("pub const "))
        .filter_map(|constant| constant.split_once(": &str ="))
        .map(|(_, value)| quoted_literal(value))
        .collect::<BTreeSet<_>>();
    assert!(!declared.is_empty(), "No Rust events found");
    assert_eq!(ts_calls("listen"), declared);
}

fn ts_field_name(field: &str) -> Option<&str> {
    field
        .split_once(':')
        .map(|(name, _)| name.trim().trim_end_matches('?'))
}

fn json_keys(value: &Value) -> BTreeSet<&str> {
    value
        .as_object()
        .expect("JSON object")
        .keys()
        .map(String::as_str)
        .collect()
}

fn assert_interface(name: &str, payload: impl Serialize) {
    let fields = API
        .split_once(&format!("export interface {name} {{"))
        .unwrap_or_else(|| panic!("Missing TypeScript interface {name}"))
        .1
        .split_once("\n}")
        .expect("end of TypeScript interface")
        .0;
    let expected = fields.lines().filter_map(ts_field_name).collect();
    assert_eq!(json_keys(&to_value(payload).unwrap()), expected, "{name}");
}

fn assert_tagged_union(name: &str, tag: &str, payloads: impl IntoIterator<Item = impl Serialize>) {
    let variants = API
        .split_once(&format!("export type {name} ="))
        .unwrap_or_else(|| panic!("Missing TypeScript union {name}"))
        .1
        .trim_start()
        .split_once("};")
        .expect("end of TypeScript union")
        .0;
    let expected = variants
        .split('|')
        .filter_map(|variant| variant.trim().strip_prefix('{'))
        .map(|fields| {
            let fields = fields.trim().trim_end_matches('}');
            let tag_value = fields
                .split(';')
                .filter_map(|field| field.split_once(':'))
                .find(|(name, _)| name.trim() == tag)
                .map(|(_, value)| quoted_literal(value))
                .expect("TypeScript discriminant");
            (
                tag_value,
                fields.split(';').filter_map(ts_field_name).collect(),
            )
        })
        .collect::<BTreeMap<_, BTreeSet<_>>>();
    let values = payloads
        .into_iter()
        .map(|payload| to_value(payload).unwrap())
        .collect::<Vec<_>>();
    let actual = values
        .iter()
        .map(|value| {
            (
                value[tag].as_str().expect("JSON discriminant"),
                json_keys(value),
            )
        })
        .collect::<BTreeMap<_, _>>();
    assert_eq!(actual, expected, "{name}");
}

#[test]
fn serialized_payloads_match_typescript_fields() {
    let meeting = Meta {
        version: 1,
        id: "1".into(),
        title: "Planning".into(),
        tags: vec!["standup".into()],
        created_at: 1,
        duration_s: 25.0,
        source: Source::Recorded,
        original_name: None,
        audio_file: "mic.wav".into(),
        system_audio_file: Some("system.wav".into()),
        status: Status::Ready,
        error: None,
        num_speakers: Some(2),
        speaker_names: BTreeMap::new(),
        speaker_strip: None,
        audio_deleted_at: None,
        consent_confirmed_at: Some(1),
    };
    let meeting_view = MeetingView::from(meeting);
    let serialized = to_value(&meeting_view).unwrap();
    assert_eq!(serialized["online"], json!(true));
    assert_eq!(serialized["can_transcribe"], json!(true));
    assert_eq!(serialized["tags"], json!(["standup"]));
    assert_interface("Meta", meeting_view);
    assert_interface("Settings", Settings::default());
    assert_interface(
        "JobProgress",
        JobEvent::Progress {
            id: "1".into(),
            stage: "transcribe".into(),
            done: 1,
            total: 2,
        },
    );
    assert_interface(
        "DraftLine",
        DraftLine {
            track: Track::System,
            start: 0.0,
            end: 2.0,
            text: "Hello".into(),
        },
    );
    assert_interface(
        "MissingModel",
        MissingModel {
            key: "silero-vad".into(),
            label: "Voice detection".into(),
        },
    );
    assert_interface(
        "DownloadProgress",
        DownloadProgress {
            key: "silero-vad".into(),
            label: "Voice detection".into(),
            done: 1,
            total: None,
        },
    );
    let notes = Notes {
        lang: NotesLang::En,
        template: NoteTemplate::TechReview,
        summary: "Planning meeting".into(),
        decisions: vec!["Start the pilot".into()],
        decision_sources: vec![vec![1]],
        action_items: vec![ActionItem {
            task: "Send the checklist".into(),
            assignee: None,
            due: None,
            sources: vec![2],
        }],
        topics: vec![Topic {
            title: "Pilot scope".into(),
            points: vec!["Three teams".into()],
            sources: vec![1, 2],
        }],
    };
    assert_interface("ActionItem", &notes.action_items[0]);
    assert_interface("Topic", &notes.topics[0]);
    assert_interface("Notes", &notes);
    assert_interface(
        "StoredNotes",
        StoredNotes {
            notes,
            model: "model".into(),
            created_at: 1,
            edited: false,
            outdated: false,
            redacted_items: 0,
            focus: None,
        },
    );
    let devices = AudioDevices {
        inputs: Vec::new(),
        outputs: vec![AudioDeviceInfo {
            name: "Speakers".into(),
            is_default: true,
            supports_input: false,
        }],
    };
    assert_interface("AudioDeviceInfo", &devices.outputs[0]);
    assert_interface("AudioDevices", devices);
}

#[test]
fn note_options_and_generation_match_typescript() {
    assert!(API.contains(r#"invoke<StoredNotes>("generate_notes", { id, lang, template, focus })"#));
    assert!(API.contains("template: NoteTemplate;"));
    assert!(API.contains("focus: string | null;"));
    let variants = API
        .split_once("export type NoteTemplate =")
        .unwrap()
        .1
        .split_once(';')
        .unwrap()
        .0
        .split('|')
        .map(quoted_literal)
        .collect::<BTreeSet<_>>();
    let serialized = [
        NoteTemplate::General,
        NoteTemplate::Standup,
        NoteTemplate::OneOnOne,
        NoteTemplate::ClientDiscovery,
        NoteTemplate::TechReview,
        NoteTemplate::ExecutiveBrief,
    ]
    .map(|template| to_value(template).unwrap());
    assert_eq!(
        variants,
        serialized
            .iter()
            .map(|value| value.as_str().unwrap())
            .collect()
    );
}

#[test]
fn annotation_payloads_match_typescript_fields() {
    let annotations = MeetingAnnotations {
        bookmarks: vec![SegmentBookmark {
            segment_index: 0,
            start: 12.5,
            tag: AnnotationTag::Decision,
            note: "Agree on launch date".into(),
            created_at: 7,
        }],
        live_markers: vec![LiveMarker {
            id: "marker".into(),
            time: 12.0,
            tag: AnnotationTag::Question,
            label: "Confirm scope".into(),
            created_at: 6,
        }],
        completed_actions: vec!["task".into()],
        scratchpad: "[00:12] Agreed".into(),
    };
    assert_interface("SegmentBookmark", &annotations.bookmarks[0]);
    assert_interface("LiveMarker", &annotations.live_markers[0]);
    assert_interface("MeetingAnnotations", &annotations);

    let dir = tempfile::tempdir().unwrap();
    let lib = Library::new(dir.path().join("meetings"));
    let meta = lib.create_recording("Planning", false, true).unwrap();
    lib.save_annotations(&meta.id, &annotations).unwrap();
    let jobs = Jobs::start(
        lib.clone(),
        dir.path().join("settings.json"),
        Box::new(|| anyhow::bail!("no engines")),
        std::sync::Arc::new(|_| {}),
    );
    let payload = detail(&lib, &jobs, &Settings::default(), &meta.id).unwrap();
    assert_eq!(
        to_value(&payload).unwrap()["annotations"],
        to_value(&annotations).unwrap()
    );
    assert_interface("MeetingDetail", payload);
}

#[test]
fn annotation_tags_match_typescript_literals() {
    let tags = API
        .split_once("export type AnnotationTag =")
        .unwrap()
        .1
        .split_once(';')
        .unwrap()
        .0
        .split('|')
        .map(quoted_literal)
        .collect::<BTreeSet<_>>();
    let payloads = [
        AnnotationTag::Key,
        AnnotationTag::Decision,
        AnnotationTag::Action,
        AnnotationTag::Question,
    ]
    .map(|tag| to_value(tag).unwrap());
    assert_eq!(
        tags,
        payloads
            .iter()
            .map(|value| value.as_str().unwrap())
            .collect()
    );
}

#[test]
fn inbox_commands_and_payload_match_typescript() {
    assert!(API.contains(r#"invoke<InboxActionItem[]>("list_action_items")"#));
    assert!(
        API.contains(r#"invoke<MeetingAnnotations>("toggle_meeting_action", { id, actionKey })"#)
    );
    let item = InboxActionItem {
        meeting_id: "123".into(),
        meeting_title: "Pilot review".into(),
        created_at: 100,
        action_key: r#"["Send report",0]"#.into(),
        task: "Send report".into(),
        assignee: Some("Saya".into()),
        due: None,
        completed: false,
        timestamp_s: Some(84.5),
        segment_index: Some(3),
    };
    assert_interface("InboxActionItem", &item);
    assert_eq!(
        to_value(item).unwrap(),
        json!({
            "meeting_id": "123", "meeting_title": "Pilot review", "created_at": 100,
            "action_key": r#"["Send report",0]"#, "task": "Send report", "assignee": "Saya",
            "due": null, "completed": false, "timestamp_s": 84.5, "segment_index": 3
        })
    );
}

#[test]
fn ask_commands_and_payload_match_typescript() {
    assert!(API.contains(r#"invoke<QaAnswer>("ask_meetings", { question, meetingId })"#));
    assert!(API.contains(r#"invoke<void>("cancel_ask")"#));
    let citation = QaCitation {
        meeting_id: "42".into(),
        meeting_title: "Planning".into(),
        speaker: Some("Dina".into()),
        timestamp_s: Some(96.0),
        segment_index: Some(3),
        quote: "Keep the pilot small.".into(),
    };
    assert_interface("QaCitation", &citation);
    let notes = QaCitation {
        speaker: None,
        timestamp_s: None,
        segment_index: None,
        ..citation.clone()
    };
    let payload = to_value(&notes).unwrap();
    let (_, interface) = API.split_once("export interface QaCitation {").unwrap();
    let (interface, _) = interface.split_once('}').unwrap();
    for (field, ts_type) in [
        ("speaker", "string"),
        ("timestamp_s", "number"),
        ("segment_index", "number"),
    ] {
        assert_eq!(payload.get(field), Some(&Value::Null));
        assert!(interface.contains(&format!("{field}: {ts_type} | null")));
    }
    assert_interface(
        "QaAnswer",
        QaAnswer {
            answer: "The team kept the pilot small.".into(),
            citations: vec![citation, notes],
            model: "local-model".into(),
            searched_meetings: 1,
            redacted_items: 2,
        },
    );
}

#[test]
fn search_command_and_payload_match_typescript() {
    assert!(API.contains(r#"invoke<SearchHit[]>("search_meetings", { query, limit })"#));
    let kinds = API
        .split_once("export type SearchKind =")
        .unwrap()
        .1
        .split_once(';')
        .unwrap()
        .0
        .split('|')
        .map(quoted_literal)
        .collect::<BTreeSet<_>>();
    let payloads = [
        SearchKind::Title,
        SearchKind::Speaker,
        SearchKind::Transcript,
        SearchKind::Notes,
        SearchKind::Scratchpad,
        SearchKind::Marker,
        SearchKind::Bookmark,
    ]
    .map(|kind| to_value(kind).unwrap());
    assert_eq!(
        kinds,
        payloads
            .iter()
            .map(|value| value.as_str().unwrap())
            .collect()
    );

    let hit = SearchHit {
        meeting_id: "123".into(),
        meeting_title: "Pilot review".into(),
        created_at: 400,
        kind: SearchKind::Bookmark,
        snippet: "Ship Friday".into(),
        speaker: Some("Rina".into()),
        timestamp_s: Some(84.5),
        segment_index: Some(3),
        tag: Some(AnnotationTag::Decision),
    };
    let payload = to_value(&hit).unwrap();
    assert_interface("SearchHit", &payload);
    assert_eq!(
        payload,
        json!({
            "meeting_id": "123", "meeting_title": "Pilot review", "created_at": 400,
            "kind": "bookmark", "snippet": "Ship Friday", "speaker": "Rina", "timestamp_s": 84.5,
            "segment_index": 3, "tag": "decision"
        })
    );
    let title = to_value(SearchHit {
        kind: SearchKind::Title,
        speaker: None,
        timestamp_s: None,
        segment_index: None,
        tag: None,
        ..hit
    })
    .unwrap();
    for field in ["speaker", "timestamp_s", "segment_index", "tag"] {
        assert_eq!(title.get(field), Some(&Value::Null));
    }
    for field in [
        "kind: SearchKind;",
        "speaker: string | null;",
        "timestamp_s: number | null;",
        "segment_index: number | null;",
        "tag: AnnotationTag | null;",
    ] {
        assert!(API.contains(field), "Missing {field}");
    }
}

#[test]
fn serialized_variants_match_typescript_discriminants_and_fields() {
    assert_tagged_union(
        "RecordingProblem",
        "kind",
        [
            Problem::MicBlocked,
            Problem::SystemBlocked,
            Problem::MicSilent,
            Problem::Other {
                message: "Device disconnected".into(),
            },
        ],
    );
    assert_tagged_union(
        "ProcessingInfo",
        "provider",
        [
            ProcessingInfo::Local {
                api_key_stored: false,
                api_key_source: ApiKeySource::None,
            },
            ProcessingInfo::OpenRouter {
                api_key_stored: true,
                api_key_source: ApiKeySource::Keychain,
            },
            ProcessingInfo::SelfHosted {
                host: "models.internal".into(),
                api_key_stored: false,
                api_key_source: ApiKeySource::Env,
            },
        ],
    );
}

#[test]
fn api_key_mutations_expose_only_the_write_argument() {
    assert!(API.contains("invoke<void>(\"set_api_key\", { key })"));
    assert!(API.contains("invoke<void>(\"clear_api_key\")"));
    let sources = API
        .split_once("export type ApiKeySource =")
        .unwrap()
        .1
        .split_once(';')
        .unwrap()
        .0
        .split('|')
        .map(quoted_literal)
        .collect::<BTreeSet<_>>();
    for source in [
        ApiKeySource::Keychain,
        ApiKeySource::Env,
        ApiKeySource::None,
    ] {
        assert!(sources.contains(to_value(source).unwrap().as_str().unwrap()));
    }
    assert_eq!(sources.len(), 3);
}
