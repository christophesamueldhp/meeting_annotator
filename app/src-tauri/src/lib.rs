pub mod commands;
mod engine_cache;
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
pub mod session;
pub mod settings;
pub mod setup;

use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard, RwLock, RwLockReadGuard, RwLockWriteGuard};
use std::thread;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use annotator_core::models::ModelStore;
use tauri::{Emitter, Manager, RunEvent};

use commands::{AppState, JOB_PROGRESS, MEETING_UPDATED, RecordingSlot};
use jobs::{JobEvent, Jobs};
use library::{FileStamp, Library, MeetingView};
use settings::Settings;

const HOUR: Duration = Duration::from_secs(3600);
const DAY: Duration = Duration::from_secs(24 * 3600);

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|e| e.into_inner())
}

fn read_lock<T>(lock: &RwLock<T>) -> RwLockReadGuard<'_, T> {
    lock.read().unwrap_or_else(|e| e.into_inner())
}

fn write_lock<T>(lock: &RwLock<T>) -> RwLockWriteGuard<'_, T> {
    lock.write().unwrap_or_else(|e| e.into_inner())
}

struct CachedSettings {
    stamp: FileStamp,
    value: Settings,
}

pub(crate) struct SettingsCache {
    path: PathBuf,
    cached: RwLock<Option<CachedSettings>>,
}

impl SettingsCache {
    pub(crate) fn new(path: PathBuf) -> Self {
        Self {
            path,
            cached: RwLock::new(None),
        }
    }

    pub(crate) fn get(&self) -> Settings {
        let stamp = FileStamp::read(&self.path).ok();
        {
            let guard = read_lock(&self.cached);
            if let Some(cached) = guard.as_ref()
                && stamp.as_ref() == Some(&cached.stamp)
            {
                return cached.value.clone();
            }
        }
        let value = Settings::load(&self.path);
        let after = FileStamp::read(&self.path).ok();
        let mut guard = write_lock(&self.cached);
        if let Some(stamp) = stamp
            && after.as_ref() == Some(&stamp)
        {
            *guard = Some(CachedSettings {
                stamp,
                value: value.clone(),
            });
        } else {
            *guard = None;
        }
        value
    }

    pub(crate) fn update(&self, edit: impl FnOnce(&mut Settings)) -> anyhow::Result<Settings> {
        let updated = Settings::update(&self.path, edit)?;
        self.store(&updated);
        Ok(updated)
    }

    pub(crate) fn save_preferences(&self, settings: Settings) -> anyhow::Result<Settings> {
        let saved = settings.save_preferences(&self.path)?;
        self.store(&saved);
        Ok(saved)
    }

    fn store(&self, value: &Settings) {
        let stamp = FileStamp::read(&self.path).ok();
        let mut guard = write_lock(&self.cached);
        *guard = stamp.map(|stamp| CachedSettings {
            stamp,
            value: value.clone(),
        });
    }
}

fn load_dotenv(
    allow_cwd: bool,
    load_cwd: impl FnOnce() -> Result<(), dotenvy::Error>,
    load_app_data: impl FnOnce() -> Result<(), dotenvy::Error>,
) -> Result<(), dotenvy::Error> {
    if allow_cwd {
        load_cwd().or_else(|e| {
            if e.not_found() {
                load_app_data()
            } else {
                Err(e)
            }
        })
    } else {
        load_app_data()
    }
}

pub fn run() {
    let dotenv = load_dotenv(
        cfg!(debug_assertions),
        || dotenvy::dotenv().map(|_| ()),
        || dotenvy::from_path(Library::default_root().with_file_name(".env")),
    );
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
    let store = Arc::new(ModelStore::new(ModelStore::default_dir()).expect("model store"));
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
            let handle = app.handle().clone();
            let notify: jobs::Notify = Arc::new(move |event| {
                let _ = match event {
                    JobEvent::Updated { meta } => {
                        handle.emit(MEETING_UPDATED, MeetingView::from(*meta))
                    }
                    progress @ JobEvent::Progress { .. } => handle.emit(JOB_PROGRESS, progress),
                };
            });
            let settings = Arc::new(SettingsCache::new(Settings::default_path()));
            let asr = Arc::new(Mutex::new(setup::Asr::from_settings(&settings.get())));
            let engines = Arc::new(engine_cache::EngineCache::new(engine_cache::IDLE_TIMEOUT));
            let jobs = Arc::new(Jobs::start_cached(
                library.clone(),
                settings.clone(),
                store.clone(),
                asr.clone(),
                engines.clone(),
                notify,
            ));
            let retention_app = app.handle().clone();
            let retention_jobs = jobs.clone();
            let retention_settings = settings.clone();
            thread::spawn(move || {
                let mut last_run: Option<SystemTime> = None;
                loop {
                    let now = SystemTime::now();
                    if last_run.is_none_or(|t| !now.duration_since(t).is_ok_and(|d| d < DAY)) {
                        last_run = Some(now);
                        let settings = retention_settings.get();
                        let now = now.duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs());
                        for meta in retention_jobs.delete_due_audio(&settings, now) {
                            let _ = retention_app.emit(MEETING_UPDATED, MeetingView::from(meta));
                        }
                    }
                    thread::sleep(HOUR);
                }
            });
            app.manage(AppState {
                jobs,
                engines,
                library,
                settings,
                store,
                asr,
                recording: Arc::new(Mutex::new(RecordingSlot::Idle)),
                downloading: Arc::new(Mutex::new(None)),
                asking: Arc::new(Mutex::new(None)),
                hud_restore: Arc::new(Mutex::new(None)),
                authorized_imports: Arc::default(),
                authorized_exports: Arc::default(),
            });
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            commands::setup_status,
            commands::download_models,
            commands::cancel_download,
            commands::processing_info,
            commands::notes_destination,
            commands::list_meetings,
            commands::search_meetings,
            commands::list_action_items,
            commands::toggle_meeting_action,
            commands::get_meeting,
            commands::get_annotations,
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
            commands::env_provider_status,
            commands::save_settings,
            commands::list_audio_devices,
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
            commands::pick_open_file,
            commands::pick_save_file,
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

    #[test]
    fn release_dotenv_only_loads_app_data_env_and_debug_falls_back_on_missing_cwd() {
        let loaded = std::cell::RefCell::new(Vec::new());
        load_dotenv(
            false,
            || {
                loaded.borrow_mut().push("cwd");
                Ok(())
            },
            || {
                loaded.borrow_mut().push("app-data");
                Ok(())
            },
        )
        .unwrap();
        assert_eq!(*loaded.borrow(), ["app-data"]);

        loaded.borrow_mut().clear();
        load_dotenv(
            true,
            || {
                loaded.borrow_mut().push("cwd");
                Err(dotenvy::Error::Io(std::io::Error::from(
                    std::io::ErrorKind::NotFound,
                )))
            },
            || {
                loaded.borrow_mut().push("app-data");
                Ok(())
            },
        )
        .unwrap();
        assert_eq!(*loaded.borrow(), ["cwd", "app-data"]);

        loaded.borrow_mut().clear();
        assert!(
            load_dotenv(
                true,
                || {
                    loaded.borrow_mut().push("cwd");
                    Err(dotenvy::Error::LineParse("bad".into(), 0))
                },
                || {
                    loaded.borrow_mut().push("app-data");
                    Ok(())
                },
            )
            .is_err()
        );
        assert_eq!(*loaded.borrow(), ["cwd"]);
    }

    #[test]
    fn settings_cache_hits_on_unchanged_file_and_invalidates_on_updates_and_disk_edits() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        let cache = SettingsCache::new(path.clone());

        assert_eq!(cache.get(), Settings::default());
        assert!(read_lock(&cache.cached).is_some());

        let updated = cache
            .update(|s| {
                s.retention = settings::Retention::Days7;
                s.retention_notice_answered = true;
            })
            .unwrap();
        assert_eq!(cache.get(), updated);

        let saved = cache
            .save_preferences(Settings {
                asr_lang: "en".into(),
                automatic_notes: false,
                ..updated.clone()
            })
            .unwrap();
        assert!(saved.retention_notice_answered);
        assert_eq!(cache.get(), saved);

        Settings::update(&path, |s| s.retention = settings::Retention::Never).unwrap();
        assert_eq!(cache.get().retention, settings::Retention::Never);

        std::fs::remove_file(&path).unwrap();
        assert_eq!(cache.get(), Settings::default());
    }
}
