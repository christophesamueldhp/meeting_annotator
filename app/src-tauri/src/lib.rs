pub mod commands;
pub mod export;
pub mod inbox;
pub mod jobs;
pub mod library;
pub mod live;
mod log;
#[cfg(target_os = "macos")]
mod macos_tap;
pub mod qa;
pub mod recorder;
pub mod search;
mod secrets;
pub mod session;
pub mod settings;
pub mod setup;

use std::sync::{Arc, Mutex, MutexGuard};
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

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|e| e.into_inner())
}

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
        Err(dotenvy::Error::LineParse(_, at)) => {
            log::warn(&format!("reading .env failed at index {at}"))
        }
        Err(_) => log::warn("reading .env failed"),
    }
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
            if library.recover_after_crash(recorder::recover).is_err() {
                log::warn("crash recovery failed");
            }
            let retention_app = app.handle().clone();
            let retention_library = library.clone();
            thread::spawn(move || {
                let mut last_run: Option<SystemTime> = None;
                loop {
                    let now = SystemTime::now();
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
                        handle.emit(MEETING_UPDATED, MeetingView::from(*meta))
                    }
                    progress @ JobEvent::Progress { .. } => handle.emit(JOB_PROGRESS, progress),
                };
            });
            let secrets = Arc::new(secrets::KeyringStore);
            let asr = Arc::new(Mutex::new(setup::Asr::from_env(
                &Settings::load(&Settings::default_path()),
                secrets.as_ref(),
            )));
            let loader_asr = Arc::clone(&asr);
            let loader: jobs::Loader = Box::new(move || {
                let asr = lock(&loader_asr).clone();
                setup::load_engines(&ModelStore::new(ModelStore::default_dir())?, &asr)
            });
            app.manage(AppState {
                jobs: Jobs::start(library.clone(), Settings::default_path(), loader, notify),
                library,
                store,
                asr,
                secrets,
                recording: Mutex::new(None),
                downloading: Mutex::new(None),
                asking: Mutex::new(None),
                hud_restore: Mutex::new(None),
            });
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            commands::setup_status,
            commands::download_models,
            commands::cancel_download,
            commands::processing_info,
            commands::list_meetings,
            commands::search_meetings,
            commands::list_action_items,
            commands::toggle_meeting_action,
            commands::get_meeting,
            commands::meeting_strips,
            commands::start_recording,
            commands::pause_recording,
            commands::resume_recording,
            commands::set_mini_hud,
            commands::stop_recording,
            commands::import_audio,
            commands::import_transcript,
            commands::transcribe,
            commands::cancel_job,
            commands::rename_meeting,
            commands::set_meeting_tags,
            commands::rename_speaker,
            commands::move_segment,
            commands::edit_segment_text,
            commands::split_segment,
            commands::merge_segment,
            commands::retry_segment,
            commands::delete_meeting,
            commands::delete_audio,
            commands::get_settings,
            commands::set_retention,
            commands::save_settings,
            commands::set_api_key,
            commands::clear_api_key,
            commands::list_audio_devices,
            commands::list_notes_models,
            commands::retention_notice_counts,
            commands::answer_retention_notice,
            commands::export_meeting,
            commands::export_audio_clip,
            commands::export_action_items_ics,
            commands::generate_notes,
            commands::cancel_notes,
            commands::ask_meetings,
            commands::cancel_ask,
            commands::save_notes,
            commands::save_annotations,
            commands::open_logs_folder,
            commands::open_mic_settings,
            commands::open_system_audio_settings,
        ])
        .build(tauri::generate_context!())
        .expect("error while building the app")
        .run(|app, event| {
            if let RunEvent::Exit = event
                && commands::save_on_exit(&app.state::<AppState>()).is_err()
            {
                log::warn("stopping the recording on exit failed");
            }
        });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_poisoned_lock_still_exposes_its_state() {
        let state = Mutex::new(false);
        thread::scope(|scope| {
            let worker = scope.spawn(|| {
                let mut state = state.lock().unwrap();
                *state = true;
                panic!("worker failed");
            });
            assert!(worker.join().is_err());
        });
        assert!(state.is_poisoned());
        assert!(*lock(&state));
    }
}
