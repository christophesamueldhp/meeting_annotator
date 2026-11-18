//! Tauri command and event layer; the logic lives in the other modules.

use std::collections::{BTreeMap, HashMap};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Instant, SystemTime, UNIX_EPOCH};

use annotator_core::config;
use annotator_core::models::ModelStore;
use annotator_core::notes::openrouter::{NOTES_MODEL, NOTES_REASONING, OpenRouterLlm};
use annotator_core::notes::{self, LlmEngine, Notes, NotesLang};
use annotator_core::transcript::Transcript;
use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter, Manager, State};

use crate::export::{self, Format};
use crate::jobs::Jobs;
use crate::library::{
    self, Library, MeetingView, Meta, RecordingEnd, Source, Speaker, Status, StoredNotes,
};
use crate::live::{self, LiveMsg};
use crate::recorder::{self, Recorder, Track};
use crate::settings::{Retention, Settings};
use crate::setup::{self, MissingModel};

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
/// Payload: the meeting id, once notes generation for it has ended (saved or failed).
pub const NOTES_DONE: &str = "notes-done";

const TITLE: &str = "Meeting Annotator";
const RECORDING_TITLE: &str = "● Recording · Meeting Annotator";

pub struct AppState {
    pub library: Library,
    pub store: ModelStore,
    pub asr: setup::Asr,
    pub jobs: Jobs,
    pub recording: Mutex<Option<Session>>,
    pub downloading: AtomicBool,
}

pub struct Session {
    id: String,
    mic: Recorder,
    system: Option<Recorder>,
}

impl Session {
    /// Stops both tracks. Returns the microphone duration and whether the system
    /// track, if any, was saved.
    fn stop(self) -> (anyhow::Result<f64>, bool) {
        let system = self.system.map(|r| (r.path().to_path_buf(), r.stop()));
        let mic = self.mic.stop();
        // Scanned only after both tracks stopped: a silent track is read to the end.
        let system_kept =
            system.is_none_or(|(path, d)| d.is_ok_and(|d| d > 0.0) && recorder::has_sound(&path));
        (mic, system_kept)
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

type Res<T> = Result<T, String>;

fn err(e: anyhow::Error) -> String {
    format!("{e:#}")
}

#[derive(Serialize)]
pub struct MeetingDetail {
    meta: MeetingView,
    transcript: Option<Transcript>,
    /// Why `transcript.json` could not be read; the meeting stays openable so it can be deleted or
    /// transcribed again.
    transcript_error: Option<String>,
    speakers: Vec<Speaker>,
    audio_path: String,
    notes: Option<StoredNotes>,
    /// Notes are being generated, possibly by a request made before the pane was reopened.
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
    // The same conditions as the deletion run: answered notice, readable transcript.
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

/// The meeting's notes, or none when `notes.json` can't be read: a broken notes file must not hide
/// the transcript or block export.
fn readable_notes(lib: &Library, id: &str) -> Option<StoredNotes> {
    lib.load_notes(id).unwrap_or_else(|e| {
        eprintln!("ignoring unreadable notes of meeting {id}: {e:#}");
        None
    })
}

/// Notes that match the current transcript; outdated notes stay out of exports until regenerated.
fn exportable_notes(lib: &Library, id: &str) -> Option<StoredNotes> {
    readable_notes(lib, id).filter(|n| !n.outdated)
}

/// Slices per meeting in the sidebar strip.
const STRIP_BUCKETS: usize = 48;

/// Sidebar strips of every finished meeting; an unreadable transcript is skipped.
fn strips(lib: &Library) -> anyhow::Result<HashMap<String, Vec<Option<u8>>>> {
    let mut out = HashMap::new();
    for meta in lib.list()? {
        if meta.status != Status::Ready {
            continue;
        }
        match lib.load_transcript(&meta.id) {
            Ok(Some(t)) => {
                out.insert(meta.id, library::speaker_strip(&t, STRIP_BUCKETS));
            }
            Ok(None) => {}
            Err(e) => eprintln!(
                "ignoring unreadable transcript of meeting {}: {e:#}",
                meta.id
            ),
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
    state
        .recording
        .lock()
        .unwrap()
        .as_ref()
        .is_some_and(|s| s.id == id)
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
pub fn list_meetings(state: State<AppState>) -> Res<Vec<MeetingView>> {
    let meetings = state.library.list().map_err(err)?;
    Ok(meetings.into_iter().map(Into::into).collect())
}

#[tauri::command]
pub fn get_meeting(state: State<AppState>, id: String) -> Res<MeetingDetail> {
    detail(&state.library, &state.jobs, &current_settings(), &id).map_err(err)
}

/// `async` so reading every transcript happens off the main thread.
#[tauri::command(async)]
pub fn meeting_strips(state: State<'_, AppState>) -> Res<HashMap<String, Vec<Option<u8>>>> {
    strips(&state.library).map_err(err)
}

/// The API key and VAD model for the live draft; `None` with the local engine.
fn live_config(state: &AppState) -> Option<(String, PathBuf)> {
    match &state.asr {
        setup::Asr::OpenRouter { api_key } => {
            Some((api_key.clone(), state.store.path(config::VAD_MODEL).ok()?))
        }
        setup::Asr::Local => None,
    }
}

fn start_track(
    app: &AppHandle,
    track: Track,
    path: &Path,
    t0: Instant,
    live: Option<&(String, PathBuf)>,
    system_sound: Option<Arc<AtomicBool>>,
    id: &str,
) -> anyhow::Result<Recorder> {
    let sender = live.map(|(api_key, vad_model)| {
        let (tx, rx) = mpsc::channel();
        let app = app.clone();
        let id = id.to_string();
        live::spawn(track, api_key.clone(), vad_model.clone(), rx, move |msg| {
            // Draft threads outlive Stop; drop their late lines so they can't reach the next recording.
            let current = app
                .state::<AppState>()
                .recording
                .lock()
                .unwrap()
                .as_ref()
                .is_some_and(|s| s.id == id);
            if !current {
                return;
            }
            let _ = match msg {
                LiveMsg::Line(line) => app.emit(LIVE_DRAFT, line),
                LiveMsg::Error(e) => app.emit(LIVE_DRAFT_ERROR, e),
            };
        });
        tx
    });
    let (level_app, error_app) = (app.clone(), app.clone());
    Recorder::start(
        track,
        path,
        t0,
        sender,
        system_sound,
        move |rms| {
            let _ = level_app.emit(RECORDING_LEVEL, Level { track, rms });
        },
        move |message| {
            let _ = error_app.emit(RECORDING_ERROR, message);
        },
    )
}

/// Starts the microphone and, for online meetings, the system track, both aligned to one start instant.
fn start_session(
    app: &AppHandle,
    lib: &Library,
    meta: &Meta,
    live: Option<&(String, PathBuf)>,
) -> anyhow::Result<Session> {
    let t0 = Instant::now();
    let system_path = lib.system_audio_path(meta);
    let system_sound = system_path
        .as_ref()
        .map(|_| Arc::new(AtomicBool::new(false)));
    let mic = start_track(
        app,
        Track::Mic,
        &lib.audio_path(meta),
        t0,
        live,
        system_sound.clone(),
        &meta.id,
    )?;
    let system = match system_path {
        Some(path) => {
            match start_track(app, Track::System, &path, t0, live, system_sound, &meta.id) {
                Ok(r) => Some(r),
                Err(e) => {
                    let _ = mic.stop();
                    return Err(e);
                }
            }
        }
        None => None,
    };
    Ok(Session {
        id: meta.id.clone(),
        mic,
        system,
    })
}

#[tauri::command]
pub fn start_recording(
    app: AppHandle,
    state: State<AppState>,
    title: String,
    mode: Mode,
) -> Res<RecordingStarted> {
    let mut recording = state.recording.lock().unwrap();
    if recording.is_some() {
        return Err("A recording is already running.".into());
    }
    let lib = &state.library;
    let confirmed_at = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(|e| err(e.into()))?
        .as_secs();
    let meta = lib
        .create_recording(&title, mode == Mode::Online, confirmed_at)
        .map_err(err)?;
    let live = live_config(&state);
    let session = match start_session(&app, lib, &meta, live.as_ref()) {
        Ok(v) => v,
        Err(e) => {
            let _ = lib.delete(&meta.id);
            return Err(err(e));
        }
    };
    let result = RecordingStarted {
        device: session.mic.device.clone(),
        system_device: session.system.as_ref().map(|r| r.device.clone()),
        live: live.is_some(),
        meta: meta.clone().into(),
    };
    *recording = Some(session);
    set_title(&app, RECORDING_TITLE);
    emit_updated(&app, &meta);
    Ok(result)
}

/// True when the mic caught not one non-zero sample (a blocked microphone records only zeros)
/// and no system audio was kept either.
fn nothing_recorded(mic: &Path, system_heard: bool) -> bool {
    !system_heard && !recorder::has_sound(mic)
}

/// Stops the recording, saves it and queues the final pass. A recording that holds nothing
/// (see `nothing_recorded`) is deleted instead, and `None` is returned.
pub fn stop(
    app: &AppHandle,
    state: &AppState,
    num_speakers: Option<usize>,
) -> anyhow::Result<Option<Meta>> {
    let Some(session) = state.recording.lock().unwrap().take() else {
        return Ok(None);
    };
    set_title(app, TITLE);
    let id = session.id.clone();
    let mic_path = session.mic.path().to_path_buf();
    let had_system = session.system.is_some();
    let (mic, system_kept) = session.stop();
    if mic.is_ok() && nothing_recorded(&mic_path, had_system && system_kept) {
        state.library.delete(&id)?;
        return Ok(None);
    }
    let meta = match mic {
        Ok(duration_s) => {
            let queued = state
                .library
                .recording_ended(&id, system_kept, RecordingEnd::Saved { duration_s })
                .and_then(|_| state.jobs.enqueue(&id, num_speakers));
            match queued {
                Ok(meta) => meta,
                Err(e) => {
                    // Best-effort: don't leave the meeting stuck showing REC.
                    let recovered = RecordingEnd::Recovered { duration_s };
                    if let Ok(m) = state.library.recording_ended(&id, system_kept, recovered) {
                        emit_updated(app, &m);
                    }
                    return Err(e);
                }
            }
        }
        Err(e) => {
            let failed = RecordingEnd::Failed(format!("The recording could not be saved: {e:#}"));
            state.library.recording_ended(&id, system_kept, failed)?
        }
    };
    emit_updated(app, &meta);
    Ok(Some(meta))
}

/// On quit: saves a running recording as `recovered` (the job queue dies with the process,
/// so nothing is queued). If saving fails, startup crash recovery repairs the file instead.
pub fn save_on_exit(state: &AppState) -> anyhow::Result<()> {
    let Some(session) = state.recording.lock().unwrap().take() else {
        return Ok(());
    };
    let id = session.id.clone();
    let (mic, system_kept) = session.stop();
    let duration_s = mic?;
    state
        .library
        .recording_ended(&id, system_kept, RecordingEnd::Recovered { duration_s })?;
    Ok(())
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
    state: State<AppState>,
    id: String,
    label: String,
    name: String,
) -> Res<MeetingDetail> {
    state
        .library
        .rename_speaker(&id, &label, &name)
        .map_err(err)?;
    detail(&state.library, &state.jobs, &current_settings(), &id).map_err(err)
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
    detail(&state.library, &state.jobs, &current_settings(), &id).map_err(err)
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
    let path = Settings::default_path();
    let settings = Settings {
        retention,
        ..Settings::load(&path)
    };
    settings.save(&path).map_err(err)?;
    Ok(settings)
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

/// Writes notes for a meeting's transcript with the user's speaker names, and saves them.
fn make_notes(
    lib: &Library,
    id: &str,
    lang: NotesLang,
    llm: &dyn LlmEngine,
    model: &str,
) -> anyhow::Result<StoredNotes> {
    let meta = lib.load(id)?;
    let transcript = lib
        .load_transcript(id)?
        .ok_or_else(|| anyhow::anyhow!("This meeting has no transcript yet."))?;
    let named = library::named(&meta, &transcript);
    let stored = StoredNotes {
        notes: notes::generate(&named.segments, lang, llm)?,
        model: model.to_owned(),
        created_at: std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_secs()),
        edited: false,
        outdated: false,
    };
    lib.save_notes(id, &stored)?;
    Ok(stored)
}

/// Notes errors as the user should read them (spec §5); other errors keep their detail.
fn notes_error(e: anyhow::Error) -> String {
    match e.downcast_ref::<annotator_core::Error>() {
        Some(annotator_core::Error::NotesFormat(detail)) => {
            eprintln!("notes: unreadable model reply: {detail}");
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
    let setup::Asr::OpenRouter { api_key } = &state.asr else {
        return Err("Notes need an OpenRouter API key (OPENROUTER_API_KEY).".into());
    };
    let claim = state.jobs.begin_notes(&id).map_err(err)?;
    let (api_key, library, job_id) = (api_key.clone(), state.library.clone(), id.clone());
    // The OpenRouter client is blocking; on an async worker it panics in debug builds.
    let result = tauri::async_runtime::spawn_blocking(move || -> anyhow::Result<StoredNotes> {
        // Released when the work ends, so a pane that reloads on the event no longer sees it.
        let _claim = claim;
        let llm = OpenRouterLlm::new(NOTES_MODEL, &api_key)?.with_reasoning(NOTES_REASONING);
        make_notes(&library, &job_id, lang, &llm, NOTES_MODEL)
    })
    .await;
    let _ = app.emit(NOTES_DONE, &id);
    result.map_err(|e| e.to_string())?.map_err(notes_error)
}

#[tauri::command]
pub fn save_notes(state: State<AppState>, id: String, notes: Notes) -> Res<StoredNotes> {
    state.library.edit_notes(&id, notes).map_err(err)
}

fn open_privacy_settings(anchor: &str) -> Res<()> {
    let status = std::process::Command::new("open")
        .arg(format!(
            "x-apple.systempreferences:com.apple.preference.security?{anchor}"
        ))
        .status()
        .map_err(|e| e.to_string())?;
    if status.success() {
        Ok(())
    } else {
        Err(format!("open exited with {status}"))
    }
}

#[tauri::command]
pub fn open_mic_settings() -> Res<()> {
    open_privacy_settings("Privacy_Microphone")
}

/// System audio recording is granted in the "Screen & System Audio Recording" pane.
#[tauri::command]
pub fn open_system_audio_settings() -> Res<()> {
    open_privacy_settings("Privacy_ScreenCapture")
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
        assert_eq!(got[&ready.id].len(), STRIP_BUCKETS);
    }

    fn write_wav(path: &Path, samples: &[i16]) {
        let spec = hound::WavSpec {
            channels: 1,
            sample_rate: 16_000,
            bits_per_sample: 16,
            sample_format: hound::SampleFormat::Int,
        };
        let mut w = hound::WavWriter::create(path, spec).unwrap();
        for &s in samples {
            w.write_sample(s).unwrap();
        }
        w.finalize().unwrap();
    }

    #[test]
    fn a_recording_of_only_zeros_holds_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let zeros = dir.path().join("zeros.wav");
        let speech = dir.path().join("speech.wav");
        write_wav(&zeros, &[0; 3_200]);
        write_wav(&speech, &[0, 120, -80, 0]);
        assert!(nothing_recorded(&zeros, false));
        assert!(!nothing_recorded(&zeros, true));
        assert!(!nothing_recorded(&speech, false));
    }

    use annotator_core::notes::{LlmEngine, NotesLang};

    /// A queue that is never asked to transcribe.
    fn idle_jobs(lib: &Library) -> Jobs {
        Jobs::start(
            lib.clone(),
            Box::new(|| anyhow::bail!("no engines")),
            Arc::new(|_| {}),
        )
    }

    struct EchoLlm;
    impl LlmEngine for EchoLlm {
        /// Puts the transcript it was given into the summary.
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

        let stored = make_notes(&lib, &m.id, NotesLang::En, &EchoLlm, "some/model").unwrap();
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

        make_notes(&lib, &m.id, NotesLang::Id, &EchoLlm, "m").unwrap();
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
        assert!(make_notes(&lib, &m.id, NotesLang::Id, &EchoLlm, "m").is_err());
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
        let notes = make_notes(&lib, &m.id, NotesLang::En, &EchoLlm, "some/model").unwrap();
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
        };
        let at = |settings: &Settings| {
            detail(&lib, &jobs, settings, &m.id)
                .unwrap()
                .audio_deletion_at
        };

        // Audio without a transcript is never deleted automatically.
        assert_eq!(at(&answered(Retention::Days30)), None);
        lib.save_transcript(&m.id, &crate::library::tests::transcript(&["spk0"]))
            .unwrap();
        assert_eq!(
            at(&answered(Retention::Days30)),
            Some(m.created_at + 30 * 86_400)
        );
        assert_eq!(at(&answered(Retention::Never)), None);
        // Nothing is deleted before the first-launch notice was answered.
        assert_eq!(at(&Settings::default()), None);
        lib.delete_audio(&m.id).unwrap();
        assert_eq!(at(&answered(Retention::Days30)), None);
    }
}
