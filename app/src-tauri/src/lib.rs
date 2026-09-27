pub mod export;
pub mod jobs;
pub mod library;
pub mod recorder;

pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .run(tauri::generate_context!())
        .expect("error while running the app");
}
