mod ai_client;
mod commands;
mod error;
mod extractor;
mod fs_tree;
mod settings;
mod win32_office;

use std::{fs, path::Path, sync::Mutex};

use tauri::Manager;

use commands::AppState;

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .setup(|app| {
            let dir = app.path().app_config_dir()?;
            fs::create_dir_all(&dir)?;
            let settings_path = dir.join("settings.json");
            let settings = settings::load(&settings_path);
            fs_tree::ensure_workspace(Path::new(&settings.workspace_dir))?;
            app.manage(AppState {
                settings: Mutex::new(settings),
                settings_path,
                office: Mutex::new(Box::new(win32_office::ExternalLauncher::default())),
            });
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            commands::get_settings,
            commands::save_settings,
            commands::list_dir,
            commands::create_file,
            commands::create_dir,
            commands::read_text_file,
            commands::write_text_file,
            commands::save_note,
            commands::office_open,
            commands::office_close,
            commands::ask_ai,
        ])
        .run(tauri::generate_context!())
        .expect("Lỗi khi chạy ứng dụng Tauri");
}
