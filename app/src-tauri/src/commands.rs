//! Tauri command and event layer; the logic lives in the other modules.

use std::fs;
use std::path::Path;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;

use annotator_core::models::ModelStore;
use annotator_core::transcript::Transcript;
use serde::Serialize;
use tauri::{AppHandle, Emitter, Manager, State};

use crate::export::{self, Format};
use crate::jobs::Jobs;
use crate::library::{self, Library, Meta, Source, Speaker, Status};
use crate::recorder::Recorder;
use crate::setup::{self, MissingModel};

pub const MEETING_UPDATED: &str = "meeting-updated";
pub const JOB_PROGRESS: &str = "job-progress";
pub const RECORDING_LEVEL: &str = "recording-level";
/// The UI must call `stop_recording` on receiving this event; the backend only reports.
pub const RECORDING_ERROR: &str = "recording-error";
pub const SETUP_PROGRESS: &str = "setup-progress";
pub const SETUP_DONE: &str = "setup-done";
pub const SETUP_ERROR: &str = "setup-error";

const TITLE: &str = "Meeting Annotator";
const RECORDING_TITLE: &str = "● Recording · Meeting Annotator";

pub struct AppState {
    pub library: Library,
    pub store: ModelStore,
    pub asr: setup::Asr,
    pub jobs: Jobs,
    pub recording: Mutex<Option<(String, Recorder)>>,
    pub downloading: AtomicBool,
}

type Res<T> = Result<T, String>;

fn err(e: anyhow::Error) -> String {
    format!("{e:#}")
}

#[derive(Serialize)]
pub struct MeetingDetail {
    meta: Meta,
    transcript: Option<Transcript>,
    speakers: Vec<Speaker>,
    audio_path: String,
}

#[derive(Serialize)]
pub struct RecordingStarted {
    meta: Meta,
    device: String,
}

fn detail(lib: &Library, id: &str) -> anyhow::Result<MeetingDetail> {
    let meta = lib.load(id)?;
    let transcript = lib.load_transcript(id)?;
    let speakers = transcript
        .as_ref()
        .map(|t| library::speakers(&meta, t))
        .unwrap_or_default();
    let audio_path = lib.audio_path(&meta).to_string_lossy().into_owned();
    Ok(MeetingDetail {
        meta,
        transcript,
        speakers,
        audio_path,
    })
}

fn set_title(app: &AppHandle, title: &str) {
    if let Some(window) = app.get_webview_window("main") {
        let _ = window.set_title(title);
    }
}

fn is_recording(state: &AppState, id: &str) -> bool {
    state
        .recording
        .lock()
        .unwrap()
        .as_ref()
        .is_some_and(|(rec_id, _)| rec_id == id)
}

#[tauri::command]
pub fn setup_status(state: State<AppState>) -> Vec<MissingModel> {
    setup::missing(&state.store, &state.asr)
}

#[tauri::command]
pub fn download_models(app: AppHandle, state: State<AppState>) {
    if state.downloading.swap(true, Ordering::SeqCst) {
        return;
    }
    let asr = state.asr.clone();
    thread::spawn(move || {
        let result = ModelStore::new(ModelStore::default_dir())
            .map_err(anyhow::Error::from)
            .and_then(|store| {
                setup::download_missing(&store, &asr, &|p| {
                    let _ = app.emit(SETUP_PROGRESS, p);
                })
            });
        let _ = match result {
            Ok(()) => app.emit(SETUP_DONE, ()),
            Err(e) => app.emit(SETUP_ERROR, err(e)),
        };
        app.state::<AppState>()
            .downloading
            .store(false, Ordering::SeqCst);
    });
}

#[tauri::command]
pub fn list_meetings(state: State<AppState>) -> Res<Vec<Meta>> {
    state.library.list().map_err(err)
}

#[tauri::command]
pub fn get_meeting(state: State<AppState>, id: String) -> Res<MeetingDetail> {
    detail(&state.library, &id).map_err(err)
}

#[tauri::command]
pub fn start_recording(
    app: AppHandle,
    state: State<AppState>,
    title: String,
) -> Res<RecordingStarted> {
    let mut recording = state.recording.lock().unwrap();
    if recording.is_some() {
        return Err("A recording is already running.".into());
    }
    let lib = &state.library;
    let meta = lib
        .create(&title, Source::Recorded, "wav", None, Status::Recording)
        .map_err(err)?;
    let (level_app, error_app) = (app.clone(), app.clone());
    let recorder = match Recorder::start(
        crate::recorder::Track::Mic,
        &lib.audio_path(&meta),
        std::time::Instant::now(),
        None,
        move |rms| {
            let _ = level_app.emit(RECORDING_LEVEL, rms);
        },
        move |message| {
            let _ = error_app.emit(RECORDING_ERROR, message);
        },
    ) {
        Ok(r) => r,
        Err(e) => {
            let _ = lib.delete(&meta.id);
            return Err(err(e));
        }
    };
    let device = recorder.device.clone();
    *recording = Some((meta.id.clone(), recorder));
    set_title(&app, RECORDING_TITLE);
    let _ = app.emit(MEETING_UPDATED, &meta);
    Ok(RecordingStarted { meta, device })
}

/// Stops the recording, saves it and queues the final pass.
pub fn stop(
    app: &AppHandle,
    state: &AppState,
    num_speakers: Option<usize>,
) -> anyhow::Result<Option<Meta>> {
    let Some((id, recorder)) = state.recording.lock().unwrap().take() else {
        return Ok(None);
    };
    set_title(app, TITLE);
    let meta = match recorder.stop() {
        Ok(duration) => {
            let result = state
                .library
                .update(&id, |m| m.duration_s = duration)
                .and_then(|_| state.jobs.enqueue(&id, num_speakers));
            match result {
                Ok(meta) => meta,
                Err(e) => {
                    // Best-effort: don't leave the meeting stuck showing REC.
                    if let Ok(m) = state.library.update(&id, |m| {
                        m.status = Status::Recovered;
                        m.duration_s = duration;
                    }) {
                        let _ = app.emit(MEETING_UPDATED, &m);
                    }
                    return Err(e);
                }
            }
        }
        Err(e) => state.library.update(&id, |m| {
            m.status = Status::Failed;
            m.error = Some(format!("The recording could not be saved: {e:#}"));
        })?,
    };
    let _ = app.emit(MEETING_UPDATED, &meta);
    Ok(Some(meta))
}

/// On quit: saves a running recording as `recovered` (the job queue dies with the process,
/// so nothing is queued). If saving fails, startup crash recovery repairs the file instead.
pub fn save_on_exit(state: &AppState) -> anyhow::Result<()> {
    let Some((id, recorder)) = state.recording.lock().unwrap().take() else {
        return Ok(());
    };
    let duration = recorder.stop()?;
    state.library.update(&id, |m| {
        m.status = Status::Recovered;
        m.duration_s = duration;
    })?;
    Ok(())
}

#[tauri::command]
pub fn stop_recording(
    app: AppHandle,
    state: State<AppState>,
    num_speakers: Option<usize>,
) -> Res<Option<Meta>> {
    stop(&app, &state, num_speakers).map_err(err)
}

#[tauri::command(async)]
pub fn import_audio(state: State<'_, AppState>, path: String) -> Res<Meta> {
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
    state.jobs.enqueue(&meta.id, None).map_err(err)
}

#[tauri::command]
pub fn transcribe(state: State<AppState>, id: String, num_speakers: Option<usize>) -> Res<Meta> {
    if is_recording(&state, &id) {
        return Err("Stop the recording first.".into());
    }
    state.jobs.enqueue(&id, num_speakers).map_err(err)
}

#[tauri::command]
pub fn cancel_job(state: State<AppState>, id: String) -> Res<()> {
    state.jobs.cancel(&id).map_err(err)
}

#[tauri::command]
pub fn rename_meeting(state: State<AppState>, id: String, title: String) -> Res<Meta> {
    let title = title.trim().to_string();
    if title.is_empty() {
        return Err("The title can't be empty.".into());
    }
    state.library.update(&id, |m| m.title = title).map_err(err)
}

#[tauri::command]
pub fn rename_speaker(
    state: State<AppState>,
    id: String,
    label: String,
    name: String,
) -> Res<MeetingDetail> {
    state
        .library
        .rename_speaker(&id, &label, &name)
        .map_err(err)?;
    detail(&state.library, &id).map_err(err)
}

#[tauri::command]
pub fn move_segment(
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
    detail(&state.library, &id).map_err(err)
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
    detail(&state.library, &id).map_err(err)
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
    export::export(&meta, &transcript, format, Path::new(&path)).map_err(err)
}

#[tauri::command]
pub fn open_mic_settings() -> Res<()> {
    let status = std::process::Command::new("open")
        .arg("x-apple.systempreferences:com.apple.preference.security?Privacy_Microphone")
        .status()
        .map_err(|e| e.to_string())?;
    if status.success() {
        Ok(())
    } else {
        Err(format!("open exited with {status}"))
    }
}
