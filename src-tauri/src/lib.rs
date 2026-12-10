mod ai_client;
mod commands;
mod converter;
mod error;
mod extractor;
mod fs_tree;
mod img_opt;
mod settings;
mod triage;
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
            let undo_history_path = dir.join("triage_undo.json");
            let settings = settings::load(&settings_path);
            let ws_for_init = settings.workspace_dir.clone();
            app.manage(AppState {
                settings: Mutex::new(settings),
                settings_path,
                undo_history_path,
                office: Mutex::new(Box::new(win32_office::ExternalLauncher::default())),
            });
            // Tạo sẵn các thư mục con trong 1 tác vụ một-lần (chạy 5ms rồi kết thúc hẳn, không chặn hiển thị cửa sổ lúc mở app)
            tauri::async_runtime::spawn_blocking(move || {
                let _ = fs_tree::ensure_workspace(Path::new(&ws_for_init));
            });
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            commands::get_settings,
            commands::save_settings,
            commands::test_ai_connection,
            commands::list_roots,
            commands::list_dir,
            commands::search_files_global,
            commands::create_file,
            commands::create_dir,
            commands::read_text_file,
            commands::write_text_file,
            commands::save_note,
            commands::office_open,
            commands::office_close,
            commands::open_external_url,
            commands::scan_triage_inbox,
            commands::apply_triage_moves,
            commands::list_undo_history,
            commands::undo_triage_move,
            commands::export_office_to_pdf,
            commands::preview_convert_to_office,
            commands::save_structured_as_office,
            commands::ask_ai,
            commands::search_gov_web,
        ])
        .run(tauri::generate_context!())
        .expect("Lỗi khi chạy ứng dụng Tauri");
}
