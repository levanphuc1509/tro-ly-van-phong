use std::path::{Path, PathBuf};
use std::sync::Mutex;

use serde::Serialize;
use tauri::State;

use crate::ai_client::{self, Answer};
use crate::converter::{self, StructuredDoc};
use crate::error::{AppError, Result};
use crate::extractor;
use crate::fs_tree::{self, Node, RootEntry};
use crate::img_opt;
use crate::settings::{self, Settings};
use crate::triage::{self, MovePlan, TriageItem, UndoRecord};
use crate::win32_office::{OfficeTabInfo, OfficeTabManager};

pub struct AppState {
    pub settings: Mutex<Settings>,
    pub settings_path: PathBuf,
    pub undo_history_path: PathBuf,
    pub office: Mutex<Box<dyn OfficeTabManager>>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ConvertPreviewResponse {
    pub source_path: String,
    pub source_name: String,
    pub source_ext: String,
    /// Ảnh preview đã nén dạng data URL để hiển thị đối chiếu 2 bên ngay trên giao diện
    pub preview_data_url: Option<String>,
    pub structured: StructuredDoc,
}

#[tauri::command]
pub fn get_settings(state: State<'_, AppState>) -> Settings {
    state.settings.lock().unwrap().clone()
}

#[tauri::command]
pub fn save_settings(state: State<'_, AppState>, settings: Settings) -> Result<Settings> {
    if settings.workspace_dir.trim().is_empty() {
        return Err(AppError::msg("Hãy chọn thư mục hồ sơ làm việc chính"));
    }
    fs_tree::ensure_workspace(Path::new(&settings.workspace_dir))?;
    settings::save(&state.settings_path, &settings)?;
    *state.settings.lock().unwrap() = settings.clone();
    Ok(settings)
}

#[tauri::command]
pub async fn test_ai_connection(settings: Settings) -> Result<String> {
    ai_client::test_connection(&settings).await
}

#[tauri::command]
pub fn list_roots(state: State<'_, AppState>) -> Vec<RootEntry> {
    let cfg = state.settings.lock().unwrap().clone();
    fs_tree::allowed_roots(&cfg)
}

#[tauri::command]
pub async fn list_dir(state: State<'_, AppState>, path: Option<String>) -> Result<Vec<Node>> {
    let cfg = state.settings.lock().unwrap().clone();
    let dir = path.map(PathBuf::from).unwrap_or_else(|| PathBuf::from(&cfg.workspace_dir));
    // Đọc thư mục ở luồng I/O riêng rồi dừng hẳn (0% CPU khi nghỉ), không làm khựng cửa sổ lúc mới mở
    tauri::async_runtime::spawn_blocking(move || fs_tree::list_dir(&cfg, &dir))
        .await
        .map_err(|e| AppError::msg(e.to_string()))?
}

#[tauri::command]
pub async fn search_files_global(state: State<'_, AppState>, query: String) -> Result<Vec<Node>> {
    let cfg = state.settings.lock().unwrap().clone();
    tauri::async_runtime::spawn_blocking(move || fs_tree::search_files(&cfg, &query, 60))
        .await
        .map_err(|e| AppError::msg(e.to_string()))
}

#[tauri::command]
pub fn create_file(state: State<'_, AppState>, parent: String, name: String) -> Result<String> {
    let cfg = state.settings.lock().unwrap().clone();
    Ok(fs_tree::create_file(&cfg, Path::new(&parent), &name)?.to_string_lossy().into_owned())
}

#[tauri::command]
pub fn create_dir(state: State<'_, AppState>, parent: String, name: String) -> Result<String> {
    let cfg = state.settings.lock().unwrap().clone();
    Ok(fs_tree::create_dir(&cfg, Path::new(&parent), &name)?.to_string_lossy().into_owned())
}

#[tauri::command]
pub fn read_text_file(state: State<'_, AppState>, path: String) -> Result<String> {
    let cfg = state.settings.lock().unwrap().clone();
    fs_tree::read_text(&cfg, Path::new(&path))
}

#[tauri::command]
pub fn write_text_file(state: State<'_, AppState>, path: String, content: String) -> Result<()> {
    let cfg = state.settings.lock().unwrap().clone();
    fs_tree::write_text(&cfg, Path::new(&path), &content)
}

#[tauri::command]
pub fn save_note(state: State<'_, AppState>, title: String, content: String) -> Result<String> {
    let root = PathBuf::from(state.settings.lock().unwrap().workspace_dir.clone());
    Ok(fs_tree::save_note(&root, &title, &content)?.to_string_lossy().into_owned())
}

#[tauri::command]
pub fn office_open(state: State<'_, AppState>, path: String) -> Result<OfficeTabInfo> {
    let cfg = state.settings.lock().unwrap().clone();
    let safe = fs_tree::resolve_allowed(&cfg, Path::new(&path))?;
    state.office.lock().unwrap().open(&safe)
}

#[tauri::command]
pub fn office_close(state: State<'_, AppState>, id: String) -> Result<()> {
    state.office.lock().unwrap().close(&id)
}

#[tauri::command]
pub fn open_external_url(url: String) -> Result<()> {
    if !url.starts_with("https://") && !url.starts_with("http://") {
        return Err(AppError::msg("Chỉ cho phép mở đường dẫn web hợp lệ (http/https)"));
    }
    open::that(&url).map_err(|e| AppError::msg(format!("Không mở được trình duyệt: {e}")))
}

// ---------- Trụ cột 2: Lọc Văn bản Mật Offline & Phân loại kèm Hoàn tác ----------

#[tauri::command]
pub async fn scan_triage_inbox(state: State<'_, AppState>) -> Result<Vec<TriageItem>> {
    let cfg = state.settings.lock().unwrap().clone();
    tauri::async_runtime::spawn_blocking(move || triage::scan_inbox_offline(&cfg))
        .await
        .map_err(|e| AppError::msg(e.to_string()))
}

#[tauri::command]
pub async fn apply_triage_moves(state: State<'_, AppState>, plans: Vec<MovePlan>) -> Result<Vec<UndoRecord>> {
    let cfg = state.settings.lock().unwrap().clone();
    let hist_path = state.undo_history_path.clone();
    tauri::async_runtime::spawn_blocking(move || triage::apply_moves(&cfg, &plans, &hist_path))
        .await
        .map_err(|e| AppError::msg(e.to_string()))?
}

#[tauri::command]
pub fn list_undo_history(state: State<'_, AppState>) -> Vec<UndoRecord> {
    triage::load_history(&state.undo_history_path)
}

#[tauri::command]
pub fn undo_triage_move(state: State<'_, AppState>, id: String) -> Result<UndoRecord> {
    triage::undo_move(&id, &state.undo_history_path)
}

// ---------- Trụ cột 3: Nén Ảnh & Chuyển đổi Ảnh / PDF <-> Word / Excel ----------

#[tauri::command]
pub async fn export_office_to_pdf(state: State<'_, AppState>, path: String) -> Result<String> {
    let cfg = state.settings.lock().unwrap().clone();
    let safe = fs_tree::resolve_allowed(&cfg, Path::new(&path))?;
    let out_dir = PathBuf::from(&cfg.workspace_dir).join("06_KetQua_ChuyenDoi");
    let pdf = tauri::async_runtime::spawn_blocking(move || converter::office_to_pdf(&safe, &out_dir))
        .await
        .map_err(|e| AppError::msg(e.to_string()))??;
    Ok(pdf.to_string_lossy().into_owned())
}

#[tauri::command]
pub async fn preview_convert_to_office(
    state: State<'_, AppState>,
    path: String,
    allow_override_secret: bool,
) -> Result<ConvertPreviewResponse> {
    let cfg = state.settings.lock().unwrap().clone();
    let safe = fs_tree::resolve_allowed(&cfg, Path::new(&path))?;
    let name = safe.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let ext = fs_tree::ext_of(&safe);

    // Chốt chặn văn bản mật Offline trước khi gửi ảnh/PDF lên Cloud Vision
    if !allow_override_secret {
        let p_check = safe.clone();
        if let Some(reason) = tauri::async_runtime::spawn_blocking(move || triage::check_file_secret_offline(&p_check))
            .await
            .map_err(|e| AppError::msg(e.to_string()))?
        {
            return Err(AppError::msg(format!(
                "🔒 ĐÃ CHẶN TỰ ĐỘNG ĐỂ BẢO MẬT: Phát hiện dấu hiệu nhạy cảm ({reason}). Ứng dụng không gửi tệp này lên AI."
            )));
        }
    }

    if ext == "pdf" {
        let p_pdf = safe.clone();
        let structured = tauri::async_runtime::spawn_blocking(move || converter::digital_pdf_to_structured(&p_pdf))
            .await
            .map_err(|e| AppError::msg(e.to_string()))??;
        return Ok(ConvertPreviewResponse {
            source_path: safe.to_string_lossy().into_owned(),
            source_name: name,
            source_ext: ext,
            preview_data_url: None,
            structured,
        });
    }

    if extractor::is_convertible_image(&ext) {
        let p_img = safe.clone();
        let opt = tauri::async_runtime::spawn_blocking(move || img_opt::optimize_for_vision(&p_img))
            .await
            .map_err(|e| AppError::msg(e.to_string()))??;
        let data_url = format!("data:{};base64,{}", opt.mime, opt.base64_data);
        let structured = ai_client::extract_image_to_structured(&cfg, &opt, &name).await?;
        return Ok(ConvertPreviewResponse {
            source_path: safe.to_string_lossy().into_owned(),
            source_name: name,
            source_ext: ext,
            preview_data_url: Some(data_url),
            structured,
        });
    }

    Err(AppError::msg(
        "Định dạng này chưa hỗ trợ bóc tách sang Word/Excel (hãy chọn file Ảnh chụp .jpg/.png/.webp hoặc file .pdf)",
    ))
}

#[tauri::command]
pub async fn save_structured_as_office(
    state: State<'_, AppState>,
    structured: StructuredDoc,
    target_format: String,
    desired_name: String,
) -> Result<String> {
    let cfg = state.settings.lock().unwrap().clone();
    let out_dir = PathBuf::from(&cfg.workspace_dir).join("06_KetQua_ChuyenDoi");
    let out = tauri::async_runtime::spawn_blocking(move || match target_format.as_str() {
        "docx" => converter::write_docx(&structured, &out_dir, &desired_name),
        "xlsx" => converter::write_xlsx(&structured, &out_dir, &desired_name),
        _ => Err(AppError::msg("Định dạng đích không hợp lệ (chỉ nhận docx hoặc xlsx)")),
    })
    .await
    .map_err(|e| AppError::msg(e.to_string()))??;
    Ok(out.to_string_lossy().into_owned())
}

// ---------- Trụ cột 4: Hỏi đáp chống bịa đặt & Tra cứu Web Nhà nước ----------

#[tauri::command]
pub async fn ask_ai(
    state: State<'_, AppState>,
    action: String,
    question: String,
    source_paths: Vec<String>,
) -> Result<Answer> {
    let settings = state.settings.lock().unwrap().clone();

    let mut sources = Vec::new();
    let mut warnings = Vec::new();
    for p in source_paths {
        let safe = fs_tree::resolve_allowed(&settings, Path::new(&p))?;
        let name = safe.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();

        // Chốt chặn Văn bản Mật Offline trước khi trích xuất gửi lên AI
        let safe_check = safe.clone();
        if let Some(secret_reason) =
            tauri::async_runtime::spawn_blocking(move || triage::check_file_secret_offline(&safe_check))
                .await
                .map_err(|e| AppError::msg(e.to_string()))?
        {
            warnings.push(format!(
                "🔒 Đã tự động khoá không gửi “{name}” lên AI vì phát hiện dấu hiệu nhạy cảm ({secret_reason})."
            ));
            continue;
        }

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
            "Hãy tick chọn ít nhất một tài liệu ở cột bên trái để AI đọc".to_string()
        } else {
            warnings.join("\n")
        }));
    }
    let mut answer = ai_client::ask(&settings, &action, &question, &sources).await?;
    answer.warnings.extend(warnings);
    Ok(answer)
}

#[tauri::command]
pub async fn search_gov_web(state: State<'_, AppState>, question: String) -> Result<Answer> {
    let settings = state.settings.lock().unwrap().clone();
    ai_client::search_official_gov(&settings, &question).await
}
