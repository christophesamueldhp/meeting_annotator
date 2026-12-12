use std::collections::{BTreeMap, BTreeSet};

use annotator_app::commands::{ApiKeySource, ProcessingInfo};
use annotator_app::jobs::JobEvent;
use annotator_app::library::{MeetingView, Meta, Source, Status, StoredNotes};
use annotator_app::live::DraftLine;
use annotator_app::recorder::{AudioDeviceInfo, AudioDevices, Problem, Track};
use annotator_app::settings::Settings;
use annotator_app::setup::{DownloadProgress, MissingModel};
use annotator_core::notes::{Notes, NotesLang};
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
    assert_interface(
        "StoredNotes",
        StoredNotes {
            notes: Notes {
                lang: NotesLang::En,
                summary: "Planning meeting".into(),
                decisions: Vec::new(),
                action_items: Vec::new(),
                topics: Vec::new(),
            },
            model: "model".into(),
            created_at: 1,
            edited: false,
            outdated: false,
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
