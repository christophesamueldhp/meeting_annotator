use std::cell::RefCell;
use std::collections::{BTreeMap, HashMap, VecDeque};
use std::fs;
use std::io::{self, Read};
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::sync::mpsc;
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{SystemTime, UNIX_EPOCH};

use annotator_core::asr::AsrEngine;
use annotator_core::models::ModelStore;
use annotator_core::notes::openrouter::{NOTES_REASONING, OpenRouterLlm, default_notes_model};
use annotator_core::notes::{self, LlmEngine, NoteTemplate, Notes, NotesLang};
use annotator_core::openrouter::{
    ANNOTATOR_API_KEY_ENV, API_BASE_URL_ENV, ApiBaseUrl, NOTES_MODEL_ENV, OPENAI_API_KEY_ENV,
    OPENROUTER_API_KEY_ENV,
};
use annotator_core::pipeline::{CancelToken, OWNER_LABEL};
use annotator_core::qa::{QaAnswer, QaRequest, answer_question_streaming};
use annotator_core::subtitles::{self, SubtitleFormat};
use annotator_core::transcript::Transcript;
use annotator_core::turns::{ClipConfig, clips_for_span};
use annotator_core::{audio, filters};
use anyhow::{Context, ensure};
use serde::{Deserialize, Serialize};
use tauri::ipc::Channel;
use tauri::{
    AppHandle, Emitter, LogicalSize, Manager, PhysicalPosition, PhysicalSize, State, WebviewWindow,
};
use tauri_plugin_dialog::DialogExt;

use crate::export::{self, Format};
use crate::inbox::{self, InboxActionItem};
use crate::jobs::{Jobs, NotesClaim};
use crate::library::{
    self, Library, MeetingAnnotations, MeetingView, Meta, Source, Speaker, Status, StoredNotes,
};
use crate::live::{self, LiveMsg};
use crate::qa;
use crate::recorder::{self, AudioDevices, Problem, Recorder, RecordingTrack, Track};
use crate::search::{self, SearchHit};
use crate::session::{Capture, RecordingPause, Session};
use crate::settings::{NotesProviderChoice, Retention, Settings};
use crate::setup::{self, MissingModel};
use crate::{lock, log};

pub const MEETING_UPDATED: &str = "meeting-updated";
pub const JOB_PROGRESS: &str = "job-progress";
pub const RECORDING_LEVEL: &str = "recording-level";
/// The UI must call `stop_recording` on receiving this event; the backend only reports.
pub const RECORDING_ERROR: &str = "recording-error";
pub const LIVE_DRAFT: &str = "live-draft";
pub const LIVE_DRAFT_ERROR: &str = "live-draft-error";
pub const SETUP_PROGRESS: &str = "setup-progress";
pub const SETUP_DONE: &str = "setup-done";
pub const SETUP_ERROR: &str = "setup-error";
pub const SETUP_CANCELLED: &str = "setup-cancelled";
/// Payload: the meeting id, once notes generation for it has ended (saved or failed).
pub const NOTES_DONE: &str = "notes-done";

const TITLE: &str = "Meeting Annotator";
const RECORDING_TITLE: &str = "● Recording · Meeting Annotator";
const PAUSED_TITLE: &str = "⏸ Paused · Meeting Annotator";
const MAX_AUTHORIZED_PATHS: usize = 64;
const MAX_AUDIO_IMPORT_BYTES: u64 = 4 * 1024 * 1024 * 1024;

#[derive(Default)]
pub enum RecordingSlot {
    #[default]
    Idle,
    Starting,
    Active(Session),
}

impl RecordingSlot {
    fn is_idle(&self) -> bool {
        matches!(self, Self::Idle)
    }

    fn is_active(&self) -> bool {
        matches!(self, Self::Active(_))
    }

    fn active(&self) -> Option<&Session> {
        match self {
            Self::Active(session) => Some(session),
            Self::Idle | Self::Starting => None,
        }
    }

    fn take_active(&mut self) -> Option<Session> {
        match std::mem::replace(self, Self::Idle) {
            Self::Active(session) => Some(session),
            other => {
                *self = other;
                None
            }
        }
    }
}

struct StartingRecording {
    slot: Arc<Mutex<RecordingSlot>>,
    committed: bool,
}

impl StartingRecording {
    fn claim(slot: &Arc<Mutex<RecordingSlot>>) -> Result<Self, Problem> {
        let mut guard = lock(slot);
        if !guard.is_idle() {
            return Err(Problem::from_message("A recording is already running."));
        }
        *guard = RecordingSlot::Starting;
        Ok(Self {
            slot: slot.clone(),
            committed: false,
        })
    }

    fn commit(mut self, session: Session) {
        *lock(&self.slot) = RecordingSlot::Active(session);
        self.committed = true;
    }
}

impl Drop for StartingRecording {
    fn drop(&mut self) {
        if !self.committed {
            let mut guard = lock(&self.slot);
            if matches!(*guard, RecordingSlot::Starting) {
                *guard = RecordingSlot::Idle;
            }
        }
    }
}

#[derive(Default)]
pub(crate) struct AuthorizedPaths {
    entries: VecDeque<(PathBuf, PathBuf)>,
}

impl AuthorizedPaths {
    fn record(&mut self, path: PathBuf) {
        let normalized = normalize_path(&path);
        if self.entries.len() >= MAX_AUTHORIZED_PATHS {
            self.entries.pop_front();
        }
        self.entries.push_back((path, normalized));
    }

    fn consume(&mut self, path: &Path) -> bool {
        let normalized = normalize_path(path);
        if let Some(pos) = self
            .entries
            .iter()
            .rposition(|(raw, norm)| raw == path || norm == &normalized)
        {
            self.entries.remove(pos);
            true
        } else {
            false
        }
    }
}

fn lexical_normalize(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for component in path.components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir => {
                if matches!(out.components().next_back(), Some(Component::Normal(_))) {
                    out.pop();
                } else if !out.has_root() {
                    out.push(component);
                }
            }
            other => out.push(other),
        }
    }
    out
}

fn normalize_path(path: &Path) -> PathBuf {
    if let Ok(canonical) = fs::canonicalize(path) {
        return canonical;
    }
    let absolute = if path.is_absolute() {
        lexical_normalize(path)
    } else if let Ok(cwd) = std::env::current_dir() {
        lexical_normalize(&cwd.join(path))
    } else {
        lexical_normalize(path)
    };
    if let Ok(canonical) = fs::canonicalize(&absolute) {
        return canonical;
    }
    let mut tail = Vec::new();
    let mut current = absolute.as_path();
    while let (Some(parent), Some(name)) = (current.parent(), current.file_name()) {
        tail.push(name);
        current = parent;
        if let Ok(mut canonical) = fs::canonicalize(current) {
            for part in tail.into_iter().rev() {
                canonical.push(part);
            }
            return canonical;
        }
    }
    absolute
}

fn ensure_outside_app_data(path: &Path, library_root: &Path) -> anyhow::Result<()> {
    let app_data = library_root.parent().unwrap_or(library_root);
    let normalized_path = normalize_path(path);
    let normalized_app_data = normalize_path(app_data);
    let normalized_library = normalize_path(library_root);
    ensure!(
        !normalized_path.starts_with(&normalized_app_data)
            && !normalized_path.starts_with(&normalized_library),
        "Choose a destination outside the Meeting Annotator data folder."
    );
    Ok(())
}

fn ensure_extension(path: &Path, expected: &str) -> anyhow::Result<()> {
    let matches = path
        .extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(|ext| ext.eq_ignore_ascii_case(expected));
    ensure!(matches, "Export path must end with .{expected}.");
    Ok(())
}

fn authorize_import_path(
    authorized: &Mutex<AuthorizedPaths>,
    path: PathBuf,
) -> anyhow::Result<String> {
    let text = path
        .to_str()
        .context("The selected file path is not valid UTF-8.")?
        .to_owned();
    lock(authorized).record(path);
    Ok(text)
}

fn authorize_export_path(
    authorized: &Mutex<AuthorizedPaths>,
    library_root: &Path,
    path: PathBuf,
) -> anyhow::Result<String> {
    let text = path
        .to_str()
        .context("The selected file path is not valid UTF-8.")?
        .to_owned();
    ensure_outside_app_data(&path, library_root)?;
    lock(authorized).record(path);
    Ok(text)
}

fn take_authorized_import(authorized: &Mutex<AuthorizedPaths>, path: &Path) -> anyhow::Result<()> {
    ensure!(
        lock(authorized).consume(path),
        "Choose a file with the file picker before importing."
    );
    Ok(())
}

fn take_authorized_export(
    authorized: &Mutex<AuthorizedPaths>,
    library_root: &Path,
    path: &Path,
    expected_ext: &str,
) -> anyhow::Result<()> {
    ensure!(
        lock(authorized).consume(path),
        "Choose a destination with the save dialog before exporting."
    );
    ensure_outside_app_data(path, library_root)?;
    ensure_extension(path, expected_ext)?;
    Ok(())
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct FileFilter {
    pub name: String,
    pub extensions: Vec<String>,
}

#[derive(Clone)]
pub struct AppState {
    pub library: Library,
    pub(crate) settings: Arc<crate::SettingsCache>,
    pub store: Arc<ModelStore>,
    pub asr: Arc<Mutex<setup::Asr>>,
    pub jobs: Arc<Jobs>,
    pub(crate) engines: Arc<crate::engine_cache::EngineCache>,
    pub recording: Arc<Mutex<RecordingSlot>>,
    pub downloading: Arc<Mutex<Option<CancelToken>>>,
    pub asking: Arc<Mutex<Option<CancelToken>>>,
    pub(crate) hud_restore: Arc<Mutex<Option<SavedWindowBounds>>>,
    pub(crate) authorized_imports: Arc<Mutex<AuthorizedPaths>>,
    pub(crate) authorized_exports: Arc<Mutex<AuthorizedPaths>>,
}

struct ActiveOperation {
    slot: Arc<Mutex<Option<CancelToken>>>,
    cancel: CancelToken,
}

impl ActiveOperation {
    fn claim(slot: &Arc<Mutex<Option<CancelToken>>>) -> Option<Self> {
        let mut active = lock(slot);
        if active.is_some() {
            return None;
        }
        let cancel = active.insert(CancelToken::default()).clone();
        Some(Self {
            slot: slot.clone(),
            cancel,
        })
    }
}

impl Drop for ActiveOperation {
    fn drop(&mut self) {
        lock(&self.slot).take();
    }
}

pub(crate) struct SavedWindowBounds {
    position: Option<PhysicalPosition<i32>>,
    size: Option<PhysicalSize<u32>>,
    maximized: bool,
}

impl SavedWindowBounds {
    fn restore(&self, window: &WebviewWindow) -> tauri::Result<()> {
        let on_top = window.set_always_on_top(false);
        let minimum = window.set_min_size(Some(LogicalSize::new(800.0, 500.0)));
        let size = if self.maximized {
            Ok(())
        } else {
            match self.size {
                Some(size) => window.set_size(size),
                None => window.set_size(LogicalSize::new(1280.0, 800.0)),
            }
        };
        let position = self
            .position
            .map_or(Ok(()), |position| window.set_position(position));
        let maximized = if self.maximized {
            window.maximize()
        } else {
            Ok(())
        };
        on_top.and(minimum).and(size).and(position).and(maximized)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Mode {
    InPerson,
    Online,
}

#[derive(Clone, Serialize)]
pub struct Level {
    pub track: Track,
    pub rms: f32,
}

#[derive(Clone, Serialize)]
pub struct RecordingError {
    pub id: String,
    pub problem: Problem,
}

type Res<T> = Result<T, String>;

async fn blocking<T: Send + 'static>(work: impl FnOnce() -> Res<T> + Send + 'static) -> Res<T> {
    tauri::async_runtime::spawn_blocking(work)
        .await
        .map_err(|e| e.to_string())?
}

fn err(e: anyhow::Error) -> String {
    format!("{e:#}")
}

#[derive(Serialize)]
pub struct MeetingDetail {
    meta: MeetingView,
    transcript: Option<Transcript>,
    transcript_error: Option<String>,
    speakers: Vec<Speaker>,
    audio_path: String,
    notes: Option<StoredNotes>,
    notes_busy: bool,
    annotations: MeetingAnnotations,
    /// When the audio will be deleted automatically (unix seconds), if it will be.
    audio_deletion_at: Option<u64>,
}

#[derive(Serialize)]
pub struct RecordingStarted {
    pub meta: MeetingView,
    pub device: String,
    pub system_device: Option<String>,
    pub live: bool,
    pub elapsed_s: f64,
}

struct DetailParts {
    meta: Meta,
    transcript: Option<Transcript>,
    transcript_error: Option<String>,
    notes: Option<StoredNotes>,
    annotations: MeetingAnnotations,
}

fn build_detail(
    lib: &Library,
    jobs: &Jobs,
    settings: &Settings,
    parts: DetailParts,
) -> MeetingDetail {
    let DetailParts {
        meta,
        transcript,
        transcript_error,
        notes,
        annotations,
    } = parts;
    let speakers = transcript
        .as_ref()
        .map(|t| library::speakers(&meta, t))
        .unwrap_or_default();
    let audio_path = if meta.audio_file.is_empty() {
        String::new()
    } else {
        lib.playback_path(&meta).to_string_lossy().into_owned()
    };
    let audio_deletion_at = (settings.retention_notice_answered && transcript.is_some())
        .then(|| library::audio_due_at(&meta, settings.retention))
        .flatten();
    let notes_busy = jobs.notes_busy(&meta.id);
    MeetingDetail {
        meta: meta.into(),
        transcript,
        transcript_error,
        speakers,
        audio_path,
        notes,
        notes_busy,
        annotations,
        audio_deletion_at,
    }
}

fn detail_with_meta(
    lib: &Library,
    jobs: &Jobs,
    settings: &Settings,
    meta: Meta,
) -> MeetingDetail {
    let (transcript, transcript_error) = match lib.load_transcript(&meta.id) {
        Ok(t) => (t, None),
        Err(e) => (None, Some(err(e))),
    };
    let notes = readable_notes(lib, &meta.id);
    let annotations = readable_annotations(lib, &meta.id);
    build_detail(
        lib,
        jobs,
        settings,
        DetailParts {
            meta,
            transcript,
            transcript_error,
            notes,
            annotations,
        },
    )
}

fn detail_from_edit(
    lib: &Library,
    jobs: &Jobs,
    settings: &Settings,
    edited: library::TranscriptEdit,
) -> MeetingDetail {
    let annotations = edited
        .annotations
        .unwrap_or_else(|| readable_annotations(lib, &edited.meta.id));
    build_detail(
        lib,
        jobs,
        settings,
        DetailParts {
            meta: edited.meta,
            transcript: Some(edited.transcript),
            transcript_error: None,
            notes: edited.notes,
            annotations,
        },
    )
}

pub fn detail(
    lib: &Library,
    jobs: &Jobs,
    settings: &Settings,
    id: &str,
) -> anyhow::Result<MeetingDetail> {
    let meta = lib.load(id)?;
    Ok(detail_with_meta(lib, jobs, settings, meta))
}

pub fn load_meeting_annotations(lib: &Library, id: &str) -> anyhow::Result<MeetingAnnotations> {
    lib.load(id)?;
    lib.load_annotations(id)
}

fn readable_notes(lib: &Library, id: &str) -> Option<StoredNotes> {
    lib.load_notes(id).unwrap_or_else(|_| {
        log::warn("ignoring unreadable meeting notes");
        None
    })
}

fn readable_annotations(lib: &Library, id: &str) -> MeetingAnnotations {
    lib.load_annotations(id).unwrap_or_else(|_| {
        log::warn(&format!("meeting {id}: ignoring unreadable annotations"));
        MeetingAnnotations::default()
    })
}

fn exportable_notes(lib: &Library, id: &str) -> Option<StoredNotes> {
    readable_notes(lib, id).filter(|n| !n.outdated)
}

fn strips(lib: &Library) -> anyhow::Result<HashMap<String, Vec<Option<u8>>>> {
    let mut out = HashMap::new();
    for meta in lib.list()? {
        if meta.status != Status::Ready {
            continue;
        }
        let strip = match meta.speaker_strip {
            Some(strip) => Ok(Some(strip)),
            None => lib.backfill_speaker_strip(&meta.id),
        };
        match strip {
            Ok(Some(strip)) => {
                out.insert(meta.id, strip);
            }
            Ok(None) => {}
            Err(_) => log::warn(&format!(
                "ignoring unreadable transcript of meeting {}",
                meta.id
            )),
        }
    }
    Ok(out)
}

fn set_title(app: &AppHandle, title: &str) {
    if let Some(window) = app.get_webview_window("main") {
        let _ = window.set_title(title);
    }
}

fn emit_updated(app: &AppHandle, meta: &Meta) {
    let _ = app.emit(MEETING_UPDATED, MeetingView::from(meta.clone()));
}

fn is_recording(state: &AppState, id: &str) -> bool {
    lock(&state.recording)
        .active()
        .is_some_and(|s| s.id() == id)
}

#[tauri::command]
pub async fn setup_status(state: State<'_, AppState>) -> Res<Vec<MissingModel>> {
    let store = state.store.clone();
    let asr = lock(&state.asr).clone();
    blocking(move || Ok(setup::missing(&store, &asr))).await
}

#[tauri::command]
pub fn download_models(app: AppHandle, state: State<AppState>) {
    let Some(operation) = ActiveOperation::claim(&state.downloading) else {
        return;
    };
    let asr = lock(&state.asr).clone();
    let store = state.store.clone();
    thread::spawn(move || {
        let result = setup::download_missing(&store, &asr, &operation.cancel, &|p| {
            let _ = app.emit(SETUP_PROGRESS, p);
        });
        let cancelled = operation.cancel.is_cancelled();
        drop(operation);
        let _ = match (cancelled, result) {
            (true, _) => app.emit(SETUP_CANCELLED, ()),
            (false, Ok(())) => app.emit(SETUP_DONE, ()),
            (false, Err(e)) => {
                log::warn("model setup failed");
                app.emit(SETUP_ERROR, err(e))
            }
        };
    });
}

#[tauri::command]
pub fn cancel_download(state: State<AppState>) {
    if let Some(cancel) = lock(&state.downloading).as_ref() {
        cancel.cancel();
    }
}

#[derive(Serialize)]
#[serde(tag = "provider")]
pub enum ProcessingInfo {
    Local,
    OpenAI,
    OpenRouter,
    #[serde(rename = "Self-hosted")]
    SelfHosted {
        host: String,
    },
}

#[tauri::command]
pub fn processing_info(state: State<AppState>) -> Res<ProcessingInfo> {
    ProcessingInfo::for_asr(&lock(&state.asr))
}

impl ProcessingInfo {
    fn for_asr(asr: &setup::Asr) -> Res<Self> {
        match asr {
            setup::Asr::Local => Ok(Self::Local),
            setup::Asr::Remote { base_url, .. } => {
                if base_url.is_openai() {
                    Ok(Self::OpenAI)
                } else if base_url.is_openrouter() {
                    Ok(Self::OpenRouter)
                } else {
                    Ok(Self::SelfHosted {
                        host: base_url.host(),
                    })
                }
            }
            setup::Asr::Unavailable(error) => Err(error.clone()),
        }
    }
}

#[derive(Serialize)]
pub struct MeetingList {
    pub meetings: Vec<MeetingView>,
    pub annotation_counts: HashMap<String, usize>,
}

#[tauri::command]
pub async fn list_meetings(state: State<'_, AppState>) -> Res<MeetingList> {
    let state = state.inner().clone();
    blocking(move || {
        let mut annotation_counts = HashMap::new();
        let meetings = state.library.list().map_err(err)?;
        for meta in &meetings {
            match state.library.annotation_mark_count(&meta.id) {
                Ok(Some(count)) => {
                    annotation_counts.insert(meta.id.clone(), count);
                }
                Ok(None) => {}
                Err(_) => log::warn(&format!(
                    "meeting {}: ignoring unreadable annotations",
                    meta.id
                )),
            }
        }
        Ok(MeetingList {
            meetings: meetings.into_iter().map(Into::into).collect(),
            annotation_counts,
        })
    })
    .await
}

#[tauri::command]
pub async fn search_meetings(
    state: State<'_, AppState>,
    query: String,
    limit: Option<usize>,
) -> Res<Vec<SearchHit>> {
    let library = state.library.clone();
    tauri::async_runtime::spawn_blocking(move || search::search(&library, &query, limit))
        .await
        .map_err(|e| e.to_string())?
        .map_err(err)
}

#[tauri::command]
pub async fn list_action_items(state: State<'_, AppState>) -> Res<Vec<InboxActionItem>> {
    let library = state.library.clone();
    tauri::async_runtime::spawn_blocking(move || inbox::list_action_items(&library))
        .await
        .map_err(|e| e.to_string())?
        .map_err(err)
}

#[tauri::command]
pub async fn toggle_meeting_action(
    state: State<'_, AppState>,
    id: String,
    action_key: String,
) -> Res<MeetingAnnotations> {
    let library = state.library.clone();
    tauri::async_runtime::spawn_blocking(move || library.toggle_meeting_action(&id, action_key))
        .await
        .map_err(|e| e.to_string())?
        .map_err(err)
}

#[tauri::command]
pub async fn get_meeting(state: State<'_, AppState>, id: String) -> Res<MeetingDetail> {
    let state = state.inner().clone();
    blocking(move || detail(&state.library, &state.jobs, &state.settings.get(), &id).map_err(err))
        .await
}

#[tauri::command]
pub async fn get_annotations(state: State<'_, AppState>, id: String) -> Res<MeetingAnnotations> {
    let library = state.library.clone();
    blocking(move || load_meeting_annotations(&library, &id).map_err(err)).await
}

#[tauri::command]
pub async fn meeting_strips(state: State<'_, AppState>) -> Res<HashMap<String, Vec<Option<u8>>>> {
    let state = state.inner().clone();
    blocking(move || strips(&state.library).map_err(err)).await
}

fn start_track(
    app: &AppHandle,
    input: RecordingTrack<'_>,
    clock: Arc<recorder::ActiveClock>,
    sender: Option<mpsc::Sender<recorder::DraftAudio>>,
    system_sound: Option<Arc<AtomicBool>>,
    id: &str,
) -> anyhow::Result<Recorder> {
    let track = input.kind;
    let (level_app, error_app) = (app.clone(), app.clone());
    let error_id = id.to_owned();
    Recorder::start(
        input,
        clock,
        sender,
        system_sound,
        move |rms| {
            let _ = level_app.emit(RECORDING_LEVEL, Level { track, rms });
        },
        move |message| {
            let problem = Problem::from_message(&message);
            if matches!(problem, Problem::Other { .. }) {
                log::warn(&format!("meeting {error_id}: {track:?} recording error"));
            }
            let _ = error_app.emit(
                RECORDING_ERROR,
                RecordingError {
                    id: error_id.clone(),
                    problem,
                },
            );
        },
    )
}

#[tauri::command]
pub async fn start_recording(
    app: AppHandle,
    state: State<'_, AppState>,
    title: String,
    mode: Mode,
    consent_confirmed: Option<bool>,
) -> Result<RecordingStarted, Problem> {
    let state = state.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        let problem = |e: anyhow::Error| Problem::from_message(&err(e));
        let consent_confirmed = consent_confirmed.unwrap_or_default();
        if !consent_confirmed {
            return Err(Problem::from_message(
                "Confirm participant consent before recording.",
            ));
        }
        let claim = StartingRecording::claim(&state.recording)?;
        let asr = lock(&state.asr).clone();
        let settings = state.settings.get();
        if let setup::Asr::Unavailable(error) = &asr {
            return Err(Problem::from_message(error));
        }
        let live = live::Config::for_recording(&asr, &state.store, &settings);
        let receivers = RefCell::new(Vec::new());
        let open = |id: &str, track, path: &Path, clock, system_sound, _: &CancelToken| {
            let sender = live.as_ref().map(|_| {
                let (tx, rx) = mpsc::channel();
                receivers.borrow_mut().push((track, rx));
                tx
            });
            let recorder = start_track(
                &app,
                RecordingTrack {
                    kind: track,
                    path,
                    preferred_device: match track {
                        Track::Mic => settings.mic_device.as_deref(),
                        Track::System => settings.system_device.as_deref(),
                    },
                },
                clock,
                sender,
                system_sound,
                id,
            )?;
            Ok(Box::new(recorder) as Box<dyn Capture>)
        };
        let (mut session, meta) = Session::start(
            &state.library,
            &title,
            mode == Mode::Online,
            consent_confirmed,
            &open,
        )
        .map_err(problem)?;
        let live_enabled = live.is_some();
        if let Some(config) = live {
            session.start_live(|cancel| {
                receivers
                    .into_inner()
                    .into_iter()
                    .map(|(track, audio)| {
                        let app = app.clone();
                        let id = meta.id.clone();
                        live::spawn(
                            track,
                            config.clone(),
                            state.engines.clone(),
                            audio,
                            cancel.clone(),
                            move |msg| {
                                let state = app.state::<AppState>();
                                let is_current = lock(&state.recording)
                                    .active()
                                    .is_some_and(|session| session.id() == id);
                                if !is_current {
                                    return;
                                }
                                let _ = match msg {
                                    LiveMsg::Line(line) => app.emit(LIVE_DRAFT, line),
                                    LiveMsg::Error(e) => {
                                        log::warn(&format!(
                                            "meeting {id}: {track:?} live draft error"
                                        ));
                                        app.emit(LIVE_DRAFT_ERROR, e)
                                    }
                                };
                            },
                        )
                    })
                    .collect()
            });
        }
        let result = RecordingStarted {
            device: session.device().to_string(),
            system_device: session.system_device().map(str::to_string),
            live: live_enabled,
            meta: meta.clone().into(),
            elapsed_s: session.elapsed_s(),
        };
        claim.commit(session);
        set_title(&app, RECORDING_TITLE);
        emit_updated(&app, &meta);
        Ok(result)
    })
    .await
    .map_err(|e| Problem::from_message(&e.to_string()))?
}

fn set_recording_pause(
    session: Option<&Session>,
    paused: bool,
    title: impl FnOnce(&'static str),
) -> Res<RecordingPause> {
    let session = session.ok_or_else(|| "No recording is running.".to_string())?;
    let result = if paused {
        session.pause()
    } else {
        session.resume()
    };
    title(if result.paused {
        PAUSED_TITLE
    } else {
        RECORDING_TITLE
    });
    Ok(result)
}

#[tauri::command]
pub fn pause_recording(app: AppHandle, state: State<AppState>) -> Res<RecordingPause> {
    let mut next_title = None;
    let result = {
        let recording = lock(&state.recording);
        set_recording_pause(recording.active(), true, |title| next_title = Some(title))
    };
    if let Some(title) = next_title {
        set_title(&app, title);
    }
    result
}

#[tauri::command]
pub fn resume_recording(app: AppHandle, state: State<AppState>) -> Res<RecordingPause> {
    let mut next_title = None;
    let result = {
        let recording = lock(&state.recording);
        set_recording_pause(recording.active(), false, |title| next_title = Some(title))
    };
    if let Some(title) = next_title {
        set_title(&app, title);
    }
    result
}

fn change_mini_hud(app: &AppHandle, state: &AppState, enabled: bool) -> anyhow::Result<bool> {
    if enabled {
        let active = lock(&state.recording).is_active();
        ensure!(active, "No recording is running.");
    }
    let mut restore = lock(&state.hud_restore);
    if enabled == restore.is_some() {
        return Ok(enabled);
    }
    let window = app
        .get_webview_window("main")
        .context("The main window is unavailable.")?;
    if let Some(saved) = restore.as_ref() {
        saved.restore(&window)?;
        *restore = None;
        return Ok(false);
    }

    ensure!(
        !window.is_fullscreen()?,
        "Exit full screen before opening Mini HUD."
    );
    let saved = SavedWindowBounds {
        position: window.outer_position().ok(),
        size: window.inner_size().ok(),
        maximized: window.is_maximized()?,
    };
    if saved.maximized {
        window.unmaximize()?;
    }
    let result = window
        .set_min_size(Some(LogicalSize::new(380.0, 200.0)))
        .and_then(|()| window.set_size(LogicalSize::new(440.0, 240.0)))
        .and_then(|()| window.set_always_on_top(true));
    if result.is_ok() || saved.restore(&window).is_err() {
        *restore = Some(saved);
    }
    result?;
    Ok(true)
}

#[tauri::command]
pub fn set_mini_hud(app: AppHandle, state: State<'_, AppState>, enabled: bool) -> Res<bool> {
    change_mini_hud(&app, &state, enabled).map_err(err)
}

pub fn stop(
    app: &AppHandle,
    state: &AppState,
    num_speakers: Option<usize>,
) -> anyhow::Result<Option<Meta>> {
    let Some(session) = lock(&state.recording).take_active() else {
        return Ok(None);
    };
    session.cancel_live();
    set_title(app, TITLE);
    let stopped = session.stop(&state.library, |id| state.jobs.enqueue(id, num_speakers))?;
    if let Some(meta) = &stopped.meta {
        emit_updated(app, meta);
    }
    match stopped.queue_error {
        Some(e) => Err(e),
        None => Ok(stopped.meta),
    }
}

pub fn save_on_exit(state: &AppState) -> anyhow::Result<()> {
    let session = lock(&state.recording).take_active();
    match session {
        Some(session) => session.save_on_exit(&state.library),
        None => Ok(()),
    }
}

/// `async` so joining the writers and scanning a silent track run off the main thread.
#[tauri::command]
pub async fn stop_recording(
    app: AppHandle,
    state: State<'_, AppState>,
    num_speakers: Option<usize>,
) -> Res<Option<MeetingView>> {
    let state = state.inner().clone();
    blocking(move || {
        let stopped = stop(&app, &state, num_speakers);
        let handle = app.clone();
        if app
            .run_on_main_thread(move || {
                let state = handle.state::<AppState>();
                let idle = lock(&state.recording).is_idle();
                if idle && change_mini_hud(&handle, &state, false).is_err() {
                    log::warn("could not restore the main window after recording");
                }
            })
            .is_err()
        {
            log::warn("could not schedule restoring the main window");
        }
        stopped.map(|meta| meta.map(Into::into)).map_err(err)
    })
    .await
}

fn copy_audio_file(src: &Path, dst: &Path) -> anyhow::Result<()> {
    let meta = fs::metadata(src).context("Choose a readable audio file.")?;
    ensure!(meta.is_file(), "Choose a readable audio file.");
    ensure!(
        meta.len() <= MAX_AUDIO_IMPORT_BYTES,
        "The audio file exceeds 4 GiB."
    );
    let file = fs::File::open(src).with_context(|| format!("Could not open {}", src.display()))?;
    ensure!(
        file.metadata()
            .context("Could not inspect the audio file.")?
            .is_file(),
        "Choose a readable audio file."
    );
    let mut out =
        fs::File::create(dst).with_context(|| format!("Could not write {}", dst.display()))?;
    let copied = io::copy(&mut file.take(MAX_AUDIO_IMPORT_BYTES + 1), &mut out)
        .with_context(|| format!("Could not copy {}", src.display()))?;
    ensure!(
        copied <= MAX_AUDIO_IMPORT_BYTES,
        "The audio file exceeds 4 GiB."
    );
    Ok(())
}

fn import_audio_file(lib: &Library, jobs: &Jobs, src: &Path) -> anyhow::Result<Meta> {
    let meta = fs::metadata(src).context("Choose a readable audio file.")?;
    ensure!(meta.is_file(), "Choose a readable audio file.");
    ensure!(
        meta.len() <= MAX_AUDIO_IMPORT_BYTES,
        "The audio file exceeds 4 GiB."
    );
    let ext = src
        .extension()
        .map(|e| e.to_string_lossy().to_lowercase())
        .context("The file has no extension, so its format is unknown.")?;
    ensure!(
        matches!(
            ext.as_str(),
            "wav" | "mp3" | "m4a" | "flac" | "ogg" | "aac" | "mp4" | "alac" | "mov"
        ),
        "This audio file extension is unsupported."
    );
    let title = src
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default();
    let name = src.file_name().map(|s| s.to_string_lossy().into_owned());
    let meta = lib.import_audio(&title, &ext, name, |dst| copy_audio_file(src, dst))?;
    match jobs.enqueue(&meta.id, None) {
        Ok(queued) => Ok(queued),
        Err(e) => {
            let _ = lib.delete(&meta.id);
            Err(e)
        }
    }
}

#[tauri::command]
pub async fn import_audio(state: State<'_, AppState>, path: String) -> Res<MeetingView> {
    let state = state.inner().clone();
    blocking(move || {
        let src = Path::new(&path);
        take_authorized_import(&state.authorized_imports, src).map_err(err)?;
        import_audio_file(&state.library, &state.jobs, src)
            .map(Into::into)
            .map_err(err)
    })
    .await
}

#[tauri::command]
pub async fn transcribe(
    state: State<'_, AppState>,
    id: String,
    num_speakers: Option<usize>,
) -> Res<MeetingView> {
    let state = state.inner().clone();
    blocking(move || {
        if is_recording(&state, &id) {
            return Err("Stop the recording first.".into());
        }
        let meta = state.library.load(&id).map_err(err)?;
        if meta.audio_file.is_empty() {
            return Err(library::NO_IMPORTED_AUDIO.into());
        }
        let queued = state.jobs.enqueue(&id, num_speakers).map_err(err)?;
        Ok(queued.into())
    })
    .await
}

#[tauri::command]
pub async fn import_transcript(
    app: AppHandle,
    state: State<'_, AppState>,
    path: String,
) -> Res<MeetingView> {
    let state = state.inner().clone();
    blocking(move || {
        let src = Path::new(&path);
        take_authorized_import(&state.authorized_imports, src).map_err(err)?;
        let meta = import_subtitle_file(&state.library, src).map_err(err)?;
        emit_updated(&app, &meta);
        Ok(meta.into())
    })
    .await
}

fn import_subtitle_file(lib: &Library, path: &Path) -> anyhow::Result<Meta> {
    const MAX_BYTES: u64 = 16 * 1024 * 1024;
    let ext = path
        .extension()
        .and_then(|ext| ext.to_str())
        .unwrap_or_default();
    let format = match ext.to_ascii_lowercase().as_str() {
        "vtt" => SubtitleFormat::WebVtt,
        "srt" => SubtitleFormat::SubRip,
        _ => anyhow::bail!("Choose a WebVTT (.vtt) or SubRip (.srt) file."),
    };
    let metadata = path
        .metadata()
        .context("Could not open the transcript file.")?;
    ensure!(metadata.is_file(), "Choose a transcript file.");
    ensure!(
        metadata.len() <= MAX_BYTES,
        "The transcript file exceeds 16 MiB."
    );
    let mut bytes = Vec::new();
    fs::File::open(path)
        .context("Could not open the transcript file.")?
        .take(MAX_BYTES + 1)
        .read_to_end(&mut bytes)
        .context("Could not read the transcript file.")?;
    ensure!(
        bytes.len() as u64 <= MAX_BYTES,
        "The transcript file exceeds 16 MiB."
    );
    let input = std::str::from_utf8(&bytes).context("The transcript file must be UTF-8.")?;
    let parsed = subtitles::parse(input, format)?;
    let title = path.file_stem().unwrap_or_default().to_string_lossy();
    let name = path
        .file_name()
        .map(|name| name.to_string_lossy().into_owned());
    lib.import_transcript(&title, name, &parsed.transcript, parsed.speaker_names)
}

#[tauri::command]
pub async fn cancel_job(state: State<'_, AppState>, id: String) -> Res<()> {
    let state = state.inner().clone();
    blocking(move || state.jobs.cancel(&id).map_err(err)).await
}

#[tauri::command]
pub async fn rename_meeting(
    app: AppHandle,
    state: State<'_, AppState>,
    id: String,
    title: String,
) -> Res<MeetingView> {
    let state = state.inner().clone();
    blocking(move || {
        let title = title.trim();
        if title.is_empty() {
            return Err("The title can't be empty.".into());
        }
        let renamed = state.library.rename(&id, title).map_err(err)?;
        emit_updated(&app, &renamed);
        Ok(renamed.into())
    })
    .await
}

#[tauri::command]
pub async fn set_meeting_tags(
    app: AppHandle,
    state: State<'_, AppState>,
    id: String,
    tags: Vec<String>,
) -> Res<MeetingView> {
    let state = state.inner().clone();
    blocking(move || {
        let meta = state.library.set_tags(&id, &tags).map_err(err)?;
        emit_updated(&app, &meta);
        Ok(meta.into())
    })
    .await
}

#[tauri::command]
pub async fn rename_speaker(
    app: AppHandle,
    state: State<'_, AppState>,
    id: String,
    label: String,
    name: String,
) -> Res<MeetingDetail> {
    let state = state.inner().clone();
    blocking(move || {
        let meta = state.jobs.rename_speaker(&id, &label, &name).map_err(err)?;
        emit_updated(&app, &meta);
        Ok(detail_with_meta(
            &state.library,
            &state.jobs,
            &state.settings.get(),
            meta,
        ))
    })
    .await
}

#[tauri::command]
pub async fn move_segment(
    app: AppHandle,
    state: State<'_, AppState>,
    id: String,
    index: usize,
    label: Option<String>,
) -> Res<MeetingDetail> {
    let state = state.inner().clone();
    blocking(move || {
        let _claim = state.jobs.begin_transcript_edit(&id).map_err(err)?;
        let edited = state
            .library
            .move_transcript_segment_detail(&id, index, label.as_deref())
            .map_err(err)?;
        let updated = detail_from_edit(&state.library, &state.jobs, &state.settings.get(), edited);
        let _ = app.emit(MEETING_UPDATED, &updated.meta);
        Ok(updated)
    })
    .await
}

#[tauri::command]
pub async fn edit_segment_text(
    state: State<'_, AppState>,
    id: String,
    index: usize,
    text: String,
    restore_failed: Option<bool>,
) -> Res<MeetingDetail> {
    let state = state.inner().clone();
    blocking(move || {
        let _claim = state.jobs.begin_transcript_edit(&id).map_err(err)?;
        let edited = state
            .library
            .edit_transcript_detail(&id, |t| {
                library::set_text(t, index, &text)?;
                t.segments[index].failed = restore_failed.unwrap_or(false);
                Ok(())
            })
            .map_err(err)?;
        Ok(detail_from_edit(
            &state.library,
            &state.jobs,
            &state.settings.get(),
            edited,
        ))
    })
    .await
}

#[tauri::command]
pub async fn split_segment(
    app: AppHandle,
    state: State<'_, AppState>,
    id: String,
    index: usize,
    split_at: usize,
) -> Res<MeetingDetail> {
    let state = state.inner().clone();
    blocking(move || {
        let _claim = state.jobs.begin_transcript_edit(&id).map_err(err)?;
        let edited = state
            .library
            .split_segment_detail(&id, index, split_at)
            .map_err(err)?;
        let updated = detail_from_edit(&state.library, &state.jobs, &state.settings.get(), edited);
        let _ = app.emit(MEETING_UPDATED, &updated.meta);
        Ok(updated)
    })
    .await
}

#[tauri::command]
pub async fn merge_segment(
    app: AppHandle,
    state: State<'_, AppState>,
    id: String,
    index: usize,
) -> Res<MeetingDetail> {
    let state = state.inner().clone();
    blocking(move || {
        let _claim = state.jobs.begin_transcript_edit(&id).map_err(err)?;
        let edited = state.library.merge_segment_detail(&id, index).map_err(err)?;
        let updated = detail_from_edit(&state.library, &state.jobs, &state.settings.get(), edited);
        let _ = app.emit(MEETING_UPDATED, &updated.meta);
        Ok(updated)
    })
    .await
}

#[tauri::command]
pub async fn retry_segment(
    state: State<'_, AppState>,
    id: String,
    index: usize,
    hint: Option<String>,
) -> Res<MeetingDetail> {
    if is_recording(&state, &id) {
        return Err("Stop the recording first.".into());
    }
    let claim = state.jobs.begin_transcript_edit(&id).map_err(err)?;
    let state = state.inner().clone();
    let asr = lock(&state.asr).clone();
    blocking(move || {
        let _claim = claim;
        let lease = state.engines.acquire();
        let settings = state.settings.get();
        retranscribe_clip(
            &state.library,
            &id,
            index,
            hint.as_deref(),
            &settings,
            || Ok(setup::load_asr(&state.store, &asr, &lease)?.0),
        )
        .map_err(err)?;
        detail(&state.library, &state.jobs, &settings, &id).map_err(err)
    })
    .await
}

fn retranscribe_clip(
    library: &Library,
    id: &str,
    index: usize,
    hint: Option<&str>,
    settings: &Settings,
    load_asr: impl FnOnce() -> anyhow::Result<Arc<dyn AsrEngine>>,
) -> anyhow::Result<()> {
    let meta = library.load(id)?;
    ensure!(!meta.audio_file.is_empty(), library::NO_IMPORTED_AUDIO);
    ensure!(meta.can_transcribe(), "The meeting audio was deleted.");
    let transcript = library
        .load_transcript(id)?
        .context("This meeting has no transcript yet.")?;
    let segment = transcript
        .segments
        .get(index)
        .context("Segment not found.")?;
    let path = match library.system_audio_path(&meta) {
        Some(path) if segment.speaker != OWNER_LABEL => path,
        _ => library.audio_path(&meta),
    };
    let duration = hound::WavReader::open(&path)
        .ok()
        .and_then(|reader| {
            let rate = reader.spec().sample_rate;
            (rate > 0).then(|| f64::from(reader.duration()) / f64::from(rate))
        })
        .unwrap_or(transcript.audio.duration_s.max(segment.end));
    let clips = clips_for_span(segment.start, segment.end, duration, &ClipConfig::default());
    ensure!(!clips.is_empty(), "There is no audio in this segment.");
    let mut options = settings.asr_options();
    options.glossary.extend(
        hint.unwrap_or_default()
            .split([',', '\n'])
            .map(str::trim)
            .filter(|term| !term.is_empty())
            .map(str::to_owned),
    );
    let asr = load_asr()?;
    let cancel = CancelToken::default();
    let mut parts = Vec::new();
    for clip in clips {
        let (samples, rate) = export::read_audio_range(&path, clip.start, clip.end)
            .context("Could not open the clip audio")?;
        if samples.is_empty() {
            continue;
        }
        let mut samples = if rate == audio::SAMPLE_RATE {
            samples
        } else {
            audio::resample(&samples, rate, audio::SAMPLE_RATE)?
        };
        samples
            .truncate((ClipConfig::default().max_len_s * f64::from(audio::SAMPLE_RATE)) as usize);
        let text = asr.transcribe(&samples, &options, &cancel)?;
        if let Some(text) = filters::clean_transcription(&text) {
            parts.push(text);
        }
    }
    ensure!(
        !parts.is_empty(),
        "No speech was transcribed. Try again with a hint."
    );
    library.save_retried_segment(id, &transcript, index, &parts.join(" "))
}

#[tauri::command]
pub async fn delete_meeting(state: State<'_, AppState>, id: String) -> Res<()> {
    let state = state.inner().clone();
    blocking(move || {
        if is_recording(&state, &id) {
            return Err("Stop the recording first.".into());
        }
        state.jobs.delete_meeting(&id).map_err(err)
    })
    .await
}

#[tauri::command]
pub async fn delete_audio(state: State<'_, AppState>, id: String) -> Res<MeetingView> {
    let state = state.inner().clone();
    blocking(move || {
        let meta = state.jobs.delete_audio(&id).map_err(err)?;
        Ok(meta.into())
    })
    .await
}

#[tauri::command]
pub async fn get_settings(state: State<'_, AppState>) -> Res<Settings> {
    let settings = state.settings.clone();
    blocking(move || Ok(settings.get())).await
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct EnvProviderStatus {
    pub openai_key: bool,
    pub openrouter_key: bool,
    pub custom_key: bool,
    pub custom_base_url: Option<String>,
}

fn env_provider_status_from(read_env: impl Fn(&str) -> Option<String>) -> EnvProviderStatus {
    EnvProviderStatus {
        openai_key: env_trimmed(&read_env, OPENAI_API_KEY_ENV).is_some(),
        openrouter_key: env_trimmed(&read_env, OPENROUTER_API_KEY_ENV).is_some(),
        custom_key: env_trimmed(&read_env, ANNOTATOR_API_KEY_ENV).is_some(),
        custom_base_url: env_trimmed(&read_env, API_BASE_URL_ENV)
            .and_then(|url| ApiBaseUrl::parse(&url).ok())
            .map(|url| url.as_str().to_owned()),
    }
}

#[tauri::command]
pub fn env_provider_status() -> EnvProviderStatus {
    env_provider_status_from(|name| std::env::var(name).ok())
}

#[tauri::command]
pub async fn save_settings(state: State<'_, AppState>, settings: Settings) -> Res<Settings> {
    let cache = state.settings.clone();
    let asr = state.asr.clone();
    blocking(move || {
        let saved = cache.save_preferences(settings).map_err(err)?;
        *lock(&asr) = setup::Asr::from_settings(&saved);
        Ok(saved)
    })
    .await
}

#[tauri::command]
pub async fn list_audio_devices() -> Res<AudioDevices> {
    blocking(move || recorder::list_audio_devices().map_err(err)).await
}

fn env_trimmed(read_env: &impl Fn(&str) -> Option<String>, name: &str) -> Option<String> {
    read_env(name)
        .map(|value| value.trim().to_owned())
        .filter(|value| !value.is_empty())
}

fn resolve_custom_notes_endpoint(
    url: &str,
    settings: &Settings,
    read_env: &impl Fn(&str) -> Option<String>,
    pick_model: impl Fn(&ApiBaseUrl) -> String,
) -> anyhow::Result<(ApiBaseUrl, String, String)> {
    let base_url = ApiBaseUrl::parse(url)?;
    let api_key = setup::api_key_for_url(&base_url, settings, read_env);
    if (base_url.is_openai() || base_url.is_openrouter()) && api_key.is_empty() {
        anyhow::bail!(
            "{} is not set. Add it in Settings or .env.",
            base_url.key_env()
        );
    }
    let model = pick_model(&base_url);
    Ok((base_url, api_key, model))
}

fn resolve_notes_endpoint(
    asr: &setup::Asr,
    settings: &Settings,
    read_env: impl Fn(&str) -> Option<String>,
) -> anyhow::Result<(ApiBaseUrl, String, String)> {
    let override_model = setup::clean_str(settings.notes_model.as_deref())
        .or_else(|| env_trimmed(&read_env, NOTES_MODEL_ENV));
    let pick_model = |base_url: &ApiBaseUrl| {
        override_model
            .clone()
            .unwrap_or_else(|| default_notes_model(base_url).to_owned())
    };
    match settings.notes_provider {
        NotesProviderChoice::Openai => {
            let Some(api_key) = setup::openai_api_key(settings, &read_env) else {
                anyhow::bail!("OPENAI_API_KEY is not set. Add it in Settings or .env.");
            };
            let base_url = ApiBaseUrl::openai();
            let model = pick_model(&base_url);
            Ok((base_url, api_key, model))
        }
        NotesProviderChoice::Openrouter => {
            let Some(api_key) = setup::openrouter_api_key(settings, &read_env) else {
                anyhow::bail!("OPENROUTER_API_KEY is not set. Add it in Settings or .env.");
            };
            let base_url = ApiBaseUrl::default();
            let model = pick_model(&base_url);
            Ok((base_url, api_key, model))
        }
        NotesProviderChoice::Custom => {
            let Some(url) = setup::custom_base_url(settings, &read_env) else {
                anyhow::bail!(
                    "Custom API base URL is not set. Add it in Settings or set ANNOTATOR_API_BASE_URL."
                );
            };
            resolve_custom_notes_endpoint(&url, settings, &read_env, pick_model)
        }
        NotesProviderChoice::Auto => match asr {
            setup::Asr::Remote {
                base_url, api_key, ..
            } => Ok((base_url.clone(), api_key.clone(), pick_model(base_url))),
            setup::Asr::Local => {
                if let Some(api_key) = setup::openai_api_key(settings, &read_env) {
                    let base_url = ApiBaseUrl::openai();
                    let model = pick_model(&base_url);
                    return Ok((base_url, api_key, model));
                }
                if let Some(api_key) = setup::openrouter_api_key(settings, &read_env) {
                    let base_url = ApiBaseUrl::default();
                    let model = pick_model(&base_url);
                    return Ok((base_url, api_key, model));
                }
                if let Some(url) = setup::custom_base_url(settings, &read_env) {
                    return resolve_custom_notes_endpoint(&url, settings, &read_env, pick_model);
                }
                anyhow::bail!("Notes require an API provider configured in Settings or .env.")
            }
            setup::Asr::Unavailable(error) => anyhow::bail!("{error}"),
        },
    }
}

fn should_redact_notes(settings: &Settings, base_url: &ApiBaseUrl) -> bool {
    settings.redact_pii_for_cloud && !base_url.is_loopback()
}

fn unix_now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

/// For the first-launch notice: how many meetings would lose their audio now, per period.
#[tauri::command]
pub async fn retention_notice_counts(
    state: State<'_, AppState>,
) -> Res<BTreeMap<Retention, usize>> {
    let library = state.library.clone();
    blocking(move || Ok(library.audio_due_counts(unix_now()))).await
}

/// Deletes the due audio right away: the daily run has already passed for this launch.
#[tauri::command]
pub async fn answer_retention_notice(
    app: AppHandle,
    state: State<'_, AppState>,
    retention: Retention,
) -> Res<Settings> {
    let state = state.inner().clone();
    blocking(move || {
        let settings = state
            .settings
            .update(|settings| {
                settings.retention = retention;
                settings.retention_notice_answered = true;
            })
            .map_err(err)?;
        let deleted = state.jobs.delete_due_audio(&settings, unix_now());
        for meta in deleted {
            emit_updated(&app, &meta);
        }
        Ok(settings)
    })
    .await
}

#[tauri::command]
pub async fn pick_open_file(
    app: AppHandle,
    state: State<'_, AppState>,
    title: Option<String>,
    filters: Option<Vec<FileFilter>>,
) -> Res<Option<String>> {
    let authorized = state.authorized_imports.clone();
    blocking(move || {
        let mut dialog = app.dialog().file();
        if let Some(title) = title {
            dialog = dialog.set_title(title);
        }
        if let Some(filters) = filters {
            for filter in filters {
                let extensions: Vec<&str> = filter.extensions.iter().map(String::as_str).collect();
                dialog = dialog.add_filter(&filter.name, &extensions);
            }
        }
        let Some(selected) = dialog.blocking_pick_file() else {
            return Ok(None);
        };
        let path = selected
            .into_path()
            .map_err(|_| "The selected file cannot be accessed as a local path.".to_string())?;
        authorize_import_path(&authorized, path)
            .map(Some)
            .map_err(err)
    })
    .await
}

#[tauri::command]
pub async fn pick_save_file(
    app: AppHandle,
    state: State<'_, AppState>,
    title: Option<String>,
    default_path: Option<String>,
    filters: Option<Vec<FileFilter>>,
) -> Res<Option<String>> {
    let authorized = state.authorized_exports.clone();
    let library_root = state.library.root().to_path_buf();
    blocking(move || {
        let mut dialog = app.dialog().file();
        if let Some(title) = title {
            dialog = dialog.set_title(title);
        }
        if let Some(default_path) = default_path {
            dialog = dialog.set_file_name(default_path);
        }
        if let Some(filters) = filters {
            for filter in filters {
                let extensions: Vec<&str> = filter.extensions.iter().map(String::as_str).collect();
                dialog = dialog.add_filter(&filter.name, &extensions);
            }
        }
        let Some(selected) = dialog.blocking_save_file() else {
            return Ok(None);
        };
        let path = selected.into_path().map_err(|_| {
            "The selected destination cannot be accessed as a local path.".to_string()
        })?;
        authorize_export_path(&authorized, &library_root, path)
            .map(Some)
            .map_err(err)
    })
    .await
}

#[tauri::command]
pub async fn export_meeting(
    state: State<'_, AppState>,
    id: String,
    format: Format,
    path: String,
) -> Res<()> {
    let state = state.inner().clone();
    blocking(move || {
        let dest = Path::new(&path);
        take_authorized_export(
            &state.authorized_exports,
            state.library.root(),
            dest,
            format.extension(),
        )
        .map_err(err)?;
        let meta = state.library.load(&id).map_err(err)?;
        let transcript = state
            .library
            .load_transcript(&id)
            .map_err(err)?
            .ok_or("This meeting has no transcript yet.")?;
        let notes = exportable_notes(&state.library, &id);
        let annotations = readable_annotations(&state.library, &id);
        export::export(
            &meta,
            transcript,
            notes.as_ref().map(|n| &n.notes),
            &annotations,
            format,
            dest,
        )
        .map_err(err)
    })
    .await
}

#[tauri::command]
pub async fn export_audio_clip(
    state: State<'_, AppState>,
    id: String,
    index: usize,
    path: String,
) -> Res<()> {
    let state = state.inner().clone();
    blocking(move || {
        let dest = Path::new(&path);
        take_authorized_export(&state.authorized_exports, state.library.root(), dest, "wav")
            .map_err(err)?;
        export::export_segment_clip(&state.library, &id, index, dest).map_err(err)
    })
    .await
}

#[tauri::command]
pub async fn export_action_items_ics(
    state: State<'_, AppState>,
    path: String,
    meeting_id: Option<String>,
) -> Res<usize> {
    let state = state.inner().clone();
    blocking(move || {
        let dest = Path::new(&path);
        take_authorized_export(&state.authorized_exports, state.library.root(), dest, "ics")
            .map_err(err)?;
        export::export_action_items(&state.library, meeting_id.as_deref(), unix_now(), dest)
            .map_err(err)
    })
    .await
}

struct NotesProvider<'a> {
    llm: &'a dyn LlmEngine,
    model: &'a str,
    redaction_terms: Option<&'a [String]>,
}

fn make_notes(
    lib: &Library,
    id: &str,
    lang: NotesLang,
    template: NoteTemplate,
    focus: Option<&str>,
    provider: NotesProvider<'_>,
    claim: &NotesClaim,
) -> anyhow::Result<StoredNotes> {
    let meta = lib.load(id)?;
    let transcript = lib
        .load_transcript(id)?
        .ok_or_else(|| anyhow::anyhow!("This meeting has no transcript yet."))?;
    let named = library::named(&meta, transcript);
    let MeetingAnnotations {
        scratchpad,
        live_markers,
        bookmarks,
        ..
    } = lib.load_annotations(id)?;
    let context = notes::AnnotationContext {
        scratchpad,
        live_markers: live_markers
            .into_iter()
            .map(|marker| notes::MarkerHint {
                time: marker.time,
                tag: marker.tag.as_str().into(),
                label: marker.label,
            })
            .collect(),
        bookmarks: bookmarks
            .into_iter()
            .map(|bookmark| notes::BookmarkHint {
                segment_index: bookmark.segment_index,
                start: bookmark.start,
                tag: bookmark.tag.as_str().into(),
                note: bookmark.note,
            })
            .collect(),
    };
    let focus = focus.map(|focus| {
        focus
            .split(['\n', '\r'])
            .map(str::trim)
            .filter(|line| !line.is_empty())
            .collect::<Vec<_>>()
            .join(" ")
    });
    let generated = notes::generate_with_metadata(
        &named.segments,
        notes::NotesOptions {
            lang,
            template,
            context: &context,
            focus: focus.as_deref(),
            redaction_terms: provider.redaction_terms,
        },
        provider.llm,
        claim.cancel_token(),
    )?;
    let stored = StoredNotes {
        notes: generated.notes,
        model: provider.model.to_owned(),
        created_at: unix_now(),
        edited: false,
        outdated: false,
        redacted_items: generated.redacted_items,
        focus: generated.focus,
    };
    claim.save(lib, &stored)?;
    Ok(stored)
}

fn notes_error(e: anyhow::Error) -> String {
    match e.downcast_ref::<annotator_core::Error>() {
        Some(annotator_core::Error::NotesFormat(_)) => {
            log::warn("notes model returned an unreadable reply");
            "The model returned notes in an unexpected format. Try again.".into()
        }
        Some(annotator_core::Error::Notes(message)) => {
            let mut chars = message.chars();
            let first = chars.next().map(|c| c.to_uppercase().collect::<String>());
            format!("{}{}.", first.unwrap_or_default(), chars.as_str())
        }
        _ => err(e),
    }
}

fn destination(base: &ApiBaseUrl) -> String {
    if base.is_openai() {
        "OpenAI".into()
    } else if base.is_openrouter() {
        "OpenRouter".into()
    } else {
        format!(
            "{}://{}",
            base.as_str().split_once(':').unwrap().0,
            base.host()
        )
    }
}

#[tauri::command]
pub fn notes_destination(state: State<AppState>) -> Option<String> {
    resolve_notes_endpoint(&lock(&state.asr), &state.settings.get(), |name| {
        std::env::var(name).ok()
    })
    .ok()
    .map(|(base, _, _)| destination(&base))
}

#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
enum Generation {
    Automatic,
    Create,
    Replace,
}

impl Generation {
    fn check(
        &self,
        lib: &Library,
        id: &str,
        settings: &Settings,
        base: &ApiBaseUrl,
        consent: &str,
    ) -> anyhow::Result<()> {
        anyhow::ensure!(
            destination(base) == consent,
            "The notes provider changed. Confirm the new destination."
        );
        if matches!(self, Self::Automatic) {
            let meta = lib.load(id)?;
            anyhow::ensure!(
                settings.automatic_notes
                    && meta.status == Status::Ready
                    && meta.source == Source::Recorded
                    && meta.consent_confirmed_at.is_some(),
                "Automatic notes are unavailable for this recording."
            );
        }
        if !matches!(self, Self::Replace) {
            anyhow::ensure!(
                lib.load_notes(id)?.is_none(),
                "This meeting already has notes."
            );
        }
        Ok(())
    }
}

#[derive(Deserialize)]
pub struct NotesRequest {
    generation: Generation,
    consent: String,
}

#[tauri::command]
pub async fn generate_notes(
    app: AppHandle,
    state: State<'_, AppState>,
    id: String,
    lang: NotesLang,
    template: Option<NoteTemplate>,
    focus: Option<String>,
    request: NotesRequest,
) -> Res<StoredNotes> {
    let asr = lock(&state.asr).clone();
    let claim = state.jobs.begin_notes(&id).map_err(err)?;
    let (library, settings_cache, job_id) =
        (state.library.clone(), state.settings.clone(), id.clone());
    // The HTTP client is blocking; on an async worker it panics in debug builds.
    let result = tauri::async_runtime::spawn_blocking(move || -> anyhow::Result<StoredNotes> {
        let settings = settings_cache.get();
        let (base_url, api_key, model) =
            resolve_notes_endpoint(&asr, &settings, |name| std::env::var(name).ok())?;
        request
            .generation
            .check(&library, &job_id, &settings, &base_url, &request.consent)?;
        let llm = OpenRouterLlm::for_endpoint(&model, &base_url, &api_key)?
            .with_reasoning(NOTES_REASONING);
        make_notes(
            &library,
            &job_id,
            lang,
            template.unwrap_or_default(),
            focus.as_deref(),
            NotesProvider {
                llm: &llm,
                model: &model,
                redaction_terms: should_redact_notes(&settings, &base_url)
                    .then_some(settings.redaction_terms.as_slice()),
            },
            &claim,
        )
    })
    .await;
    let _ = app.emit(NOTES_DONE, &id);
    result.map_err(|e| e.to_string())?.map_err(notes_error)
}

#[tauri::command]
pub fn cancel_notes(state: State<AppState>, id: String) {
    state.jobs.cancel_notes(&id);
}

#[tauri::command]
pub async fn ask_meetings(
    state: State<'_, AppState>,
    question: String,
    meeting_id: Option<String>,
    on_draft: Channel<String>,
) -> Res<QaAnswer> {
    if question.trim().is_empty() {
        return Err("Enter a question about your meetings.".into());
    }
    let operation =
        ActiveOperation::claim(&state.asking).ok_or("A question is already in progress.")?;
    let cancel = operation.cancel.clone();
    let worker_cancel = cancel.clone();
    let library = state.library.clone();
    let settings_cache = state.settings.clone();
    let asr = lock(&state.asr).clone();
    let result = tauri::async_runtime::spawn_blocking(move || -> anyhow::Result<QaAnswer> {
        let settings = settings_cache.get();
        let _operation = operation;
        let cancel = worker_cancel;
        let (sources, searched_meetings) =
            qa::collect(&library, &question, meeting_id.as_deref(), &cancel)?;
        if cancel.is_cancelled() {
            return Err(annotator_core::Error::Cancelled.into());
        }
        ensure!(
            !sources.is_empty(),
            "No searchable meeting content was found."
        );
        let (base_url, api_key, model) =
            resolve_notes_endpoint(&asr, &settings, |name| std::env::var(name).ok())?;
        let llm = OpenRouterLlm::for_endpoint(&model, &base_url, &api_key)?
            .with_reasoning(NOTES_REASONING);
        let terms = should_redact_notes(&settings, &base_url)
            .then_some(settings.redaction_terms.as_slice());
        Ok(answer_question_streaming(
            &QaRequest {
                question: &question,
                sources: &sources,
                searched_meetings,
                llm: &llm,
                model: &model,
                redaction_terms: terms,
                cancel: &cancel,
            },
            &mut |draft| {
                if !cancel.is_cancelled() {
                    let _ = on_draft.send(draft.to_owned());
                }
            },
        )?)
    })
    .await;
    if cancel.is_cancelled() {
        return Err(annotator_core::Error::Cancelled.to_string());
    }
    result.map_err(|e| e.to_string())?.map_err(err)
}

#[tauri::command]
pub fn cancel_ask(state: State<AppState>) {
    if let Some(cancel) = lock(&state.asking).as_ref() {
        cancel.cancel();
    }
}

#[tauri::command]
pub async fn save_notes(state: State<'_, AppState>, id: String, notes: Notes) -> Res<StoredNotes> {
    let state = state.inner().clone();
    blocking(move || state.jobs.save_notes(&id, notes).map_err(err)).await
}

#[tauri::command]
pub async fn save_annotations(
    state: State<'_, AppState>,
    id: String,
    annotations: MeetingAnnotations,
) -> Res<()> {
    let state = state.inner().clone();
    blocking(move || {
        state
            .jobs
            .save_annotations(&id, &annotations)
            .map(|_| ())
            .map_err(err)
    })
    .await
}

#[cfg(target_os = "macos")]
fn open_macos_privacy_settings(anchor: &str) -> Res<()> {
    run_settings_command(std::process::Command::new("open").arg(format!(
        "x-apple.systempreferences:com.apple.preference.security?{anchor}"
    )))
}

#[cfg(target_os = "windows")]
fn open_windows_settings(uri: &str) -> Res<()> {
    run_settings_command(std::process::Command::new("cmd").args(["/C", "start", "", uri]))
}

#[cfg(any(target_os = "macos", target_os = "windows"))]
fn run_settings_command(command: &mut std::process::Command) -> Res<()> {
    let status = command.status().map_err(|e| e.to_string())?;
    if status.success() {
        Ok(())
    } else {
        Err(format!("Could not open settings ({status})."))
    }
}

#[tauri::command]
pub async fn open_logs_folder() -> Res<()> {
    blocking(move || log::open_folder().map_err(|e| e.to_string())).await
}

#[tauri::command]
pub async fn open_mic_settings() -> Res<()> {
    blocking(move || {
        #[cfg(target_os = "macos")]
        let result = open_macos_privacy_settings("Privacy_Microphone");
        #[cfg(target_os = "windows")]
        let result = open_windows_settings("ms-settings:privacy-microphone");
        #[cfg(not(any(target_os = "macos", target_os = "windows")))]
        let result = Err(
            "Open your desktop settings and check microphone access for Meeting Annotator.".into(),
        );
        result
    })
    .await
}

#[tauri::command]
pub async fn open_system_audio_settings() -> Res<()> {
    blocking(move || {
        #[cfg(target_os = "macos")]
        let result = open_macos_privacy_settings("Privacy_ScreenCapture");
        #[cfg(target_os = "windows")]
        let result = open_windows_settings("ms-settings:sound");
        #[cfg(not(any(target_os = "macos", target_os = "windows")))]
        let result = Err("Open your desktop sound settings to check your audio output.".into());
        result
    })
    .await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pause_commands_require_a_session_and_set_the_title_for_each_state() {
        struct TestMic(std::path::PathBuf);

        impl Capture for TestMic {
            fn path(&self) -> &Path {
                &self.0
            }
            fn device(&self) -> &str {
                "Microphone"
            }
            fn stop(self: Box<Self>) -> anyhow::Result<f64> {
                Ok(0.0)
            }
        }

        for paused in [true, false] {
            let error = set_recording_pause(None, paused, |_| panic!("no session")).unwrap_err();
            assert_eq!(error, "No recording is running.");
        }
        let dir = tempfile::tempdir().unwrap();
        let library = Library::new(dir.path().join("meetings"));
        let (session, _) = Session::start(&library, "Test", false, true, &|_, _, path, _, _, _| {
            Ok(Box::new(TestMic(path.to_path_buf())))
        })
        .unwrap();
        let pause = set_recording_pause(Some(&session), true, |title| {
            assert_eq!(title, "⏸ Paused · Meeting Annotator");
        })
        .unwrap();
        let resume = set_recording_pause(Some(&session), false, |title| {
            assert_eq!(title, "● Recording · Meeting Annotator");
        })
        .unwrap();
        assert!(pause.paused);
        assert!(!resume.paused);
        assert_eq!(resume.elapsed_s, pause.elapsed_s);
    }

    struct ClipAsr {
        mean: f32,
        result: &'static str,
        calls: Arc<Mutex<Vec<usize>>>,
    }

    impl AsrEngine for ClipAsr {
        fn transcribe(
            &self,
            samples: &[f32],
            opts: &annotator_core::asr::AsrOptions,
            _: &CancelToken,
        ) -> annotator_core::Result<String> {
            assert_eq!(opts.lang, annotator_core::asr::Lang::Auto);
            assert_eq!(opts.glossary, ["Dina", "API"]);
            assert!(
                samples
                    .iter()
                    .all(|sample| (sample - self.mean).abs() < 0.001)
            );
            lock(&self.calls).push(samples.len());
            Ok(self.result.into())
        }

        fn name(&self) -> String {
            "clip test".into()
        }
    }

    fn clip_settings() -> Settings {
        Settings {
            asr_lang: "auto".into(),
            ..Settings::default()
        }
    }

    fn test_clip_asr(
        mean: f32,
        result: &'static str,
        calls: &Arc<Mutex<Vec<usize>>>,
    ) -> Arc<dyn AsrEngine> {
        Arc::new(ClipAsr {
            mean,
            result,
            calls: calls.clone(),
        })
    }

    fn sample_wav(path: &Path, level: f32, seconds: usize) {
        let samples = vec![level; seconds * audio::SAMPLE_RATE as usize];
        fs::write(path, audio::wav_bytes(&samples, audio::SAMPLE_RATE)).unwrap();
    }

    #[test]
    fn clip_retry_uses_the_appropriate_track_and_clears_failed_flags() {
        let dir = tempfile::tempdir().unwrap();
        let lib = Library::new(dir.path());
        let mut meta = lib
            .create("T", Source::Recorded, "wav", None, Status::Ready)
            .unwrap();
        meta.system_audio_file = Some(library::SYSTEM_AUDIO.into());
        lib.save(&meta).unwrap();
        sample_wav(&lib.audio_path(&meta), 0.25, 5);
        sample_wav(&lib.system_audio_path(&meta).unwrap(), -0.25, 5);
        let mut transcript = library::tests::transcript(&[OWNER_LABEL, "spk0"]);
        for (index, segment) in transcript.segments.iter_mut().enumerate() {
            let start = index as f64 + 1.0;
            *segment = annotator_core::transcript::Segment::failed(
                segment.speaker.clone(),
                start,
                start + 1.0,
            );
        }
        lib.save_transcript(&meta.id, &transcript).unwrap();
        let mut notes = library::tests::sample_notes();
        notes.decision_sources[0] = vec![1];
        lib.edit_notes(&meta.id, notes.clone()).unwrap();
        for (index, mean) in [0.25, -0.25].into_iter().enumerate() {
            let calls = Arc::new(Mutex::new(Vec::new()));
            retranscribe_clip(
                &lib,
                &meta.id,
                index,
                Some(" Dina, , \nAPI\n "),
                &clip_settings(),
                || Ok(test_clip_asr(mean, "  Approved by Dina.  ", &calls)),
            )
            .unwrap();
            let lengths = lock(&calls);
            assert_eq!(lengths.len(), 1);
            assert!(lengths[0].abs_diff(22_400) <= 1);
        }
        let after = lib.load_transcript(&meta.id).unwrap().unwrap();
        for (segment, before) in after.segments.iter().zip(transcript.segments) {
            assert_eq!(
                *segment,
                annotator_core::transcript::Segment {
                    text: "Approved by Dina.".into(),
                    failed: false,
                    ..before
                }
            );
        }
        let stored = lib.load_notes(&meta.id).unwrap().unwrap();
        assert!(stored.outdated);
        assert_eq!(stored.notes, notes);
    }

    #[test]
    fn retry_chunks_long_imports_and_preserves_the_text_if_output_is_filtered() {
        let dir = tempfile::tempdir().unwrap();
        let lib = Library::new(dir.path());
        let meta = lib
            .create("T", Source::Imported, "wav", None, Status::Ready)
            .unwrap();
        sample_wav(&lib.audio_path(&meta), 0.25, 65);
        let mut transcript = library::tests::transcript(&["spk0"]);
        transcript.segments[0].start = 0.1;
        transcript.segments[0].end = 64.9;
        lib.save_transcript(&meta.id, &transcript).unwrap();
        let calls = Arc::new(Mutex::new(Vec::new()));
        let run = |result| {
            retranscribe_clip(
                &lib,
                &meta.id,
                0,
                Some("Dina, API"),
                &clip_settings(),
                || Ok(test_clip_asr(0.25, result, &calls)),
            )
        };
        let error = run(" Thanks for watching! ").unwrap_err();
        assert!(error.to_string().contains("No speech was transcribed"));
        assert_eq!(lib.load_transcript(&meta.id).unwrap(), Some(transcript));
        {
            let mut lengths = lock(&calls);
            assert_eq!(lengths.len(), 3);
            assert!(
                lengths
                    .iter()
                    .all(|count| *count <= 30 * audio::SAMPLE_RATE as usize)
            );
            lengths.clear();
        }
        run("Approved.").unwrap();
        assert_eq!(
            lib.load_transcript(&meta.id).unwrap().unwrap().segments[0].text,
            "Approved. Approved. Approved."
        );
    }

    #[test]
    fn a_retry_refuses_deleted_audio_or_a_transcript_changed_during_asr() {
        let dir = tempfile::tempdir().unwrap();
        let lib = Library::new(dir.path());
        let mut meta = lib
            .create("T", Source::Imported, "wav", None, Status::Ready)
            .unwrap();
        sample_wav(&lib.audio_path(&meta), 0.25, 5);
        let t = library::tests::transcript(&["spk0"]);
        lib.save_transcript(&meta.id, &t).unwrap();
        let result = retranscribe_clip(
            &lib,
            &meta.id,
            0,
            Some("Dina, API"),
            &clip_settings(),
            || {
                lib.edit_transcript(&meta.id, |t| library::set_text(t, 0, "Human edit"))?;
                Ok(test_clip_asr(0.25, "ASR output", &Arc::default()))
            },
        );
        assert!(
            result
                .unwrap_err()
                .to_string()
                .contains("transcript changed")
        );
        assert_eq!(
            lib.load_transcript(&meta.id).unwrap().unwrap().segments[0].text,
            "Human edit"
        );
        meta.audio_deleted_at = Some(1);
        lib.save(&meta).unwrap();
        let result = retranscribe_clip(&lib, &meta.id, 0, None, &clip_settings(), || {
            panic!("ASR should not load")
        });
        assert!(
            result
                .unwrap_err()
                .to_string()
                .contains("audio was deleted")
        );
    }

    #[test]
    fn strips_cover_ready_meetings_and_skip_unreadable_transcripts() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("meetings");
        let lib = Library::new(&root);
        let one_speaker = crate::library::tests::transcript(&["spk0"]);
        let ready = lib
            .create("A", Source::Recorded, "wav", None, Status::Ready)
            .unwrap();
        lib.save_transcript(&ready.id, &one_speaker).unwrap();
        fs::write(root.join(&ready.id).join("transcript.json"), "{").unwrap();
        let broken = lib
            .create("B", Source::Recorded, "wav", None, Status::Ready)
            .unwrap();
        fs::write(root.join(&broken.id).join("transcript.json"), "{").unwrap();
        let failed = lib
            .create("C", Source::Recorded, "wav", None, Status::Failed)
            .unwrap();
        lib.save_transcript(&failed.id, &one_speaker).unwrap();

        let got = strips(&lib).unwrap();
        assert_eq!(got.keys().collect::<Vec<_>>(), vec![&ready.id]);
        assert_eq!(
            got[&ready.id],
            library::speaker_strip(&one_speaker, library::STRIP_BUCKETS)
        );
    }

    #[test]
    fn strips_backfill_legacy_meetings_without_overwriting_metadata() {
        let dir = tempfile::tempdir().unwrap();
        let lib = Library::new(dir.path());
        let meta = lib
            .create("Legacy", Source::Recorded, "wav", None, Status::Ready)
            .unwrap();
        let folder = dir.path().join(&meta.id);
        let mut legacy = serde_json::to_value(&meta).unwrap();
        legacy.as_object_mut().unwrap().remove("speaker_strip");
        fs::write(folder.join("meta.json"), legacy.to_string()).unwrap();
        let transcript = library::tests::transcript(&["spk0", "spk1"]);
        fs::write(folder.join("transcript.json"), transcript.to_json()).unwrap();
        assert_eq!(lib.load(&meta.id).unwrap().speaker_strip, None);

        let strip = library::speaker_strip(&transcript, library::STRIP_BUCKETS);
        assert_eq!(strips(&lib).unwrap()[&meta.id], strip);
        assert_eq!(
            lib.load(&meta.id).unwrap(),
            Meta {
                speaker_strip: Some(strip),
                ..meta
            }
        );
    }

    use annotator_core::notes::{LlmEngine, NoteTemplate, NotesLang};

    fn idle_jobs(lib: &Library) -> Jobs {
        Jobs::start(
            lib.clone(),
            lib.root().join("settings.json"),
            Box::new(|| anyhow::bail!("no engines")),
            Arc::new(|_| {}),
        )
    }

    fn make_test_notes(
        lib: &Library,
        id: &str,
        lang: NotesLang,
        llm: &dyn LlmEngine,
        model: &str,
    ) -> anyhow::Result<StoredNotes> {
        let jobs = idle_jobs(lib);
        make_notes(
            lib,
            id,
            lang,
            NoteTemplate::General,
            None,
            NotesProvider {
                llm,
                model,
                redaction_terms: None,
            },
            &jobs.begin_notes(id)?,
        )
    }

    struct EchoLlm;
    impl LlmEngine for EchoLlm {
        fn complete(&self, _system: &str, user: &str) -> annotator_core::Result<String> {
            Ok(serde_json::json!({"summary": user, "decisions": [], "action_items": [], "topics": []}).to_string())
        }
        fn name(&self) -> String {
            "echo".into()
        }
    }

    #[test]
    fn automatic_notes_require_consent_and_never_replace_manual_notes() {
        let dir = tempfile::tempdir().unwrap();
        let lib = Library::new(dir.path());
        let mut meta = lib
            .create("T", Source::Recorded, "wav", None, Status::Ready)
            .unwrap();
        let id = &meta.id;
        let base = ApiBaseUrl::openai();
        let settings = Settings::default();
        let check = |settings: &Settings, provider: &str| {
            Generation::Automatic.check(&lib, id, settings, &base, provider)
        };
        assert!(check(&settings, "OpenAI").is_err());
        meta.consent_confirmed_at = Some(1);
        lib.save(&meta).unwrap();
        assert!(check(&settings, "OpenRouter").is_err());
        assert!(
            check(
                &Settings {
                    automatic_notes: false,
                    ..Settings::default()
                },
                "OpenAI"
            )
            .is_err()
        );
        check(&settings, "OpenAI").unwrap();
        let jobs = idle_jobs(&lib);
        lib.save_transcript(id, &library::tests::transcript(&["spk0"]))
            .unwrap();
        let manual = jobs.save_notes(id, library::tests::sample_notes()).unwrap();
        let _claim = jobs.begin_notes(id).unwrap();
        assert!(check(&settings, "OpenAI").is_err());
        assert_eq!(lib.load_notes(id).unwrap(), Some(manual));
    }

    #[test]
    fn notes_privacy_uses_the_resolved_endpoint_and_persists_the_count() {
        let dir = tempfile::tempdir().unwrap();
        let lib = Library::new(dir.path());
        let meeting = lib
            .create("Privacy", Source::Recorded, "wav", None, Status::Ready)
            .unwrap();
        let mut transcript = library::tests::transcript(&["spk0"]);
        transcript.segments[0].text = "Call 081234567890 about Project Layar.".into();
        lib.save_transcript(&meeting.id, &transcript).unwrap();
        let remote = ApiBaseUrl::default();
        assert!(!should_redact_notes(&Settings::default(), &remote));
        let settings = Settings {
            redact_pii_for_cloud: true,
            redaction_terms: vec!["Project Layar".into()],
            ..Settings::default()
        };
        let jobs = idle_jobs(&lib);
        for (base, expected) in [
            (remote, 3),
            (ApiBaseUrl::parse("http://localhost:11434/v1").unwrap(), 0),
            (ApiBaseUrl::parse("http://[::1]:1234/v1").unwrap(), 0),
            (
                ApiBaseUrl::parse("https://models.internal:8000/v1").unwrap(),
                3,
            ),
        ] {
            let claim = jobs.begin_notes(&meeting.id).unwrap();
            let stored = make_notes(
                &lib,
                &meeting.id,
                NotesLang::En,
                NoteTemplate::General,
                Some("  Project Layar\r\n contact@example.org  "),
                NotesProvider {
                    llm: &EchoLlm,
                    model: "test",
                    redaction_terms: should_redact_notes(&settings, &base)
                        .then_some(settings.redaction_terms.as_slice()),
                },
                &claim,
            )
            .unwrap();
            assert_eq!(stored.redacted_items, expected);
            assert_eq!(
                stored.focus.as_deref(),
                Some("Project Layar contact@example.org")
            );
            assert!(stored.notes.summary.contains(&transcript.segments[0].text));
            assert_eq!(lib.load_notes(&meeting.id).unwrap(), Some(stored.clone()));
            let edited = lib.edit_notes(&meeting.id, stored.notes).unwrap();
            assert_eq!(edited.redacted_items, expected);
            assert_eq!(edited.focus, stored.focus);
        }
    }

    #[test]
    fn notes_use_display_names_and_are_saved() {
        let dir = tempfile::tempdir().unwrap();
        let lib = Library::new(dir.path().join("meetings"));
        let m = lib
            .create("T", Source::Recorded, "wav", None, Status::Ready)
            .unwrap();
        lib.save_transcript(&m.id, &crate::library::tests::transcript(&["spk0", "spk1"]))
            .unwrap();
        lib.rename_speaker(&m.id, "spk0", "Budi").unwrap();

        let jobs = idle_jobs(&lib);
        let stored = make_notes(
            &lib,
            &m.id,
            NotesLang::En,
            NoteTemplate::Standup,
            None,
            NotesProvider {
                llm: &EchoLlm,
                model: "some/model",
                redaction_terms: None,
            },
            &jobs.begin_notes(&m.id).unwrap(),
        )
        .unwrap();
        assert!(
            stored.notes.summary.contains("Budi: text 0"),
            "{}",
            stored.notes.summary
        );
        assert!(
            stored.notes.summary.contains("Speaker 2: text 1"),
            "{}",
            stored.notes.summary
        );
        assert_eq!(stored.notes.lang, NotesLang::En);
        assert_eq!(stored.notes.template, NoteTemplate::Standup);
        assert_eq!(stored.model, "some/model");
        assert!(!stored.edited);
        assert_eq!(lib.load_notes(&m.id).unwrap(), Some(stored));
    }

    #[test]
    fn notes_use_saved_annotations_and_persist_transcript_citations() {
        use library::{AnnotationTag, LiveMarker, SegmentBookmark};

        struct GroundedLlm;
        impl LlmEngine for GroundedLlm {
            fn complete(&self, _: &str, user: &str) -> annotator_core::Result<String> {
                let (_, rest) = user.split_once('\n').unwrap();
                let (annotations, transcript) = rest.split_once("\n\nTranscript:\n").unwrap();
                let value: serde_json::Value = serde_json::from_str(annotations).unwrap();
                assert_eq!(
                    value,
                    serde_json::json!({
                        "scratchpad": "Confirm rollout dates",
                        "live_markers": [{"time": 1.0, "tag": "question", "label": "Who owns rollout?"}],
                        "bookmarks": [{"segment_index": 1, "start": 1.0, "tag": "action", "note": "Send the schedule"}],
                    })
                );
                assert!(transcript.contains("[#1 00:01] Speaker 2: text 1"));
                Ok(r#"{"summary":"Rollout","decisions":["Start the pilot"],"decision_sources":[[0]],
                    "action_items":[{"task":"Send schedule","sources":[1,99]}],
                    "topics":[{"title":"Rollout","sources":[1,0]}]}"#.into())
            }

            fn name(&self) -> String {
                "grounded".into()
            }
        }

        let dir = tempfile::tempdir().unwrap();
        let lib = Library::new(dir.path());
        let m = lib
            .create("T", Source::Recorded, "wav", None, Status::Ready)
            .unwrap();
        lib.save_transcript(&m.id, &library::tests::transcript(&["spk0", "spk1"]))
            .unwrap();
        lib.save_annotations(
            &m.id,
            &MeetingAnnotations {
                scratchpad: "Confirm rollout dates".into(),
                live_markers: vec![LiveMarker {
                    id: "mark".into(),
                    time: 1.0,
                    tag: AnnotationTag::Question,
                    label: "Who owns rollout?".into(),
                    created_at: 1,
                }],
                bookmarks: vec![SegmentBookmark {
                    segment_index: 1,
                    start: 1.0,
                    tag: AnnotationTag::Action,
                    note: "Send the schedule".into(),
                    created_at: 1,
                }],
                ..MeetingAnnotations::default()
            },
        )
        .unwrap();

        let stored = make_test_notes(&lib, &m.id, NotesLang::En, &GroundedLlm, "model").unwrap();
        assert_eq!(
            lib.load_annotations(&m.id).unwrap().scratchpad,
            "Confirm rollout dates"
        );
        assert_eq!(stored.notes.decision_sources, [vec![0]]);
        assert_eq!(stored.notes.action_items[0].sources, [1]);
        assert_eq!(stored.notes.topics[0].sources, [0, 1]);
        assert_eq!(lib.load_notes(&m.id).unwrap(), Some(stored));
    }

    #[test]
    fn notes_errors_read_as_sentences() {
        use annotator_core::Error;
        assert_eq!(
            notes_error(Error::NotesFormat("missing field `summary`".into()).into()),
            "The model returned notes in an unexpected format. Try again."
        );
        assert_eq!(
            notes_error(Error::Notes("the transcript is empty".into()).into()),
            "The transcript is empty."
        );
        assert_eq!(
            notes_error(Error::Refused("HTTP 401".into()).into()),
            "openrouter: HTTP 401"
        );
    }

    #[test]
    fn cancelled_notes_generation_preserves_the_previous_notes() {
        struct Cancels;
        impl LlmEngine for Cancels {
            fn complete(&self, _: &str, _: &str) -> annotator_core::Result<String> {
                panic!("expected cancellable completion");
            }

            fn complete_cancel(
                &self,
                _: &str,
                _: &str,
                cancel: &CancelToken,
            ) -> annotator_core::Result<String> {
                cancel.cancel();
                Ok(r#"{"summary":"late reply"}"#.into())
            }

            fn name(&self) -> String {
                "cancels".into()
            }
        }

        let dir = tempfile::tempdir().unwrap();
        let lib = Library::new(dir.path());
        let m = lib
            .create("T", Source::Recorded, "wav", None, Status::Ready)
            .unwrap();
        lib.save_transcript(&m.id, &library::tests::transcript(&["spk0"]))
            .unwrap();
        let previous = make_test_notes(&lib, &m.id, NotesLang::En, &EchoLlm, "first").unwrap();
        let jobs = idle_jobs(&lib);
        let claim = jobs.begin_notes(&m.id).unwrap();
        let error = make_notes(
            &lib,
            &m.id,
            NotesLang::En,
            NoteTemplate::General,
            None,
            NotesProvider {
                llm: &Cancels,
                model: "second",
                redaction_terms: None,
            },
            &claim,
        )
        .unwrap_err();
        assert!(matches!(
            error.downcast_ref(),
            Some(annotator_core::Error::Cancelled)
        ));
        assert_eq!(lib.load_notes(&m.id).unwrap(), Some(previous));
    }

    #[test]
    fn processing_info_matches_the_configured_engines() {
        use annotator_core::openrouter::ApiBaseUrl;
        use serde_json::json;

        let describe = |asr| serde_json::to_value(ProcessingInfo::for_asr(&asr).unwrap()).unwrap();
        assert_eq!(describe(setup::Asr::Local), json!({"provider": "Local"}));
        assert_eq!(
            describe(setup::Asr::Remote {
                base_url: ApiBaseUrl::openai(),
                api_key: "sk-test".into(),
                model_override: None,
            }),
            json!({"provider": "OpenAI"}),
        );
        assert_eq!(
            describe(setup::Asr::Remote {
                base_url: ApiBaseUrl::default(),
                api_key: "unused-test-key".into(),
                model_override: None,
            }),
            json!({"provider": "OpenRouter"}),
        );
        assert_eq!(
            describe(setup::Asr::Remote {
                base_url: ApiBaseUrl::parse("https://model.internal:8080/private/v1").unwrap(),
                api_key: "unused-test-key".into(),
                model_override: None,
            }),
            json!({"provider": "Self-hosted", "host": "model.internal:8080"}),
        );
        assert!(ProcessingInfo::for_asr(&setup::Asr::Unavailable("invalid URL".into())).is_err());
    }

    #[test]
    fn env_provider_status_reports_presence_without_exposing_secrets() {
        let status = env_provider_status_from(|name| match name {
            OPENAI_API_KEY_ENV => Some(" sk-secret ".into()),
            OPENROUTER_API_KEY_ENV => Some("   ".into()),
            ANNOTATOR_API_KEY_ENV => Some("custom-secret".into()),
            API_BASE_URL_ENV => Some(" http://localhost:11434/v1/ ".into()),
            _ => None,
        });
        assert_eq!(
            status,
            EnvProviderStatus {
                openai_key: true,
                openrouter_key: false,
                custom_key: true,
                custom_base_url: Some("http://localhost:11434/v1".into()),
            }
        );

        let credentialed = env_provider_status_from(|name| match name {
            API_BASE_URL_ENV => Some("https://user:secret@models.internal/v1".into()),
            _ => None,
        });
        assert_eq!(credentialed.custom_base_url, None);
    }

    #[test]
    fn notes_endpoint_supports_settings_providers_custom_models_and_auto_fallback() {
        let defaults = Settings::default();
        let openai_asr = setup::Asr::Remote {
            base_url: ApiBaseUrl::openai(),
            api_key: "sk-test".into(),
            model_override: None,
        };
        assert_eq!(
            resolve_notes_endpoint(&openai_asr, &defaults, |_| None).unwrap(),
            (ApiBaseUrl::openai(), "sk-test".into(), "gpt-6-luna".into())
        );

        let openrouter_asr = setup::Asr::Remote {
            base_url: ApiBaseUrl::default(),
            api_key: "or-test".into(),
            model_override: None,
        };
        assert_eq!(
            resolve_notes_endpoint(&openrouter_asr, &defaults, |_| None).unwrap(),
            (
                ApiBaseUrl::default(),
                "or-test".into(),
                annotator_core::notes::openrouter::NOTES_MODEL.into()
            )
        );
        assert_eq!(
            resolve_notes_endpoint(&openai_asr, &defaults, |name| {
                (name == NOTES_MODEL_ENV).then(|| "gpt-4o-mini".into())
            })
            .unwrap(),
            (ApiBaseUrl::openai(), "sk-test".into(), "gpt-4o-mini".into())
        );
        assert_eq!(
            resolve_notes_endpoint(&setup::Asr::Local, &defaults, |name| {
                (name == OPENAI_API_KEY_ENV).then(|| "sk-notes".into())
            })
            .unwrap(),
            (ApiBaseUrl::openai(), "sk-notes".into(), "gpt-6-luna".into())
        );
        assert_eq!(
            resolve_notes_endpoint(&setup::Asr::Local, &defaults, |name| {
                (name == API_BASE_URL_ENV).then(|| "http://localhost:11434/v1".into())
            })
            .unwrap(),
            (
                ApiBaseUrl::parse("http://localhost:11434/v1").unwrap(),
                String::new(),
                annotator_core::notes::openrouter::NOTES_MODEL.into(),
            )
        );
        assert!(resolve_notes_endpoint(&setup::Asr::Local, &defaults, |_| None).is_err());

        let explicit_openrouter = Settings {
            notes_provider: NotesProviderChoice::Openrouter,
            notes_model: Some("anthropic/claude-sonnet-4".into()),
            openrouter_api_key: Some("or-settings".into()),
            ..Settings::default()
        };
        assert_eq!(
            resolve_notes_endpoint(
                &setup::Asr::Unavailable("asr missing".into()),
                &explicit_openrouter,
                |_| None
            )
            .unwrap(),
            (
                ApiBaseUrl::default(),
                "or-settings".into(),
                "anthropic/claude-sonnet-4".into(),
            )
        );

        let explicit_custom = Settings {
            notes_provider: NotesProviderChoice::Custom,
            notes_model: Some("qwen3:32b".into()),
            custom_base_url: Some("http://localhost:11434/v1".into()),
            custom_api_key: Some("local-token".into()),
            ..Settings::default()
        };
        assert_eq!(
            resolve_notes_endpoint(&openai_asr, &explicit_custom, |_| None).unwrap(),
            (
                ApiBaseUrl::parse("http://localhost:11434/v1").unwrap(),
                "local-token".into(),
                "qwen3:32b".into(),
            )
        );

        let explicit_openai_missing_key = Settings {
            notes_provider: NotesProviderChoice::Openai,
            ..Settings::default()
        };
        assert!(
            resolve_notes_endpoint(&openrouter_asr, &explicit_openai_missing_key, |_| None).is_err()
        );
    }

    #[test]
    fn a_panicking_operation_releases_its_slot() {
        let slot = Arc::new(Mutex::new(None));
        let result = std::panic::catch_unwind(|| {
            let _operation = ActiveOperation::claim(&slot).unwrap();
            assert!(ActiveOperation::claim(&slot).is_none());
            panic!("fixture");
        });
        assert!(result.is_err());
        assert!(ActiveOperation::claim(&slot).is_some());
    }

    #[test]
    fn detail_says_whether_notes_are_being_generated() {
        let dir = tempfile::tempdir().unwrap();
        let lib = Library::new(dir.path().join("meetings"));
        let m = lib
            .create("T", Source::Recorded, "wav", None, Status::Ready)
            .unwrap();
        let jobs = idle_jobs(&lib);
        assert!(
            !detail(&lib, &jobs, &Settings::default(), &m.id)
                .unwrap()
                .notes_busy
        );
        let claim = jobs.begin_notes(&m.id).unwrap();
        assert!(
            detail(&lib, &jobs, &Settings::default(), &m.id)
                .unwrap()
                .notes_busy
        );
        drop(claim);
        assert!(
            !detail(&lib, &jobs, &Settings::default(), &m.id)
                .unwrap()
                .notes_busy
        );
    }

    #[test]
    fn detail_of_an_unreadable_transcript_reports_the_error() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("meetings");
        let lib = Library::new(&root);
        let m = lib
            .create("T", Source::Recorded, "wav", None, Status::Ready)
            .unwrap();
        fs::write(root.join(&m.id).join("transcript.json"), "{").unwrap();

        let d = detail(&lib, &idle_jobs(&lib), &Settings::default(), &m.id).unwrap();
        assert!(d.transcript.is_none());
        assert!(d.transcript_error.unwrap().contains("transcript.json"));
    }

    #[test]
    fn detail_of_a_readable_transcript_has_no_error() {
        let dir = tempfile::tempdir().unwrap();
        let lib = Library::new(dir.path().join("meetings"));
        let m = lib
            .create("T", Source::Recorded, "wav", None, Status::Ready)
            .unwrap();
        lib.save_transcript(&m.id, &crate::library::tests::transcript(&["spk0"]))
            .unwrap();

        let d = detail(&lib, &idle_jobs(&lib), &Settings::default(), &m.id).unwrap();
        assert!(d.transcript.is_some());
        assert!(d.transcript_error.is_none());
    }

    #[test]
    fn exports_leave_out_outdated_notes() {
        let dir = tempfile::tempdir().unwrap();
        let lib = Library::new(dir.path().join("meetings"));
        let m = lib
            .create("T", Source::Recorded, "wav", None, Status::Ready)
            .unwrap();
        let mut stored = StoredNotes {
            notes: crate::library::tests::sample_notes(),
            model: "m".into(),
            created_at: 7,
            edited: false,
            outdated: false,
            redacted_items: 0,
            focus: None,
        };
        lib.save_notes(&m.id, &stored).unwrap();
        assert!(exportable_notes(&lib, &m.id).is_some());

        stored.outdated = true;
        lib.save_notes(&m.id, &stored).unwrap();
        assert!(exportable_notes(&lib, &m.id).is_none());
    }

    #[test]
    fn regenerated_notes_are_current() {
        let dir = tempfile::tempdir().unwrap();
        let lib = Library::new(dir.path().join("meetings"));
        let m = lib
            .create("T", Source::Recorded, "wav", None, Status::Ready)
            .unwrap();
        lib.save_transcript(&m.id, &crate::library::tests::transcript(&["spk0"]))
            .unwrap();
        lib.save_notes(
            &m.id,
            &StoredNotes {
                notes: crate::library::tests::sample_notes(),
                model: "m".into(),
                created_at: 7,
                edited: true,
                outdated: true,
                redacted_items: 0,
                focus: None,
            },
        )
        .unwrap();

        make_test_notes(&lib, &m.id, NotesLang::Id, &EchoLlm, "m").unwrap();
        let loaded = lib.load_notes(&m.id).unwrap().unwrap();
        assert!(!loaded.outdated);
        assert!(!loaded.edited);
    }

    #[test]
    fn notes_need_a_transcript() {
        let dir = tempfile::tempdir().unwrap();
        let lib = Library::new(dir.path().join("meetings"));
        let m = lib
            .create("T", Source::Recorded, "wav", None, Status::Ready)
            .unwrap();
        assert!(make_test_notes(&lib, &m.id, NotesLang::Id, &EchoLlm, "m").is_err());
    }

    #[test]
    fn a_meeting_without_audio_still_opens_and_exports() {
        let dir = tempfile::tempdir().unwrap();
        let lib = Library::new(dir.path().join("meetings"));
        let m = lib
            .create("T", Source::Recorded, "wav", None, Status::Ready)
            .unwrap();
        fs::write(lib.audio_path(&m), "pcm").unwrap();
        let t = crate::library::tests::transcript(&["spk0", "spk1"]);
        lib.save_transcript(&m.id, &t).unwrap();
        let notes = make_test_notes(&lib, &m.id, NotesLang::En, &EchoLlm, "some/model").unwrap();
        let annotations = MeetingAnnotations {
            scratchpad: "Takeaway".into(),
            ..Default::default()
        };
        lib.save_annotations(&m.id, &annotations).unwrap();
        let meta = lib.delete_audio(&m.id).unwrap();

        let d = detail(&lib, &idle_jobs(&lib), &Settings::default(), &m.id).unwrap();
        assert_eq!(d.meta, MeetingView::from(meta.clone()));
        assert_eq!(d.transcript, Some(t.clone()));
        assert_eq!(d.transcript_error, None);
        assert_eq!(d.notes, Some(notes.clone()));
        assert_eq!(d.annotations, annotations);

        for (format, name) in [
            (Format::Markdown, "out.md"),
            (Format::Json, "out.json"),
            (Format::Docx, "out.docx"),
        ] {
            let path = dir.path().join(name);
            export::export(
                &meta,
                t.clone(),
                Some(&notes.notes),
                &d.annotations,
                format,
                &path,
            )
            .unwrap();
            assert!(fs::metadata(&path).unwrap().len() > 0, "{name}");
        }
    }

    #[test]
    fn imported_subtitles_are_ready_to_review_without_audio() {
        let dir = tempfile::tempdir().unwrap();
        let lib = Library::new(dir.path().join("meetings"));
        let path = dir.path().join("Pilot review.SRT");
        fs::write(&path, "1\n00:00:00,000 --> 00:00:03,125\nRina: Launch checklist\n\n2\n00:00:04,000 --> 00:00:06,000\nRafi: Agreed").unwrap();
        let meta = import_subtitle_file(&lib, &path).unwrap();
        let id = &meta.id;
        assert_eq!(lib.list().unwrap(), std::slice::from_ref(&meta));
        assert_eq!(meta.title, "Pilot review");
        assert_eq!(meta.original_name.as_deref(), Some("Pilot review.SRT"));
        assert_eq!(meta.status, Status::Ready);
        assert_eq!(meta.source, Source::Imported);
        assert_eq!(meta.duration_s, 6.0);
        assert!(meta.speaker_strip.as_ref().unwrap().contains(&Some(1)));
        assert_eq!(meta.audio_deleted_at, None);
        assert!(meta.audio_file.is_empty());
        assert!(!meta.can_transcribe());
        let mut files: Vec<_> = fs::read_dir(lib.root().join(id))
            .unwrap()
            .map(|entry| entry.unwrap().file_name())
            .collect();
        files.sort();
        assert_eq!(files, ["meta.json", "transcript.json"]);
        let jobs = idle_jobs(&lib);
        let settings = Settings {
            retention: Retention::Days7,
            retention_notice_answered: true,
            ..Settings::default()
        };
        let detail = detail(&lib, &jobs, &settings, id).unwrap();
        assert_eq!(detail.audio_path, "");
        assert_eq!(detail.audio_deletion_at, None);
        assert_eq!(detail.speakers[0].name, "Rina");
        let now = meta.created_at + 100 * 86_400;
        assert!(lib.audio_due_counts(now).values().all(|&count| count == 0));
        assert!(lib.delete_due_audio(&settings, now).is_empty());
        let mut notes = make_test_notes(&lib, id, NotesLang::En, &EchoLlm, "test").unwrap();
        notes
            .notes
            .action_items
            .push(annotator_core::notes::ActionItem {
                task: "Send checklist".into(),
                assignee: Some("Rina".into()),
                due: None,
                sources: vec![0],
            });
        lib.save_notes(id, &notes).unwrap();
        let annotation = lib
            .toggle_meeting_action(id, r#"["Send checklist",0]"#.into())
            .unwrap();
        assert!(
            inbox::list_action_items(&lib)
                .unwrap()
                .iter()
                .any(|item| item.task == "Send checklist"
                    && item.completed
                    && item.segment_index == Some(0))
        );
        assert!(
            search::search(&lib, "Rina launch", None)
                .unwrap()
                .iter()
                .any(|hit| hit.segment_index == Some(0) && hit.meeting_id == *id)
        );
        let transcript = detail.transcript.unwrap();
        for format in [Format::Markdown, Format::Json, Format::Docx, Format::Html] {
            let path = dir.path().join(format!("{format:?}"));
            export::export(
                &meta,
                transcript.clone(),
                Some(&notes.notes),
                &annotation,
                format,
                &path,
            )
            .unwrap();
            assert!(fs::metadata(path).unwrap().len() > 0);
        }
        for error in [
            jobs.enqueue(id, None).unwrap_err(),
            lib.delete_audio(id).unwrap_err(),
            retranscribe_clip(&lib, id, 0, None, &settings, || {
                panic!("ASR must stay unloaded")
            })
            .unwrap_err(),
        ] {
            assert_eq!(error.to_string(), library::NO_IMPORTED_AUDIO);
        }
        lib.split_segment(id, 0, 6).unwrap();
        lib.merge_segment(id, 0).unwrap();
        let renamed = lib.rename_speaker(id, "SPEAKER_01", "Bagas").unwrap();
        lib.edit_transcript(id, |t| {
            library::move_segment(t, 0, Some("SPEAKER_01"), &renamed.speaker_names)?;
            library::set_text(t, 0, "Review the launch checklist")
        })
        .unwrap();
        let persisted = Library::new(lib.root());
        let t = persisted.load_transcript(id).unwrap().unwrap();
        assert_eq!(t.segments[0].text, "Review the launch checklist");
        assert_eq!(
            library::speakers(&persisted.load(id).unwrap(), &t)[0].name,
            "Bagas"
        );
    }

    #[test]
    fn unsupported_invalid_or_oversized_subtitles_do_not_publish_a_meeting() {
        let dir = tempfile::tempdir().unwrap();
        let lib = Library::new(dir.path().join("meetings"));
        for (name, input, error) in [
            ("captions.csv", b"caption".as_slice(), "Choose a WebVTT"),
            (
                "captions.vtt",
                b"not WebVTT".as_slice(),
                "Expected a WEBVTT",
            ),
            ("captions.srt", b"".as_slice(), "No readable subtitle cues"),
            ("invalid.srt", &[0xf0, 0x28, 0x8c, 0x28], "must be UTF-8"),
        ] {
            let path = dir.path().join(name);
            fs::write(&path, input).unwrap();
            assert!(
                import_subtitle_file(&lib, &path)
                    .unwrap_err()
                    .to_string()
                    .contains(error)
            );
        }
        let path = dir.path().join("oversize.vtt");
        fs::File::create(&path)
            .unwrap()
            .set_len(16 * 1024 * 1024 + 1)
            .unwrap();
        assert!(
            import_subtitle_file(&lib, &path)
                .unwrap_err()
                .to_string()
                .contains("exceeds 16 MiB")
        );
        assert!(!lib.root().exists());
    }

    #[test]
    fn detail_says_when_the_audio_will_be_deleted() {
        let dir = tempfile::tempdir().unwrap();
        let lib = Library::new(dir.path().join("meetings"));
        let jobs = idle_jobs(&lib);
        let m = lib
            .create("T", Source::Recorded, "wav", None, Status::Ready)
            .unwrap();
        let answered = |retention| Settings {
            retention,
            retention_notice_answered: true,
            ..Settings::default()
        };
        let at = |settings: &Settings| {
            detail(&lib, &jobs, settings, &m.id)
                .unwrap()
                .audio_deletion_at
        };

        assert_eq!(at(&answered(Retention::Days30)), None);
        lib.save_transcript(&m.id, &crate::library::tests::transcript(&["spk0"]))
            .unwrap();
        assert_eq!(
            at(&answered(Retention::Days30)),
            Some(m.created_at + 30 * 86_400)
        );
        assert_eq!(at(&answered(Retention::Never)), None);
        assert_eq!(at(&Settings::default()), None);
        lib.delete_audio(&m.id).unwrap();
        assert_eq!(at(&answered(Retention::Days30)), None);
    }

    #[test]
    fn export_authorization_consumes_paths_enforces_extensions_and_blocks_app_data() {
        let dir = tempfile::tempdir().unwrap();
        let app_data = dir.path().join("meeting-annotator");
        let library_root = app_data.join("meetings");
        fs::create_dir_all(&library_root).unwrap();
        let outside = dir.path().join("exports");
        fs::create_dir_all(&outside).unwrap();
        let authorized = Mutex::new(AuthorizedPaths::default());

        let md_path = outside.join("notes.MD");
        assert!(take_authorized_export(&authorized, &library_root, &md_path, "md").is_err());

        for blocked in [
            app_data.join("settings.json"),
            library_root.join("out.md"),
            outside.join("../meeting-annotator/out.md"),
        ] {
            assert!(authorize_export_path(&authorized, &library_root, blocked).is_err());
        }

        let granted = authorize_export_path(&authorized, &library_root, md_path.clone()).unwrap();
        assert_eq!(Path::new(&granted), md_path);
        take_authorized_export(
            &authorized,
            &library_root,
            &md_path,
            Format::Markdown.extension(),
        )
        .unwrap();
        assert!(take_authorized_export(&authorized, &library_root, &md_path, "md").is_err());

        for (name, expected, wrong) in [
            ("out.json", Format::Json.extension(), "md"),
            ("out.docx", Format::Docx.extension(), "json"),
            ("out.html", Format::Html.extension(), "md"),
            ("clip.wav", "wav", "ics"),
            ("actions.ics", "ics", "wav"),
        ] {
            let path = outside.join(name);
            authorize_export_path(&authorized, &library_root, path.clone()).unwrap();
            assert!(take_authorized_export(&authorized, &library_root, &path, wrong).is_err());
            authorize_export_path(&authorized, &library_root, path.clone()).unwrap();
            take_authorized_export(&authorized, &library_root, &path, expected).unwrap();
        }
    }

    #[test]
    fn import_authorization_is_bounded_single_use_and_rejects_unauthorized_paths() {
        let dir = tempfile::tempdir().unwrap();
        let authorized = Mutex::new(AuthorizedPaths::default());
        let first = dir.path().join("first.wav");
        fs::write(&first, b"wav").unwrap();
        assert!(take_authorized_import(&authorized, &first).is_err());

        authorize_import_path(&authorized, first.clone()).unwrap();
        take_authorized_import(&authorized, &first).unwrap();
        assert!(take_authorized_import(&authorized, &first).is_err());

        for i in 0..=MAX_AUTHORIZED_PATHS {
            let path = dir.path().join(format!("file-{i}.wav"));
            authorize_import_path(&authorized, path).unwrap();
        }
        assert!(take_authorized_import(&authorized, &dir.path().join("file-0.wav")).is_err());
        take_authorized_import(
            &authorized,
            &dir.path().join(format!("file-{MAX_AUTHORIZED_PATHS}.wav")),
        )
        .unwrap();

        #[cfg(unix)]
        {
            use std::ffi::OsStr;
            use std::os::unix::ffi::OsStrExt;
            let invalid = PathBuf::from(OsStr::from_bytes(b"/tmp/bad-\xff.wav"));
            assert!(authorize_import_path(&authorized, invalid).is_err());
        }
    }

    #[test]
    fn import_audio_rejects_unsupported_extensions_directories_and_oversized_files() {
        let dir = tempfile::tempdir().unwrap();
        let lib = Library::new(dir.path().join("meetings"));
        let jobs = idle_jobs(&lib);

        for name in ["clip.opus", "clip.webm", "noext"] {
            let path = dir.path().join(name);
            fs::write(&path, b"data").unwrap();
            assert!(import_audio_file(&lib, &jobs, &path).is_err(), "{name}");
        }

        let subdir = dir.path().join("folder.wav");
        fs::create_dir(&subdir).unwrap();
        assert!(import_audio_file(&lib, &jobs, &subdir).is_err());

        let huge = dir.path().join("huge.wav");
        fs::File::create(&huge)
            .unwrap()
            .set_len(MAX_AUDIO_IMPORT_BYTES + 1)
            .unwrap();
        assert!(
            import_audio_file(&lib, &jobs, &huge)
                .unwrap_err()
                .to_string()
                .contains("4 GiB")
        );
        assert!(lib.list().unwrap().is_empty());

        let valid = dir.path().join("meeting.wav");
        sample_wav(&valid, 0.25, 1);
        let meta = import_audio_file(&lib, &jobs, &valid).unwrap();
        assert_eq!(meta.title, "meeting");
        assert!(lib.audio_path(&meta).is_file());
    }

    #[test]
    fn starting_recording_guard_releases_slot_on_drop_and_panic() {
        let slot = Arc::new(Mutex::new(RecordingSlot::Idle));
        let claim = StartingRecording::claim(&slot).unwrap();
        assert!(StartingRecording::claim(&slot).is_err());
        assert!(lock(&slot).take_active().is_none());
        assert!(!lock(&slot).is_idle());
        drop(claim);
        assert!(lock(&slot).is_idle());

        let panicked = std::panic::catch_unwind(|| {
            let _claim = StartingRecording::claim(&slot).unwrap();
            panic!("device open failed");
        });
        assert!(panicked.is_err());
        assert!(lock(&slot).is_idle());
        assert!(StartingRecording::claim(&slot).is_ok());
    }

    #[test]
    fn load_meeting_annotations_returns_stored_or_default_and_rejects_missing_meeting() {
        let dir = tempfile::tempdir().unwrap();
        let lib = Library::new(dir.path().join("meetings"));
        let meta = lib.create_recording("Standup", false, true).unwrap();

        assert_eq!(
            load_meeting_annotations(&lib, &meta.id).unwrap(),
            MeetingAnnotations::default()
        );
        let annotations = MeetingAnnotations {
            scratchpad: "Check rollout".into(),
            ..Default::default()
        };
        let jobs = idle_jobs(&lib);
        jobs.save_annotations(&meta.id, &annotations).unwrap();
        assert_eq!(
            load_meeting_annotations(&lib, &meta.id).unwrap(),
            annotations
        );

        lib.delete(&meta.id).unwrap();
        assert!(load_meeting_annotations(&lib, &meta.id).is_err());
        assert!(load_meeting_annotations(&lib, "../bad").is_err());
    }

    #[test]
    fn detail_from_edit_matches_full_detail_for_all_segment_edits() {
        let dir = tempfile::tempdir().unwrap();
        let lib = Library::new(dir.path().join("meetings"));
        let jobs = idle_jobs(&lib);
        let settings = Settings {
            retention: Retention::Days7,
            retention_notice_answered: true,
            ..Settings::default()
        };
        let meta = lib
            .create("Edit check", Source::Recorded, "wav", None, Status::Ready)
            .unwrap();
        let mut t = library::tests::transcript(&["spk0", "spk1", "spk0"]);
        t.segments[0].text = "Alpha Beta".into();
        lib.save_transcript(&meta.id, &t).unwrap();
        lib.edit_notes(&meta.id, library::tests::sample_notes())
            .unwrap();
        lib.save_annotations(
            &meta.id,
            &MeetingAnnotations {
                scratchpad: "Notes".into(),
                ..Default::default()
            },
        )
        .unwrap();

        let assert_same = |built: MeetingDetail| {
            let full = detail(&lib, &jobs, &settings, &meta.id).unwrap();
            assert_eq!(
                serde_json::to_value(&built).unwrap(),
                serde_json::to_value(&full).unwrap()
            );
        };

        let renamed = jobs.rename_speaker(&meta.id, "spk0", "Rina").unwrap();
        assert_same(detail_with_meta(&lib, &jobs, &settings, renamed));

        let moved = lib
            .move_transcript_segment_detail(&meta.id, 1, Some("spk0"))
            .unwrap();
        assert_same(detail_from_edit(&lib, &jobs, &settings, moved));

        let edited = lib
            .edit_transcript_detail(&meta.id, |t| library::set_text(t, 2, "Gamma"))
            .unwrap();
        assert_same(detail_from_edit(&lib, &jobs, &settings, edited));

        let split = lib.split_segment_detail(&meta.id, 0, 5).unwrap();
        assert_same(detail_from_edit(&lib, &jobs, &settings, split));

        let merged = lib.merge_segment_detail(&meta.id, 0).unwrap();
        assert_same(detail_from_edit(&lib, &jobs, &settings, merged));
    }
}
