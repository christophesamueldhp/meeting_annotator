use std::cell::RefCell;
use std::collections::{BTreeMap, HashMap};
use std::fs;
use std::io::Read;
use std::path::Path;
use std::sync::atomic::AtomicBool;
use std::sync::mpsc;
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{SystemTime, UNIX_EPOCH};

use annotator_core::asr::AsrEngine;
use annotator_core::models::ModelStore;
use annotator_core::notes::openrouter::{
    NOTES_MODEL, NOTES_MODELS, NOTES_REASONING, OpenRouterLlm,
};
use annotator_core::notes::{self, LlmEngine, NoteTemplate, Notes, NotesLang};
use annotator_core::openrouter::ApiBaseUrl;
use annotator_core::pipeline::{CancelToken, OWNER_LABEL};
use annotator_core::qa::{QaAnswer, answer_question};
use annotator_core::subtitles::{self, SubtitleFormat};
use annotator_core::transcript::Transcript;
use annotator_core::turns::{ClipConfig, clips_for_span};
use annotator_core::{audio, filters};
use anyhow::{Context, ensure};
use serde::{Deserialize, Serialize};
use tauri::{
    AppHandle, Emitter, LogicalSize, Manager, PhysicalPosition, PhysicalSize, State, WebviewWindow,
};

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
pub use crate::secrets::ApiKeySource;
use crate::secrets::{SecretStore, key_with_fallback, stored_key};
use crate::session::{Capture, RecordingPause, Session};
use crate::settings::{Retention, Settings, nonblank};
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

pub struct AppState {
    pub library: Library,
    pub store: ModelStore,
    pub asr: Arc<Mutex<setup::Asr>>,
    pub(crate) secrets: Arc<dyn SecretStore>,
    pub jobs: Jobs,
    pub recording: Mutex<Option<Session>>,
    pub downloading: Mutex<Option<CancelToken>>,
    pub asking: Mutex<Option<CancelToken>>,
    pub(crate) hud_restore: Mutex<Option<SavedWindowBounds>>,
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
struct Level {
    track: Track,
    rms: f32,
}

#[derive(Clone, Serialize)]
struct RecordingError {
    id: String,
    problem: Problem,
}

type Res<T> = Result<T, String>;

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
    meta: MeetingView,
    device: String,
    system_device: Option<String>,
    live: bool,
    elapsed_s: f64,
}

pub fn detail(
    lib: &Library,
    jobs: &Jobs,
    settings: &Settings,
    id: &str,
) -> anyhow::Result<MeetingDetail> {
    let meta = lib.load(id)?;
    let (transcript, transcript_error) = match lib.load_transcript(id) {
        Ok(t) => (t, None),
        Err(e) => (None, Some(err(e))),
    };
    let speakers = transcript
        .as_ref()
        .map(|t| library::speakers(&meta, t))
        .unwrap_or_default();
    let audio_path = if meta.audio_file.is_empty() {
        String::new()
    } else {
        lib.playback_path(&meta).to_string_lossy().into_owned()
    };
    let notes = readable_notes(lib, id);
    let audio_deletion_at = (settings.retention_notice_answered && transcript.is_some())
        .then(|| library::audio_due_at(&meta, settings.retention))
        .flatten();
    Ok(MeetingDetail {
        meta: meta.into(),
        transcript,
        transcript_error,
        speakers,
        audio_path,
        notes,
        notes_busy: jobs.notes_busy(id),
        annotations: readable_annotations(lib, id),
        audio_deletion_at,
    })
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
        .as_ref()
        .is_some_and(|s| s.id() == id)
}

#[tauri::command]
pub fn setup_status(state: State<AppState>) -> Vec<MissingModel> {
    setup::missing(&state.store, &lock(&state.asr))
}

#[tauri::command]
pub fn download_models(app: AppHandle, state: State<AppState>) {
    let mut downloading = lock(&state.downloading);
    if downloading.is_some() {
        return;
    }
    let cancel = CancelToken::default();
    *downloading = Some(cancel.clone());
    let asr = lock(&state.asr).clone();
    thread::spawn(move || {
        let result = ModelStore::new(ModelStore::default_dir())
            .map_err(anyhow::Error::from)
            .and_then(|store| {
                setup::download_missing(&store, &asr, &cancel, &|p| {
                    let _ = app.emit(SETUP_PROGRESS, p);
                })
            });
        let state = app.state::<AppState>();
        let mut downloading = lock(&state.downloading);
        *downloading = None;
        let _ = match (cancel.is_cancelled(), result) {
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
    Local {
        api_key_stored: bool,
        api_key_source: ApiKeySource,
    },
    OpenRouter {
        api_key_stored: bool,
        api_key_source: ApiKeySource,
    },
    #[serde(rename = "Self-hosted")]
    SelfHosted {
        host: String,
        api_key_stored: bool,
        api_key_source: ApiKeySource,
    },
}

#[tauri::command]
pub fn processing_info(state: State<AppState>) -> Res<ProcessingInfo> {
    ProcessingInfo::for_asr(&lock(&state.asr))
}

impl ProcessingInfo {
    fn for_asr(asr: &setup::Asr) -> Res<Self> {
        match asr {
            setup::Asr::Local => Ok(Self::Local {
                api_key_stored: false,
                api_key_source: ApiKeySource::None,
            }),
            setup::Asr::Remote {
                base_url,
                key_source,
                ..
            } => {
                let api_key_stored = *key_source == ApiKeySource::Keychain;
                let api_key_source = *key_source;
                if base_url.is_openrouter() {
                    Ok(Self::OpenRouter {
                        api_key_stored,
                        api_key_source,
                    })
                } else {
                    Ok(Self::SelfHosted {
                        host: base_url.host(),
                        api_key_stored,
                        api_key_source,
                    })
                }
            }
            setup::Asr::Unavailable(error) => Err(error.clone()),
        }
    }
}

#[derive(Serialize)]
pub struct MeetingList {
    meetings: Vec<MeetingView>,
    annotation_counts: HashMap<String, usize>,
}

#[tauri::command(async)]
pub fn list_meetings(state: State<'_, AppState>) -> Res<MeetingList> {
    let mut annotation_counts = HashMap::new();
    let meetings = state.library.list().map_err(err)?;
    for meta in &meetings {
        let annotations = readable_annotations(&state.library, &meta.id);
        if !annotations.is_empty() {
            annotation_counts.insert(meta.id.clone(), annotations.mark_count());
        }
    }
    Ok(MeetingList {
        meetings: meetings.into_iter().map(Into::into).collect(),
        annotation_counts,
    })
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
pub fn get_meeting(state: State<AppState>, id: String) -> Res<MeetingDetail> {
    detail(&state.library, &state.jobs, &current_settings(), &id).map_err(err)
}

#[tauri::command(async)]
pub fn meeting_strips(state: State<'_, AppState>) -> Res<HashMap<String, Vec<Option<u8>>>> {
    strips(&state.library).map_err(err)
}

fn start_track(
    app: &AppHandle,
    input: RecordingTrack<'_>,
    clock: Arc<recorder::ActiveClock>,
    sender: Option<mpsc::SyncSender<recorder::DraftAudio>>,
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
pub fn start_recording(
    app: AppHandle,
    state: State<AppState>,
    title: String,
    mode: Mode,
    consent_confirmed: Option<bool>,
) -> Result<RecordingStarted, Problem> {
    let problem = |e: anyhow::Error| Problem::from_message(&err(e));
    let consent_confirmed = consent_confirmed.unwrap_or_default();
    if !consent_confirmed {
        return Err(Problem::from_message(
            "Confirm participant consent before recording.",
        ));
    }
    let mut recording = lock(&state.recording);
    if recording.is_some() {
        return Err(problem(anyhow::anyhow!("A recording is already running.")));
    }
    let (settings, asr) = {
        let asr = lock(&state.asr);
        (current_settings(), asr.clone())
    };
    if let setup::Asr::Unavailable(error) = &asr {
        return Err(Problem::from_message(error));
    }
    let live = live::Config::for_recording(&asr, &state.store, &settings);
    let receivers = RefCell::new(Vec::new());
    let open = |id: &str, track, path: &Path, clock, system_sound, _: &CancelToken| {
        let sender = live.as_ref().map(|_| {
            let (tx, rx) = mpsc::sync_channel(32);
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
                    live::spawn(track, config.clone(), audio, cancel.clone(), move |msg| {
                        let state = app.state::<AppState>();
                        let recording = lock(&state.recording);
                        if !recording.as_ref().is_some_and(|session| session.id() == id) {
                            return;
                        }
                        let _ = match msg {
                            LiveMsg::Line(line) => app.emit(LIVE_DRAFT, line),
                            LiveMsg::Error(e) => app.emit(LIVE_DRAFT_ERROR, e),
                        };
                    })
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
    *recording = Some(session);
    set_title(&app, RECORDING_TITLE);
    emit_updated(&app, &meta);
    Ok(result)
}

fn set_recording_pause(
    session: Option<&Session>,
    paused: bool,
    title: impl FnOnce(&str),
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
    set_recording_pause(lock(&state.recording).as_ref(), true, |title| {
        set_title(&app, title)
    })
}

#[tauri::command]
pub fn resume_recording(app: AppHandle, state: State<AppState>) -> Res<RecordingPause> {
    set_recording_pause(lock(&state.recording).as_ref(), false, |title| {
        set_title(&app, title)
    })
}

fn change_mini_hud(app: &AppHandle, state: &AppState, enabled: bool) -> anyhow::Result<bool> {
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

    ensure!(lock(&state.recording).is_some(), "No recording is running.");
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
    let Some(session) = lock(&state.recording).take() else {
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
    let session = lock(&state.recording).take();
    match session {
        Some(session) => session.save_on_exit(&state.library),
        None => Ok(()),
    }
}

/// `async` so joining the writers and scanning a silent track run off the main thread.
#[tauri::command(async)]
pub fn stop_recording(
    app: AppHandle,
    state: State<'_, AppState>,
    num_speakers: Option<usize>,
) -> Res<Option<MeetingView>> {
    let stopped = stop(&app, &state, num_speakers);
    let handle = app.clone();
    if app
        .run_on_main_thread(move || {
            let state = handle.state::<AppState>();
            if lock(&state.recording).is_none() && change_mini_hud(&handle, &state, false).is_err()
            {
                log::warn("could not restore the main window after recording");
            }
        })
        .is_err()
    {
        log::warn("could not schedule restoring the main window");
    }
    stopped.map(|meta| meta.map(Into::into)).map_err(err)
}

#[tauri::command(async)]
pub fn import_audio(state: State<'_, AppState>, path: String) -> Res<MeetingView> {
    let src = Path::new(&path);
    let ext = src
        .extension()
        .map(|e| e.to_string_lossy().to_lowercase())
        .ok_or("The file has no extension, so its format is unknown.")?;
    let title = src
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default();
    let name = src.file_name().map(|s| s.to_string_lossy().into_owned());
    let lib = &state.library;
    let meta = lib
        .create(&title, Source::Imported, &ext, name, Status::Queued)
        .map_err(err)?;
    if let Err(e) = fs::copy(src, lib.audio_path(&meta)) {
        let _ = lib.delete(&meta.id);
        return Err(format!("Could not copy {path}: {e}"));
    }
    let queued = state.jobs.enqueue(&meta.id, None).map_err(err)?;
    Ok(queued.into())
}

#[tauri::command]
pub fn transcribe(
    state: State<AppState>,
    id: String,
    num_speakers: Option<usize>,
) -> Res<MeetingView> {
    if is_recording(&state, &id) {
        return Err("Stop the recording first.".into());
    }
    let meta = state.library.load(&id).map_err(err)?;
    if meta.audio_file.is_empty() {
        return Err(library::NO_IMPORTED_AUDIO.into());
    }
    let queued = state.jobs.enqueue(&id, num_speakers).map_err(err)?;
    Ok(queued.into())
}

#[tauri::command(async)]
pub fn import_transcript(
    app: AppHandle,
    state: State<'_, AppState>,
    path: String,
) -> Res<MeetingView> {
    let meta = import_subtitle_file(&state.library, Path::new(&path)).map_err(err)?;
    emit_updated(&app, &meta);
    Ok(meta.into())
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
pub fn cancel_job(state: State<AppState>, id: String) -> Res<()> {
    state.jobs.cancel(&id).map_err(err)
}

#[tauri::command]
pub fn rename_meeting(state: State<AppState>, id: String, title: String) -> Res<MeetingView> {
    let title = title.trim();
    if title.is_empty() {
        return Err("The title can't be empty.".into());
    }
    let renamed = state.library.rename(&id, title).map_err(err)?;
    Ok(renamed.into())
}

#[tauri::command]
pub fn set_meeting_tags(
    app: AppHandle,
    state: State<AppState>,
    id: String,
    tags: Vec<String>,
) -> Res<MeetingView> {
    let meta = state.library.set_tags(&id, &tags).map_err(err)?;
    emit_updated(&app, &meta);
    Ok(meta.into())
}

#[tauri::command]
pub fn rename_speaker(
    app: AppHandle,
    state: State<AppState>,
    id: String,
    label: String,
    name: String,
) -> Res<MeetingDetail> {
    let meta = state
        .library
        .rename_speaker(&id, &label, &name)
        .map_err(err)?;
    emit_updated(&app, &meta);
    detail(&state.library, &state.jobs, &current_settings(), &id).map_err(err)
}

#[tauri::command]
pub fn move_segment(
    app: AppHandle,
    state: State<AppState>,
    id: String,
    index: usize,
    label: Option<String>,
) -> Res<MeetingDetail> {
    let meta = state.library.load(&id).map_err(err)?;
    state
        .library
        .edit_transcript(&id, |t| {
            library::move_segment(t, index, label.as_deref(), &meta.speaker_names)
        })
        .map_err(err)?;
    let updated = detail(&state.library, &state.jobs, &current_settings(), &id).map_err(err)?;
    let _ = app.emit(MEETING_UPDATED, &updated.meta);
    Ok(updated)
}

#[tauri::command]
pub fn edit_segment_text(
    state: State<AppState>,
    id: String,
    index: usize,
    text: String,
    restore_failed: Option<bool>,
) -> Res<MeetingDetail> {
    state
        .library
        .edit_transcript(&id, |t| {
            library::set_text(t, index, &text)?;
            t.segments[index].failed = restore_failed.unwrap_or(false);
            Ok(())
        })
        .map_err(err)?;
    detail(&state.library, &state.jobs, &current_settings(), &id).map_err(err)
}

#[tauri::command]
pub fn split_segment(
    app: AppHandle,
    state: State<AppState>,
    id: String,
    index: usize,
    split_at: usize,
) -> Res<MeetingDetail> {
    let _claim = state.jobs.begin_transcript_edit(&id).map_err(err)?;
    state
        .library
        .split_segment(&id, index, split_at)
        .map_err(err)?;
    let updated = detail(&state.library, &state.jobs, &current_settings(), &id).map_err(err)?;
    let _ = app.emit(MEETING_UPDATED, &updated.meta);
    Ok(updated)
}

#[tauri::command]
pub fn merge_segment(
    app: AppHandle,
    state: State<AppState>,
    id: String,
    index: usize,
) -> Res<MeetingDetail> {
    let _claim = state.jobs.begin_transcript_edit(&id).map_err(err)?;
    state.library.merge_segment(&id, index).map_err(err)?;
    let updated = detail(&state.library, &state.jobs, &current_settings(), &id).map_err(err)?;
    let _ = app.emit(MEETING_UPDATED, &updated.meta);
    Ok(updated)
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
    if state.library.load(&id).map_err(err)?.audio_file.is_empty() {
        return Err(library::NO_IMPORTED_AUDIO.into());
    }
    let claim = state.jobs.begin_transcript_edit(&id).map_err(err)?;
    let library = state.library.clone();
    let asr = lock(&state.asr).clone();
    let settings = current_settings();
    let (clip_id, clip_settings) = (id.clone(), settings.clone());
    tauri::async_runtime::spawn_blocking(move || {
        let _claim = claim;
        retranscribe_clip(
            &library,
            &clip_id,
            index,
            hint.as_deref(),
            &clip_settings,
            || {
                let store = ModelStore::new(ModelStore::default_dir())?;
                let (engine, _) = setup::load_asr(&store, &asr)?;
                Ok(engine)
            },
        )
    })
    .await
    .map_err(|e| e.to_string())?
    .map_err(err)?;
    detail(&state.library, &state.jobs, &settings, &id).map_err(err)
}

fn retranscribe_clip(
    library: &Library,
    id: &str,
    index: usize,
    hint: Option<&str>,
    settings: &Settings,
    load_asr: impl FnOnce() -> anyhow::Result<Box<dyn AsrEngine>>,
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
    let pcm = audio::load_16k(&path).context("Could not open the clip audio")?;
    let clips = clips_for_span(
        segment.start,
        segment.end,
        audio::seconds(pcm.len()),
        &ClipConfig::default(),
    );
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
        let samples = audio::slice(&pcm, clip.start, clip.end);
        let text = asr.transcribe(samples, &options, &cancel)?;
        if !filters::is_hallucination(&text) {
            parts.push(text.trim().to_owned());
        }
    }
    ensure!(
        !parts.is_empty(),
        "No speech was transcribed. Try again with a hint."
    );
    library.save_retried_segment(id, &transcript, index, &parts.join(" "))
}

#[tauri::command]
pub fn delete_meeting(state: State<AppState>, id: String) -> Res<()> {
    if is_recording(&state, &id) {
        return Err("Stop the recording first.".into());
    }
    if state.jobs.is_busy(&id) {
        return Err("Cancel the transcription first.".into());
    }
    state.library.delete(&id).map_err(err)
}

#[tauri::command]
pub fn delete_audio(state: State<AppState>, id: String) -> Res<MeetingView> {
    let meta = state.library.delete_audio(&id).map_err(err)?;
    Ok(meta.into())
}

fn current_settings() -> Settings {
    Settings::load(&Settings::default_path())
}

#[tauri::command]
pub fn get_settings() -> Settings {
    current_settings()
}

/// Changes only the retention period; the next daily deletion run uses it.
#[tauri::command]
pub fn set_retention(retention: Retention) -> Res<Settings> {
    Settings::update(&Settings::default_path(), |settings| {
        settings.retention = retention;
    })
    .map_err(err)
}

impl AppState {
    fn replace_asr(&self, current: &mut setup::Asr, next: setup::Asr) {
        if *current != next {
            *current = next;
            self.jobs.reload_engines();
        }
    }

    fn save_preferences(&self, path: &Path, settings: Settings) -> Res<Settings> {
        let mut asr = lock(&self.asr);
        let settings = settings.save_preferences(path).map_err(err)?;
        self.replace_asr(
            &mut asr,
            setup::Asr::from_env(&settings, self.secrets.as_ref()),
        );
        Ok(settings)
    }

    fn update_key(&self, path: &Path, key: Option<&str>) -> Res<()> {
        let mut asr = lock(&self.asr);
        let next = setup::Asr::update_key(&Settings::load(path), self.secrets.as_ref(), key)
            .map_err(err)?;
        self.replace_asr(&mut asr, next);
        Ok(())
    }
}

#[tauri::command(async)]
pub fn save_settings(state: State<AppState>, settings: Settings) -> Res<Settings> {
    state.save_preferences(&Settings::default_path(), settings)
}

#[tauri::command(async)]
pub fn set_api_key(state: State<AppState>, key: String) -> Res<()> {
    state.update_key(&Settings::default_path(), Some(&key))
}

#[tauri::command(async)]
pub fn clear_api_key(state: State<AppState>) -> Res<()> {
    state.update_key(&Settings::default_path(), None)
}

#[tauri::command(async)]
pub fn list_audio_devices() -> Res<AudioDevices> {
    recorder::list_audio_devices().map_err(err)
}

fn notes_key(base_url: &ApiBaseUrl, secrets: &dyn SecretStore) -> anyhow::Result<String> {
    let (key, _) = key_with_fallback(base_url, stored_key(base_url, secrets), |name| {
        std::env::var(name).ok()
    });
    ensure!(
        !base_url.is_openrouter() || !key.is_empty(),
        "Set an OpenRouter API key to use OpenRouter for notes."
    );
    Ok(key)
}

fn resolve_notes_endpoint(
    settings: &Settings,
    asr: &setup::Asr,
    secrets: &dyn SecretStore,
) -> anyhow::Result<(ApiBaseUrl, String, String)> {
    let model = nonblank(settings.notes_model.as_deref());
    if let Some(url) = nonblank(settings.notes_api_base_url.as_deref()) {
        let base_url = ApiBaseUrl::parse(url)?;
        ensure!(
            !base_url.is_loopback() || model.is_some(),
            "Choose a local notes model in Settings (or click Detect models)."
        );
        let key = notes_key(&base_url, secrets)?;
        return Ok((base_url, key, model.unwrap_or(NOTES_MODEL).into()));
    }
    match asr {
        setup::Asr::Remote {
            base_url, api_key, ..
        } => {
            let model = model
                .filter(|model| base_url.is_loopback() || NOTES_MODELS.contains(model))
                .unwrap_or(NOTES_MODEL);
            Ok((base_url.clone(), api_key.clone(), model.into()))
        }
        setup::Asr::Local => anyhow::bail!(
            "Notes need an OpenRouter API key, a self-hosted API base URL, or a local notes server (such as Ollama or LM Studio) in Settings."
        ),
        setup::Asr::Unavailable(error) => anyhow::bail!("{error}"),
    }
}

fn should_redact_notes(settings: &Settings, base_url: &ApiBaseUrl) -> bool {
    settings.redact_pii_for_cloud && !base_url.is_loopback()
}

#[tauri::command]
pub async fn list_notes_models(state: State<'_, AppState>, base_url: String) -> Res<Vec<String>> {
    let base_url = ApiBaseUrl::parse(&base_url).map_err(|e| e.to_string())?;
    let secrets = Arc::clone(&state.secrets);
    tauri::async_runtime::spawn_blocking(move || {
        let key = notes_key(&base_url, secrets.as_ref()).map_err(err)?;
        OpenRouterLlm::list_models(&base_url, &key).map_err(|e| e.to_string())
    })
    .await
    .map_err(|e| e.to_string())?
}

fn unix_now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

/// For the first-launch notice: how many meetings would lose their audio now, per period.
#[tauri::command(async)]
pub fn retention_notice_counts(state: State<'_, AppState>) -> BTreeMap<Retention, usize> {
    state.library.audio_due_counts(unix_now())
}

/// Deletes the due audio right away: the daily run has already passed for this launch.
#[tauri::command(async)]
pub fn answer_retention_notice(
    app: AppHandle,
    state: State<'_, AppState>,
    retention: Retention,
) -> Res<Settings> {
    let (settings, deleted) = state
        .library
        .answer_retention_notice(&Settings::default_path(), retention, unix_now())
        .map_err(err)?;
    for meta in deleted {
        emit_updated(&app, &meta);
    }
    Ok(settings)
}

#[tauri::command(async)]
pub fn export_meeting(
    state: State<'_, AppState>,
    id: String,
    format: Format,
    path: String,
) -> Res<()> {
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
        &transcript,
        notes.as_ref().map(|n| &n.notes),
        &annotations,
        format,
        Path::new(&path),
    )
    .map_err(err)
}

#[tauri::command(async)]
pub fn export_audio_clip(
    state: State<'_, AppState>,
    id: String,
    index: usize,
    path: String,
) -> Res<()> {
    export::export_segment_clip(&state.library, &id, index, Path::new(&path)).map_err(err)
}

#[tauri::command(async)]
pub fn export_action_items_ics(
    state: State<'_, AppState>,
    path: String,
    meeting_id: Option<String>,
) -> Res<usize> {
    export::export_action_items(&state.library, meeting_id.as_deref(), unix_now(), Path::new(&path))
        .map_err(err)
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
    let named = library::named(&meta, &transcript);
    let MeetingAnnotations {
        scratchpad,
        live_markers,
        bookmarks,
        ..
    } = readable_annotations(lib, id);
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

#[tauri::command]
pub async fn generate_notes(
    app: AppHandle,
    state: State<'_, AppState>,
    id: String,
    lang: NotesLang,
    template: Option<NoteTemplate>,
    focus: Option<String>,
) -> Res<StoredNotes> {
    let (asr, settings) = {
        let asr = lock(&state.asr);
        (asr.clone(), current_settings())
    };
    let secrets = Arc::clone(&state.secrets);
    let claim = state.jobs.begin_notes(&id).map_err(err)?;
    let (library, job_id) = (state.library.clone(), id.clone());
    // The OpenRouter client is blocking; on an async worker it panics in debug builds.
    let result = tauri::async_runtime::spawn_blocking(move || -> anyhow::Result<StoredNotes> {
        let (base_url, api_key, model) = resolve_notes_endpoint(&settings, &asr, secrets.as_ref())?;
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
) -> Res<QaAnswer> {
    if question.trim().is_empty() {
        return Err("Enter a question about your meetings.".into());
    }
    let cancel = {
        let mut asking = lock(&state.asking);
        if asking.is_some() {
            return Err("A question is already in progress.".into());
        }
        asking.insert(CancelToken::default()).clone()
    };
    let library = state.library.clone();
    let (asr, settings) = {
        let asr = lock(&state.asr);
        (asr.clone(), current_settings())
    };
    let secrets = Arc::clone(&state.secrets);
    let result = tauri::async_runtime::spawn_blocking(move || -> anyhow::Result<QaAnswer> {
        let (sources, searched_meetings) =
            qa::collect(&library, &question, meeting_id.as_deref(), &cancel)?;
        if cancel.is_cancelled() {
            return Err(annotator_core::Error::Cancelled.into());
        }
        ensure!(
            !sources.is_empty(),
            "No searchable meeting content was found."
        );
        let (base_url, api_key, model) = resolve_notes_endpoint(&settings, &asr, secrets.as_ref())?;
        let llm = OpenRouterLlm::for_endpoint(&model, &base_url, &api_key)?
            .with_reasoning(base_url.is_openrouter() && NOTES_REASONING);
        let terms = should_redact_notes(&settings, &base_url)
            .then_some(settings.redaction_terms.as_slice());
        Ok(answer_question(
            &question,
            &sources,
            searched_meetings,
            &llm,
            &model,
            terms,
            &cancel,
        )?)
    })
    .await;
    let cancelled = lock(&state.asking)
        .take()
        .is_some_and(|token| token.is_cancelled());
    if cancelled {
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
pub fn save_notes(state: State<AppState>, id: String, notes: Notes) -> Res<StoredNotes> {
    state.library.edit_notes(&id, notes).map_err(err)
}

#[tauri::command(async)]
pub fn save_annotations(
    state: State<'_, AppState>,
    id: String,
    annotations: MeetingAnnotations,
) -> Res<MeetingAnnotations> {
    state
        .library
        .save_annotations(&id, &annotations)
        .map_err(err)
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
pub fn open_logs_folder() -> Res<()> {
    log::open_folder().map_err(|e| e.to_string())
}

#[tauri::command]
pub fn open_mic_settings() -> Res<()> {
    #[cfg(target_os = "macos")]
    let result = open_macos_privacy_settings("Privacy_Microphone");
    #[cfg(target_os = "windows")]
    let result = open_windows_settings("ms-settings:privacy-microphone");
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    let result =
        Err("Open your desktop settings and check microphone access for Meeting Annotator.".into());
    result
}

#[tauri::command]
pub fn open_system_audio_settings() -> Res<()> {
    #[cfg(target_os = "macos")]
    let result = open_macos_privacy_settings("Privacy_ScreenCapture");
    #[cfg(target_os = "windows")]
    let result = open_windows_settings("ms-settings:sound");
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    let result = Err("Open your desktop sound settings to check your audio output.".into());
    result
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
            assert_eq!(opts.glossary, ["existing", "Dina", "API"]);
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
            glossary: vec!["existing".into()],
            ..Settings::default()
        }
    }

    fn test_clip_asr(
        mean: f32,
        result: &'static str,
        calls: &Arc<Mutex<Vec<usize>>>,
    ) -> Box<dyn AsrEngine> {
        Box::new(ClipAsr {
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
                ApiBaseUrl::parse("http://models.internal:8000/v1").unwrap(),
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
        assert_eq!(
            describe(setup::Asr::Local),
            json!({"provider": "Local", "api_key_stored": false, "api_key_source": "none"}),
        );
        assert_eq!(
            describe(setup::Asr::Remote {
                base_url: ApiBaseUrl::default(),
                api_key: "unused-test-key".into(),
                key_source: ApiKeySource::Keychain,
            }),
            json!({"provider": "OpenRouter", "api_key_stored": true, "api_key_source": "keychain"}),
        );
        assert_eq!(
            describe(setup::Asr::Remote {
                base_url: ApiBaseUrl::parse("http://model.internal:8080/private/v1").unwrap(),
                api_key: "unused-test-key".into(),
                key_source: ApiKeySource::Env,
            }),
            json!({"provider": "Self-hosted", "host": "model.internal:8080", "api_key_stored": false, "api_key_source": "env"}),
        );
        assert!(ProcessingInfo::for_asr(&setup::Asr::Unavailable("invalid URL".into())).is_err());
    }

    #[test]
    fn local_transcription_can_use_an_independent_loopback_notes_server() {
        use crate::secrets::tests::MemoryStore;
        let secrets = MemoryStore::default();
        let settings = Settings {
            notes_api_base_url: Some(" http://localhost:11434/v1/ ".into()),
            notes_model: Some(" gemma3:27b ".into()),
            ..Settings::default()
        };
        let (url, key, model) =
            resolve_notes_endpoint(&settings, &setup::Asr::Local, &secrets).unwrap();
        assert_eq!(url.as_str(), "http://localhost:11434/v1");
        assert_eq!(model, "gemma3:27b");
        assert!(OpenRouterLlm::for_endpoint(&model, &url, &key).is_ok());

        let settings = Settings {
            notes_model: Some("  ".into()),
            ..settings
        };
        assert_eq!(
            resolve_notes_endpoint(&settings, &setup::Asr::Local, &secrets)
                .unwrap_err()
                .to_string(),
            "Choose a local notes model in Settings (or click Detect models)."
        );
    }

    #[test]
    fn a_blank_notes_url_reuses_the_active_transcription_endpoint_and_key() {
        use crate::secrets::tests::MemoryStore;
        let secrets = MemoryStore::default();
        let mut settings = Settings {
            notes_api_base_url: Some(" ".into()),
            ..Settings::default()
        };
        let error = resolve_notes_endpoint(&settings, &setup::Asr::Local, &secrets).unwrap_err();
        assert!(error.to_string().contains("local notes server"));
        for url in [
            ApiBaseUrl::default(),
            ApiBaseUrl::parse("http://models.internal:8000/v1").unwrap(),
            ApiBaseUrl::parse("http://127.0.0.1:8000/v1").unwrap(),
        ] {
            let asr = setup::Asr::Remote {
                base_url: url.clone(),
                api_key: "active-test-key".into(),
                key_source: ApiKeySource::Env,
            };
            for (model, expected) in [
                (None, NOTES_MODEL),
                (Some(NOTES_MODELS[1]), NOTES_MODELS[1]),
                (
                    Some("gemma3:27b"),
                    if url.is_loopback() {
                        "gemma3:27b"
                    } else {
                        NOTES_MODEL
                    },
                ),
            ] {
                settings.notes_model = model.map(str::to_owned);
                assert_eq!(
                    resolve_notes_endpoint(&settings, &asr, &secrets).unwrap(),
                    (url.clone(), "active-test-key".into(), expected.into())
                );
            }
        }
    }

    #[test]
    fn independent_openrouter_notes_use_the_openrouter_credential() {
        use crate::secrets::{Account, tests::MemoryStore};
        let secrets = MemoryStore::default();
        secrets
            .set(Account::OpenRouter, " notes-test-key ")
            .unwrap();
        secrets.set(Account::SelfHosted, "other-test-key").unwrap();
        let url = ApiBaseUrl::default();
        let settings = Settings {
            notes_api_base_url: Some(url.as_str().into()),
            ..Settings::default()
        };
        assert_eq!(
            resolve_notes_endpoint(&settings, &setup::Asr::Local, &secrets).unwrap(),
            (url, "notes-test-key".into(), NOTES_MODEL.into())
        );
    }

    #[test]
    fn settings_and_key_changes_update_processing_without_serializing_the_key() {
        use crate::secrets::{Account, tests::MemoryStore};
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        let library = Library::new(dir.path().join("meetings"));
        let state = AppState {
            jobs: idle_jobs(&library),
            library,
            store: ModelStore::new(dir.path().join("models")).unwrap(),
            asr: Arc::new(Mutex::new(setup::Asr::Local)),
            secrets: Arc::new(MemoryStore::default()),
            recording: Mutex::new(None),
            downloading: Mutex::new(None),
            asking: Mutex::new(None),
            hud_restore: Mutex::new(None),
        };
        let status =
            || serde_json::to_value(ProcessingInfo::for_asr(&lock(&state.asr)).unwrap()).unwrap();
        assert_eq!(status()["provider"], "Local");
        let settings = state
            .save_preferences(
                &path,
                Settings {
                    api_base_url: Some("http://first.internal/v1".into()),
                    ..Settings::default()
                },
            )
            .unwrap();
        assert_eq!(status()["host"], "first.internal");
        state
            .update_key(&path, Some("  test-private-key  "))
            .unwrap();
        assert_eq!(status()["api_key_source"], "keychain");
        assert_eq!(status()["api_key_stored"], true);
        assert_eq!(
            state.secrets.get(Account::SelfHosted).unwrap().as_deref(),
            Some("test-private-key")
        );
        assert!(state.secrets.get(Account::OpenRouter).unwrap().is_none());

        state
            .save_preferences(
                &path,
                Settings {
                    api_base_url: Some("http://second.internal/v1".into()),
                    ..settings
                },
            )
            .unwrap();
        assert_eq!(status()["host"], "second.internal");
        assert_eq!(status()["api_key_source"], "keychain");
        assert!(!status().to_string().contains("test-private-key"));
        assert!(
            !fs::read_to_string(&path)
                .unwrap()
                .contains("test-private-key")
        );

        state.update_key(&path, None).unwrap();
        assert_eq!(status()["api_key_stored"], false);
        assert!(state.secrets.get(Account::SelfHosted).unwrap().is_none());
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
            export::export(&meta, &t, Some(&notes.notes), &d.annotations, format, &path).unwrap();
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
                &transcript,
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
}
