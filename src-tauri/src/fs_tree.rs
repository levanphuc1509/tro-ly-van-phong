//! Duyệt thư mục + đọc/ghi an toàn. Mọi đường dẫn từ UI đều phải đi qua `resolve_inside`
//! để không thoát ra ngoài thư mục làm việc (chặn `..`, symlink, ổ đĩa khác).

use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};

use serde::Serialize;

use crate::error::{AppError, Result};
use crate::extractor;

pub const NOTES_DIR: &str = "04_GhiChu_Va_DoiChieu";
pub const WORKSPACE_SUBDIRS: [&str; 5] = [
    "01_VanBan_Luat",
    "02_TaiLieu_ThamKhao",
    "03_Ban_DuThao",
    "04_GhiChu_Va_DoiChieu",
    "05_Ban_SaoLuu",
];
const MAX_READ_BYTES: u64 = 5 * 1024 * 1024;
const EDITABLE_EXT: [&str; 2] = ["txt", "md"];

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Node {
    pub name: String,
    pub path: String,
    pub is_dir: bool,
    pub ext: String,
    /// Có thể dùng làm nguồn cho AI (extractor hỗ trợ)
    pub supported: bool,
}

pub fn ext_of(path: &Path) -> String {
    path.extension()
        .and_then(|e| e.to_str())
        .map(|e| e.to_lowercase())
        .unwrap_or_default()
}

pub fn ensure_workspace(root: &Path) -> Result<()> {
    for sub in WORKSPACE_SUBDIRS {
        fs::create_dir_all(root.join(sub))?;
    }
    Ok(())
}

/// Chuẩn hoá và kiểm tra `target` nằm trong `root`. Hỗ trợ cả đường dẫn chưa tồn tại
/// (kiểm tra thư mục cha).
pub fn resolve_inside(root: &Path, target: &Path) -> Result<PathBuf> {
    let root_c = dunce::canonicalize(root)?;
    let candidate = if target.exists() {
        dunce::canonicalize(target)?
    } else {
        let parent = target.parent().ok_or_else(|| AppError::msg("Đường dẫn không hợp lệ"))?;
        let name = target.file_name().ok_or_else(|| AppError::msg("Đường dẫn không hợp lệ"))?;
        dunce::canonicalize(parent)?.join(name)
    };
    if candidate.starts_with(&root_c) {
        Ok(candidate)
    } else {
        Err(AppError::msg("Đường dẫn nằm ngoài thư mục làm việc"))
    }
}

#[cfg(windows)]
fn is_hidden(meta: &fs::Metadata) -> bool {
    use std::os::windows::fs::MetadataExt;
    meta.file_attributes() & 0x2 != 0 // FILE_ATTRIBUTE_HIDDEN
}
#[cfg(not(windows))]
fn is_hidden(_: &fs::Metadata) -> bool {
    false
}

/// Liệt kê MỘT cấp thư mục (tải lười khi người dùng mở nhánh).
pub fn list_dir(root: &Path, dir: &Path) -> Result<Vec<Node>> {
    let dir = resolve_inside(root, dir)?;
    let mut nodes = Vec::new();
    for entry in fs::read_dir(&dir)? {
        let entry = entry?;
        let name = entry.file_name().to_string_lossy().into_owned();
        if name.starts_with('.') || name.starts_with("~$") {
            continue; // file ẩn / file tạm của Office
        }
        let Ok(meta) = entry.metadata() else { continue };
        if is_hidden(&meta) {
            continue;
        }
        let is_dir = meta.is_dir();
        let path = entry.path();
        let ext = if is_dir { String::new() } else { ext_of(&path) };
        nodes.push(Node {
            supported: !is_dir && extractor::is_supported(&ext),
            path: path.to_string_lossy().into_owned(),
            name,
            is_dir,
            ext,
        });
    }
    nodes.sort_by(|a, b| {
        b.is_dir
            .cmp(&a.is_dir)
            .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
    });
    Ok(nodes)
}

/// Giữ nguyên chữ tiếng Việt, chỉ thay các ký tự Windows cấm.
pub fn sanitize_name(raw: &str) -> Result<String> {
    let replaced: String = raw
        .trim()
        .chars()
        .map(|c| if "\\/:*?\"<>|".contains(c) || c.is_control() { '_' } else { c })
        .collect();
    let cleaned: String = replaced
        .trim_matches(|c: char| c == '.' || c == ' ')
        .chars()
        .take(120)
        .collect();
    if cleaned.is_empty() {
        return Err(AppError::msg("Tên không hợp lệ"));
    }
    const RESERVED: [&str; 8] = ["CON", "PRN", "AUX", "NUL", "COM1", "COM2", "LPT1", "LPT2"];
    let stem = cleaned.split('.').next().unwrap_or("").to_uppercase();
    if RESERVED.contains(&stem.as_str()) {
        return Err(AppError::msg("Tên này bị Windows dành riêng, hãy chọn tên khác"));
    }
    Ok(cleaned)
}

pub fn create_file(root: &Path, parent: &Path, name: &str) -> Result<PathBuf> {
    let mut name = sanitize_name(name)?;
    if Path::new(&name).extension().is_none() {
        name.push_str(".md");
    }
    let target = resolve_inside(root, &parent.join(name))?;
    OpenOptions::new().write(true).create_new(true).open(&target).map_err(|e| {
        if e.kind() == std::io::ErrorKind::AlreadyExists {
            AppError::msg("File đã tồn tại")
        } else {
            e.into()
        }
    })?;
    Ok(target)
}

pub fn create_dir(root: &Path, parent: &Path, name: &str) -> Result<PathBuf> {
    let name = sanitize_name(name)?;
    let target = resolve_inside(root, &parent.join(name))?;
    fs::create_dir(&target)?;
    Ok(target)
}

pub fn read_text(root: &Path, path: &Path) -> Result<String> {
    let path = resolve_inside(root, path)?;
    if fs::metadata(&path)?.len() > MAX_READ_BYTES {
        return Err(AppError::msg("File quá lớn để mở trong trình soạn thảo (tối đa 5 MB)"));
    }
    Ok(extractor::read_utf8(&path)?)
}

/// Chỉ cho phép ghi đè file văn bản thuần mà người dùng đang soạn (.txt, .md).
pub fn write_text(root: &Path, path: &Path, content: &str) -> Result<()> {
    let path = resolve_inside(root, path)?;
    if !EDITABLE_EXT.contains(&ext_of(&path).as_str()) {
        return Err(AppError::msg("Chỉ được lưu trực tiếp file .txt hoặc .md"));
    }
    fs::write(path, content)?;
    Ok(())
}

/// Lưu câu trả lời AI thành file MỚI trong `Ghi chú đã lưu` (không bao giờ ghi đè).
pub fn save_note(root: &Path, title: &str, content: &str) -> Result<PathBuf> {
    let dir = root.join(NOTES_DIR);
    fs::create_dir_all(&dir)?;
    let base = sanitize_name(title).unwrap_or_else(|_| "Ghi chú".into());
    let stamp = chrono::Local::now().format("%Y%m%d-%H%M%S");
    for n in 0..100 {
        let file = if n == 0 {
            format!("{base} {stamp}.md")
        } else {
            format!("{base} {stamp} ({n}).md")
        };
        let path = dir.join(file);
        match OpenOptions::new().write(true).create_new(true).open(&path) {
            Ok(mut f) => {
                f.write_all(content.as_bytes())?;
                return Ok(path);
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e.into()),
        }
    }
    Err(AppError::msg("Không tạo được tên ghi chú duy nhất"))
}
