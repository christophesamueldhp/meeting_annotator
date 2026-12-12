use std::cell::RefCell;
use std::collections::{BTreeMap, HashMap};
use std::fs;
use std::path::Path;
use std::sync::atomic::AtomicBool;
use std::sync::mpsc;
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Instant, SystemTime, UNIX_EPOCH};

use annotator_core::models::ModelStore;
use annotator_core::notes::openrouter::{NOTES_MODEL, NOTES_REASONING, OpenRouterLlm};
use annotator_core::notes::{self, LlmEngine, Notes, NotesLang};
use annotator_core::pipeline::CancelToken;
use annotator_core::transcript::Transcript;
use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter, Manager, State};

use crate::export::{self, Format};
use crate::jobs::{Jobs, NotesClaim};
use crate::library::{self, Library, MeetingView, Meta, Source, Speaker, Status, StoredNotes};
use crate::live::{self, LiveMsg};
use crate::recorder::{self, AudioDevices, Problem, Recorder, RecordingTrack, Track};
pub use crate::secrets::ApiKeySource;
use crate::secrets::SecretStore;
use crate::session::{Capture, Session};
use crate::settings::{Retention, Settings};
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

pub struct AppState {
    pub library: Library,
    pub store: ModelStore,
    pub asr: Arc<Mutex<setup::Asr>>,
    pub(crate) secrets: Box<dyn SecretStore>,
    pub jobs: Jobs,
    pub recording: Mutex<Option<Session>>,
    pub downloading: Mutex<Option<CancelToken>>,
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
    /// When the audio will be deleted automatically (unix seconds), if it will be.
    audio_deletion_at: Option<u64>,
}

#[derive(Serialize)]
pub struct RecordingStarted {
    meta: MeetingView,
    device: String,
    system_device: Option<String>,
    live: bool,
}

fn detail(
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
    let audio_path = lib.playback_path(&meta).to_string_lossy().into_owned();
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
        audio_deletion_at,
    })
}

fn readable_notes(lib: &Library, id: &str) -> Option<StoredNotes> {
    lib.load_notes(id).unwrap_or_else(|_| {
        log::warn("ignoring unreadable meeting notes");
        None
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

#[tauri::command]
pub fn list_meetings(state: State<AppState>) -> Res<Vec<MeetingView>> {
    let meetings = state.library.list().map_err(err)?;
    Ok(meetings.into_iter().map(Into::into).collect())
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
    t0: Instant,
    sender: Option<mpsc::SyncSender<Vec<f32>>>,
    system_sound: Option<Arc<AtomicBool>>,
    id: &str,
) -> anyhow::Result<Recorder> {
    let track = input.kind;
    let (level_app, error_app) = (app.clone(), app.clone());
    let error_id = id.to_owned();
    Recorder::start(
        input,
        t0,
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
    let open = |id: &str, track, path: &Path, t0, system_sound, _: &CancelToken| {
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
            t0,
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
    let result = RecordingStarted {
        device: session.device().to_string(),
        system_device: session.system_device().map(str::to_string),
        live: live.is_some(),
        meta: meta.clone().into(),
    };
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
    *recording = Some(session);
    set_title(&app, RECORDING_TITLE);
    emit_updated(&app, &meta);
    Ok(result)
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
    let meta = stop(&app, &state, num_speakers).map_err(err)?;
    Ok(meta.map(Into::into))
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
    let queued = state.jobs.enqueue(&id, num_speakers).map_err(err)?;
    Ok(queued.into())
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
) -> Res<MeetingDetail> {
    state
        .library
        .edit_transcript(&id, |t| library::set_text(t, index, &text))
        .map_err(err)?;
    detail(&state.library, &state.jobs, &current_settings(), &id).map_err(err)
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
    export::export(
        &meta,
        &transcript,
        notes.as_ref().map(|n| &n.notes),
        format,
        Path::new(&path),
    )
    .map_err(err)
}

fn make_notes(
    lib: &Library,
    id: &str,
    lang: NotesLang,
    llm: &dyn LlmEngine,
    model: &str,
    claim: &NotesClaim,
) -> anyhow::Result<StoredNotes> {
    let meta = lib.load(id)?;
    let transcript = lib
        .load_transcript(id)?
        .ok_or_else(|| anyhow::anyhow!("This meeting has no transcript yet."))?;
    let named = library::named(&meta, &transcript);
    let stored = StoredNotes {
        notes: notes::generate_cancel(&named.segments, lang, llm, claim.cancel_token())?,
        model: model.to_owned(),
        created_at: unix_now(),
        edited: false,
        outdated: false,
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
) -> Res<StoredNotes> {
    let asr = lock(&state.asr).clone();
    let (base_url, api_key) = match asr {
        setup::Asr::Remote {
            base_url, api_key, ..
        } => (base_url, api_key),
        setup::Asr::Local => {
            return Err("Notes need an OpenRouter API key or a self-hosted API base URL.".into());
        }
        setup::Asr::Unavailable(error) => return Err(error),
    };
    let claim = state.jobs.begin_notes(&id).map_err(err)?;
    let (library, job_id) = (state.library.clone(), id.clone());
    // The OpenRouter client is blocking; on an async worker it panics in debug builds.
    let result = tauri::async_runtime::spawn_blocking(move || -> anyhow::Result<StoredNotes> {
        let llm = OpenRouterLlm::for_endpoint(NOTES_MODEL, &base_url, &api_key)?
            .with_reasoning(NOTES_REASONING);
        make_notes(&library, &job_id, lang, &llm, NOTES_MODEL, &claim)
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
pub fn save_notes(state: State<AppState>, id: String, notes: Notes) -> Res<StoredNotes> {
    state.library.edit_notes(&id, notes).map_err(err)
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

    use annotator_core::notes::{LlmEngine, NotesLang};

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
        make_notes(lib, id, lang, llm, model, &jobs.begin_notes(id)?)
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
    fn notes_use_display_names_and_are_saved() {
        let dir = tempfile::tempdir().unwrap();
        let lib = Library::new(dir.path().join("meetings"));
        let m = lib
            .create("T", Source::Recorded, "wav", None, Status::Ready)
            .unwrap();
        lib.save_transcript(&m.id, &crate::library::tests::transcript(&["spk0", "spk1"]))
            .unwrap();
        lib.rename_speaker(&m.id, "spk0", "Budi").unwrap();

        let stored = make_test_notes(&lib, &m.id, NotesLang::En, &EchoLlm, "some/model").unwrap();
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
        assert_eq!(stored.model, "some/model");
        assert!(!stored.edited);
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
        let error = make_notes(&lib, &m.id, NotesLang::En, &Cancels, "second", &claim).unwrap_err();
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
            secrets: Box::new(MemoryStore::default()),
            recording: Mutex::new(None),
            downloading: Mutex::new(None),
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
        let meta = lib.delete_audio(&m.id).unwrap();

        let d = detail(&lib, &idle_jobs(&lib), &Settings::default(), &m.id).unwrap();
        assert_eq!(d.meta, MeetingView::from(meta.clone()));
        assert_eq!(d.transcript, Some(t.clone()));
        assert_eq!(d.transcript_error, None);
        assert_eq!(d.notes, Some(notes.clone()));

        for (format, name) in [
            (Format::Markdown, "out.md"),
            (Format::Json, "out.json"),
            (Format::Docx, "out.docx"),
        ] {
            let path = dir.path().join(name);
            export::export(&meta, &t, Some(&notes.notes), format, &path).unwrap();
            assert!(fs::metadata(&path).unwrap().len() > 0, "{name}");
        }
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
