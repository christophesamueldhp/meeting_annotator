pub mod commands;
pub mod export;
pub mod jobs;
pub mod library;
pub mod live;
pub mod recorder;
pub mod settings;
pub mod setup;

use std::collections::HashSet;
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use annotator_core::models::ModelStore;
use tauri::{Emitter, Manager, RunEvent};

use commands::{AppState, JOB_PROGRESS, MEETING_UPDATED};
use jobs::{JobEvent, Jobs};
use library::{Library, MeetingView};
use settings::Settings;

const HOUR: Duration = Duration::from_secs(3600);
const DAY: Duration = Duration::from_secs(24 * 3600);

pub fn run() {
    // dotenvy::dotenv() searches the working directory and its parents; an app launched from
    // Finder starts in "/", so it never finds a .env there. Fall back to the app's data dir.
    let dotenv = dotenvy::dotenv().map(|_| ()).or_else(|e| {
        if e.not_found() {
            dotenvy::from_path(Library::default_root().with_file_name(".env"))
        } else {
            Err(e)
        }
    });
    match dotenv {
        Ok(_) => {}
        Err(e) if e.not_found() => {}
        // A parse error's message quotes the whole line, which may hold the API key.
        Err(dotenvy::Error::LineParse(_, at)) => eprintln!("reading .env failed at index {at}"),
        Err(e) => eprintln!("reading .env failed: {e}"),
    }
    let asr = setup::Asr::from_env();
    let library = Library::new(Library::default_root());
    let store = ModelStore::new(ModelStore::default_dir()).expect("model store");
    tauri::Builder::default()
        // Registered first: a second launch exits here and focuses the running window.
        .plugin(tauri_plugin_single_instance::init(|app, _args, _cwd| {
            if let Some(window) = app.get_webview_window("main") {
                let _ = window.unminimize();
                let _ = window.set_focus();
            }
        }))
        .plugin(tauri_plugin_dialog::init())
        .setup(move |app| {
            // In setup, so only the single running instance recovers: a second launch would
            // take the recording in progress for a crashed one.
            if let Err(e) = library.recover_after_crash(recorder::recover) {
                eprintln!("crash recovery failed: {e:#}");
            }
            let retention_app = app.handle().clone();
            let retention_library = library.clone();
            thread::spawn(move || {
                let mut last_run: Option<SystemTime> = None;
                loop {
                    let now = SystemTime::now();
                    // Wall-clock time, checked hourly: one long sleep would not count the
                    // hours the computer spends asleep.
                    // A clock set back past the last run counts as due, or the runs would stall.
                    if last_run.is_none_or(|t| !now.duration_since(t).is_ok_and(|d| d < DAY)) {
                        last_run = Some(now);
                        let settings = Settings::load(&Settings::default_path());
                        let now = now.duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs());
                        for meta in retention_library.delete_due_audio(&settings, now) {
                            let _ = retention_app.emit(MEETING_UPDATED, MeetingView::from(meta));
                        }
                    }
                    thread::sleep(HOUR);
                }
            });
            let handle = app.handle().clone();
            let notify: jobs::Notify = Arc::new(move |event| {
                let _ = match event {
                    JobEvent::Updated { meta } => {
                        handle.emit(MEETING_UPDATED, MeetingView::from(meta))
                    }
                    progress @ JobEvent::Progress { .. } => handle.emit(JOB_PROGRESS, progress),
                };
            });
            let loader_asr = asr.clone();
            let loader: jobs::Loader = Box::new(move || {
                setup::load_engines(&ModelStore::new(ModelStore::default_dir())?, &loader_asr)
            });
            app.manage(AppState {
                jobs: Jobs::start(library.clone(), loader, notify),
                library,
                store,
                asr,
                recording: Mutex::new(None),
                downloading: AtomicBool::new(false),
                notes_busy: Mutex::new(HashSet::new()),
            });
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            commands::setup_status,
            commands::download_models,
            commands::list_meetings,
            commands::get_meeting,
            commands::meeting_strips,
            commands::start_recording,
            commands::stop_recording,
            commands::import_audio,
            commands::transcribe,
            commands::cancel_job,
            commands::rename_meeting,
            commands::rename_speaker,
            commands::move_segment,
            commands::edit_segment_text,
            commands::delete_meeting,
            commands::delete_audio,
            commands::get_settings,
            commands::set_retention,
            commands::retention_notice_counts,
            commands::answer_retention_notice,
            commands::export_meeting,
            commands::generate_notes,
            commands::save_notes,
            commands::open_mic_settings,
            commands::open_system_audio_settings,
        ])
        .build(tauri::generate_context!())
        .expect("error while building the app")
        .run(|app, event| {
            // Closing the window and Cmd+Q both end here; save a running recording first.
            if let RunEvent::Exit = event
                && let Err(e) = commands::save_on_exit(&app.state::<AppState>())
            {
                eprintln!("stopping the recording on exit failed: {e:#}");
            }
        });
}
