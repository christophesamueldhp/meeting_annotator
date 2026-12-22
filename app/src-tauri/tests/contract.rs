use std::collections::{BTreeMap, BTreeSet, HashMap};

use annotator_app::commands::{
    EnvProviderStatus, FileFilter, Level, MeetingList, ProcessingInfo, RecordingError,
    RecordingStarted, detail,
};
use annotator_app::inbox::InboxActionItem;
use annotator_app::jobs::{JobEvent, Jobs};
use annotator_app::library::{
    AnnotationTag, Library, LiveMarker, MeetingAnnotations, MeetingView, Meta, SegmentBookmark,
    Source, Speaker, Status, StoredNotes,
};
use annotator_app::live::DraftLine;
use annotator_app::recorder::{AudioDeviceInfo, AudioDevices, Problem, Track};
use annotator_app::search::{SearchHit, SearchKind};
use annotator_app::session::RecordingPause;
use annotator_app::settings::{AsrProvider, NotesProviderChoice, Settings};
use annotator_app::setup::{DownloadProgress, MissingModel};
use annotator_core::notes::{ActionItem, NoteTemplate, Notes, NotesLang, Topic};
use annotator_core::qa::{QaAnswer, QaCitation};
use annotator_core::transcript::{AudioInfo, EngineInfo, Segment, Transcript};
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
fn mini_hud_command_matches_typescript() {
    assert!(API.contains(r#"invoke<boolean>("set_mini_hud", { enabled })"#));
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
    assert_interface("Meta", &meeting_view);
    assert_interface(
        "MeetingList",
        MeetingList {
            meetings: vec![meeting_view.clone()],
            annotation_counts: HashMap::from([("1".into(), 2)]),
        },
    );
    assert_interface(
        "RecordingStarted",
        RecordingStarted {
            meta: meeting_view,
            device: "Built-in Mic".into(),
            system_device: Some("System Audio".into()),
            live: true,
            elapsed_s: 0.5,
        },
    );
    assert_interface(
        "Level",
        Level {
            track: Track::Mic,
            rms: 0.25,
        },
    );
    assert_interface(
        "RecordingError",
        RecordingError {
            id: "1".into(),
            problem: Problem::MicBlocked,
        },
    );
    let segment = Segment {
        speaker: "spk0".into(),
        start: 0.0,
        end: 2.5,
        text: "Hello".into(),
        failed: true,
    };
    assert_interface("Segment", &segment);
    assert_interface(
        "Transcript",
        Transcript {
            version: 1,
            audio: AudioInfo {
                inputs: vec!["audio.wav".into()],
                duration_s: 2.5,
            },
            engine: EngineInfo {
                asr: "whisper".into(),
                diarizer: "pyannote".into(),
            },
            segments: vec![segment],
        },
    );
    assert_interface(
        "Speaker",
        Speaker {
            label: "spk0".into(),
            name: "Budi".into(),
        },
    );
    assert_interface("Settings", Settings::default());
    assert_interface(
        "Settings",
        Settings {
            asr_provider: AsrProvider::Custom,
            asr_model: Some("whisper-large-v3".into()),
            notes_provider: NotesProviderChoice::Openrouter,
            notes_model: Some("anthropic/claude-sonnet-4".into()),
            custom_base_url: Some("http://localhost:11434/v1".into()),
            openai_api_key: Some("sk-test".into()),
            openrouter_api_key: Some("or-test".into()),
            custom_api_key: Some("custom-test".into()),
            ..Settings::default()
        },
    );
    assert_interface("EnvProviderStatus", EnvProviderStatus::default());
    assert_interface(
        "EnvProviderStatus",
        EnvProviderStatus {
            openai_key: true,
            openrouter_key: true,
            custom_key: false,
            custom_base_url: Some("http://localhost:11434/v1".into()),
        },
    );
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
    assert!(API.contains(r#"invoke<StoredNotes>("generate_notes", { id, lang, template, focus, request: { generation, consent } })"#));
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
    assert!(API.contains(r#"invoke<MeetingAnnotations>("get_annotations", { id })"#));
    assert!(API.contains(r#"invoke<void>("save_annotations", { id, annotations })"#));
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
    assert!(API.contains(
        r#"askMeetings: (question: string, meetingId: string | null, onDraft?: (text: string) => void)"#
    ));
    assert!(API.contains("new Channel<string>"));
    assert!(API.contains(
        r#"invoke<QaAnswer>("ask_meetings", { question, meetingId, onDraft: channel })"#
    ));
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
            ProcessingInfo::Local,
            ProcessingInfo::OpenAI,
            ProcessingInfo::OpenRouter,
            ProcessingInfo::SelfHosted {
                host: "models.internal".into(),
            },
        ],
    );
}

#[test]
fn provider_enums_match_typescript_literals() {
    let asr_providers = API
        .split_once("export type AsrProvider =")
        .unwrap()
        .1
        .split_once(';')
        .unwrap()
        .0
        .split('|')
        .map(quoted_literal)
        .collect::<BTreeSet<_>>();
    let serialized_asr = [
        AsrProvider::Auto,
        AsrProvider::Local,
        AsrProvider::Openai,
        AsrProvider::Openrouter,
        AsrProvider::Custom,
    ]
    .map(|provider| to_value(provider).unwrap());
    assert_eq!(
        asr_providers,
        serialized_asr
            .iter()
            .map(|value| value.as_str().unwrap())
            .collect()
    );

    let notes_providers = API
        .split_once("export type NotesProviderChoice =")
        .unwrap()
        .1
        .split_once(';')
        .unwrap()
        .0
        .split('|')
        .map(quoted_literal)
        .collect::<BTreeSet<_>>();
    let serialized_notes = [
        NotesProviderChoice::Auto,
        NotesProviderChoice::Openai,
        NotesProviderChoice::Openrouter,
        NotesProviderChoice::Custom,
    ]
    .map(|provider| to_value(provider).unwrap());
    assert_eq!(
        notes_providers,
        serialized_notes
            .iter()
            .map(|value| value.as_str().unwrap())
            .collect()
    );
}

#[test]
fn native_file_picker_commands_and_filters_match_typescript() {
    assert!(API.contains(r#"invoke<string | null>("pick_open_file""#));
    assert!(API.contains(r#"invoke<string | null>("pick_save_file""#));
    assert!(API.contains("defaultPath:"));
    let filter = FileFilter {
        name: "Audio".into(),
        extensions: vec!["wav".into(), "mp3".into()],
    };
    assert_interface("DialogFilter", &filter);
    let round_trip: FileFilter = serde_json::from_value(to_value(&filter).unwrap()).unwrap();
    assert_eq!(round_trip.name, "Audio");
    assert_eq!(round_trip.extensions, ["wav", "mp3"]);
}
