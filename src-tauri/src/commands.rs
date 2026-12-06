use std::path::{Path, PathBuf};
use std::sync::Mutex;

use tauri::State;

use crate::ai_client::{self, Answer};
use crate::error::{AppError, Result};
use crate::extractor;
use crate::fs_tree::{self, Node};
use crate::settings::{self, Settings};
use crate::win32_office::{OfficeTabInfo, OfficeTabManager};

pub struct AppState {
    pub settings: Mutex<Settings>,
    pub settings_path: PathBuf,
    pub office: Mutex<Box<dyn OfficeTabManager>>,
}

fn root_of(state: &AppState) -> PathBuf {
    PathBuf::from(state.settings.lock().unwrap().workspace_dir.clone())
}

#[tauri::command]
pub fn get_settings(state: State<'_, AppState>) -> Settings {
    state.settings.lock().unwrap().clone()
}

#[tauri::command]
pub fn save_settings(state: State<'_, AppState>, settings: Settings) -> Result<Settings> {
    if settings.workspace_dir.trim().is_empty() {
        return Err(AppError::msg("Hãy chọn thư mục làm việc"));
    }
    fs_tree::ensure_workspace(Path::new(&settings.workspace_dir))?;
    settings::save(&state.settings_path, &settings)?;
    *state.settings.lock().unwrap() = settings.clone();
    Ok(settings)
}

#[tauri::command]
pub fn list_dir(state: State<'_, AppState>, path: Option<String>) -> Result<Vec<Node>> {
    let root = root_of(&state);
    let dir = path.map(PathBuf::from).unwrap_or_else(|| root.clone());
    fs_tree::list_dir(&root, &dir)
}

#[tauri::command]
pub fn create_file(state: State<'_, AppState>, parent: String, name: String) -> Result<String> {
    let root = root_of(&state);
    Ok(fs_tree::create_file(&root, Path::new(&parent), &name)?.to_string_lossy().into_owned())
}

#[tauri::command]
pub fn create_dir(state: State<'_, AppState>, parent: String, name: String) -> Result<String> {
    let root = root_of(&state);
    Ok(fs_tree::create_dir(&root, Path::new(&parent), &name)?.to_string_lossy().into_owned())
}

#[tauri::command]
pub fn read_text_file(state: State<'_, AppState>, path: String) -> Result<String> {
    fs_tree::read_text(&root_of(&state), Path::new(&path))
}

#[tauri::command]
pub fn write_text_file(state: State<'_, AppState>, path: String, content: String) -> Result<()> {
    fs_tree::write_text(&root_of(&state), Path::new(&path), &content)
}

#[tauri::command]
pub fn save_note(state: State<'_, AppState>, title: String, content: String) -> Result<String> {
    Ok(fs_tree::save_note(&root_of(&state), &title, &content)?.to_string_lossy().into_owned())
}

#[tauri::command]
pub fn office_open(state: State<'_, AppState>, path: String) -> Result<OfficeTabInfo> {
    let safe = fs_tree::resolve_inside(&root_of(&state), Path::new(&path))?;
    state.office.lock().unwrap().open(&safe)
}

#[tauri::command]
pub fn office_close(state: State<'_, AppState>, id: String) -> Result<()> {
    state.office.lock().unwrap().close(&id)
}

#[tauri::command]
pub async fn ask_ai(
    state: State<'_, AppState>,
    action: String,
    question: String,
    source_paths: Vec<String>,
) -> Result<Answer> {
    let settings = state.settings.lock().unwrap().clone();
    let root = PathBuf::from(&settings.workspace_dir);

    let mut sources = Vec::new();
    let mut warnings = Vec::new();
    for p in source_paths {
        let safe = fs_tree::resolve_inside(&root, Path::new(&p))?;
        let name = safe.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        // Trích xuất là việc nặng CPU/IO -> chạy ở luồng riêng, không làm đứng giao diện.
        let res = tauri::async_runtime::spawn_blocking(move || extractor::extract(&safe))
            .await
            .map_err(|e| AppError::msg(e.to_string()))?;
        match res {
            Ok(x) => sources.push(x),
            Err(e) => warnings.push(format!("Bỏ qua {name}: {e}")),
        }
    }
    if sources.is_empty() {
        return Err(AppError::msg(if warnings.is_empty() {
            "Hãy tick chọn ít nhất một file làm nguồn".to_string()
        } else {
            warnings.join("\n")
        }));
    }
    let mut answer = ai_client::ask(&settings, &action, &question, &sources).await?;
    answer.warnings.extend(warnings);
    Ok(answer)
}
