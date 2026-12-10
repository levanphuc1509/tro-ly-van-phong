//! Duyệt đa thư mục + đọc/ghi an toàn. Mọi đường dẫn từ UI đều phải đi qua `resolve_allowed`
//! (nằm trong thư mục làm việc chính hoặc các thư mục người dùng đã gắn như Downloads, Zalo, Desktop).

use std::fs::{self, File, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};

use serde::Serialize;

use crate::error::{AppError, Result};
use crate::extractor;
use crate::settings::Settings;
use crate::triage;

pub const NOTES_DIR: &str = "04_GhiChu_Va_DoiChieu";
pub const WORKSPACE_SUBDIRS: [&str; 6] = [
    "01_VanBan_Luat",
    "02_TaiLieu_ThamKhao",
    "03_Ban_DuThao",
    "04_GhiChu_Va_DoiChieu",
    "05_Ban_SaoLuu",
    "06_KetQua_ChuyenDoi",
];
const MAX_READ_BYTES: u64 = 5 * 1024 * 1024;
const EDITABLE_EXT: [&str; 2] = ["txt", "md"];

#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct RootEntry {
    pub label: String,
    pub path: String,
    pub is_primary: bool,
}

#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct Node {
    pub name: String,
    pub path: String,
    pub is_dir: bool,
    pub ext: String,
    /// Có thể dùng làm nguồn cho AI (extractor hỗ trợ)
    pub supported: bool,
    /// Có thể chuyển đổi định dạng (ảnh/PDF/Word/Excel)
    pub convertible: bool,
    /// Cảnh báo nghi ngờ văn bản mật từ tên file (quét siêu nhanh 0ms)
    pub secret_hint: Option<String>,
}

/// Mở file ở chế độ chia sẻ hoàn toàn (`FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE`)
/// để đọc mượt ngay cả khi Microsoft Word / Excel đang mở chính file đó!
#[cfg(windows)]
pub fn open_shared_read(path: &Path) -> Result<File> {
    use std::os::windows::fs::OpenOptionsExt;
    Ok(OpenOptions::new()
        .read(true)
        .share_mode(0x00000001 | 0x00000002 | 0x00000004)
        .open(path)?)
}

#[cfg(not(windows))]
pub fn open_shared_read(path: &Path) -> Result<File> {
    Ok(File::open(path)?)
}

/// Sao chép một file đang mở trong Word/Excel ra file tạm an toàn.
pub fn copy_shared(src: &Path, dst: &Path) -> Result<()> {
    let mut r = open_shared_read(src)?;
    let mut w = File::create(dst)?;
    std::io::copy(&mut r, &mut w)?;
    Ok(())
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

pub fn allowed_roots(settings: &Settings) -> Vec<RootEntry> {
    let mut out = vec![RootEntry {
        label: "📂 Hồ sơ công việc chính".into(),
        path: settings.workspace_dir.clone(),
        is_primary: true,
    }];
    for ex in &settings.extra_dirs {
        let p = ex.path.trim();
        if !p.is_empty() && Path::new(p).exists() {
            out.push(RootEntry {
                label: ex.label.clone(),
                path: p.to_string(),
                is_primary: false,
            });
        }
    }
    out
}

/// Chuẩn hoá và kiểm tra `target` nằm trong `root` đơn lẻ.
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
        Err(AppError::msg("Đường dẫn nằm ngoài thư mục cho phép"))
    }
}

/// Kiểm tra `target` nằm trong BẤT KỲ thư mục nào đã được người dùng gắn trong Settings.
pub fn resolve_allowed(settings: &Settings, target: &Path) -> Result<PathBuf> {
    for r in allowed_roots(settings) {
        let rp = Path::new(&r.path);
        if rp.exists() {
            if let Ok(ok) = resolve_inside(rp, target) {
                return Ok(ok);
            }
        }
    }
    Err(AppError::msg(
        "Tệp này nằm ngoài các thư mục đã gắn. Hãy thêm thư mục trong mục Cài đặt nếu muốn truy cập.",
    ))
}

#[cfg(windows)]
pub fn is_hidden(meta: &fs::Metadata) -> bool {
    use std::os::windows::fs::MetadataExt;
    meta.file_attributes() & 0x2 != 0 // FILE_ATTRIBUTE_HIDDEN
}
#[cfg(not(windows))]
pub fn is_hidden(_: &fs::Metadata) -> bool {
    false
}

/// Liệt kê MỘT cấp thư mục (tải lười khi người dùng mở nhánh).
pub fn list_dir(settings: &Settings, dir: &Path) -> Result<Vec<Node>> {
    let dir = resolve_allowed(settings, dir)?;
    let mut nodes = Vec::new();
    for entry in fs::read_dir(&dir)? {
        let entry = entry?;
        let name = entry.file_name().to_string_lossy().into_owned();
        if name.starts_with('.') || name.starts_with("~$") {
            continue;
        }
        let Ok(meta) = entry.metadata() else { continue };
        if is_hidden(&meta) {
            continue;
        }
        let is_dir = meta.is_dir();
        let path = entry.path();
        let ext = if is_dir { String::new() } else { ext_of(&path) };
        let supported = !is_dir && extractor::is_supported(&ext);
        let convertible = !is_dir
            && (extractor::is_convertible_image(&ext)
                || matches!(ext.as_str(), "pdf" | "docx" | "doc" | "xlsx" | "xls"));
        let secret_hint = if is_dir { None } else { triage::detect_secret_in_text(&name) };
        nodes.push(Node {
            supported,
            convertible,
            secret_hint,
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

/// Tìm kiếm nhanh file trên TẤT CẢ các thư mục đã gắn (giới hạn độ sâu & số lượng để CPU Celeron nhẹ tuyệt đối).
pub fn search_files(settings: &Settings, query: &str, max_results: usize) -> Vec<Node> {
    let q = normalize_vi(query);
    if q.is_empty() {
        return Vec::new();
    }
    let tokens: Vec<&str> = q.split_whitespace().collect();
    let mut results = Vec::new();
    let mut visited_dirs: usize = 0;
    const MAX_DIRS: usize = 1_500;
    const MAX_DEPTH: usize = 5;

    for r in allowed_roots(settings) {
        let root_path = PathBuf::from(&r.path);
        if !root_path.exists() {
            continue;
        }
        let mut stack = vec![(root_path, 0usize)];
        while let Some((dir, depth)) = stack.pop() {
            if results.len() >= max_results || visited_dirs >= MAX_DIRS {
                break;
            }
            visited_dirs += 1;
            let Ok(rd) = fs::read_dir(&dir) else { continue };
            for entry in rd.flatten() {
                if results.len() >= max_results {
                    break;
                }
                let name = entry.file_name().to_string_lossy().into_owned();
                if name.starts_with('.') || name.starts_with("~$") || name.eq_ignore_ascii_case("node_modules") {
                    continue;
                }
                let Ok(meta) = entry.metadata() else { continue };
                if is_hidden(&meta) {
                    continue;
                }
                let path = entry.path();
                let is_dir = meta.is_dir();
                let norm_name = normalize_vi(&name);
                if tokens.iter().all(|tk| norm_name.contains(tk)) {
                    let ext = if is_dir { String::new() } else { ext_of(&path) };
                    results.push(Node {
                        supported: !is_dir && extractor::is_supported(&ext),
                        convertible: !is_dir
                            && (extractor::is_convertible_image(&ext)
                                || matches!(ext.as_str(), "pdf" | "docx" | "doc" | "xlsx" | "xls")),
                        secret_hint: if is_dir { None } else { triage::detect_secret_in_text(&name) },
                        path: path.to_string_lossy().into_owned(),
                        name: name.clone(),
                        is_dir,
                        ext,
                    });
                }
                if is_dir && depth < MAX_DEPTH {
                    stack.push((path, depth + 1));
                }
            }
        }
    }
    results
}

/// Hỗ trợ tìm kiếm cả có dấu lẫn không dấu (VD: gõ "bao cao" vẫn ra "Báo cáo tháng 12.docx").
pub fn normalize_vi(s: &str) -> String {
    s.chars()
        .map(|c| match c {
            'à' | 'á' | 'ạ' | 'ả' | 'ã' | 'â' | 'ầ' | 'ấ' | 'ậ' | 'ẩ' | 'ẫ' | 'ă' | 'ằ' | 'ắ' | 'ặ' | 'ẳ' | 'ẵ'
            | 'À' | 'Á' | 'Ạ' | 'Ả' | 'Ã' | 'Â' | 'Ầ' | 'Ấ' | 'Ậ' | 'Ẩ' | 'Ẫ' | 'Ă' | 'Ằ' | 'Ắ' | 'Ặ' | 'Ẳ' | 'Ẵ' => 'a',
            'è' | 'é' | 'ẹ' | 'ẻ' | 'ẽ' | 'ê' | 'ề' | 'ế' | 'ệ' | 'ể' | 'ễ'
            | 'È' | 'É' | 'Ẹ' | 'Ẻ' | 'Ẽ' | 'Ê' | 'Ề' | 'Ế' | 'Ệ' | 'Ể' | 'Ễ' => 'e',
            'ì' | 'í' | 'ị' | 'ỉ' | 'ĩ' | 'Ì' | 'Í' | 'Ị' | 'Ỉ' | 'Ĩ' => 'i',
            'ò' | 'ó' | 'ọ' | 'ỏ' | 'õ' | 'ô' | 'ồ' | 'ố' | 'ộ' | 'ổ' | 'ỗ' | 'ơ' | 'ờ' | 'ớ' | 'ợ' | 'ở' | 'ỡ'
            | 'Ò' | 'Ó' | 'Ọ' | 'Ỏ' | 'Õ' | 'Ô' | 'Ồ' | 'Ố' | 'Ộ' | 'Ổ' | 'Ỗ' | 'Ơ' | 'Ờ' | 'Ớ' | 'Ợ' | 'Ở' | 'Ỡ' => 'o',
            'ù' | 'ú' | 'ụ' | 'ủ' | 'ũ' | 'ư' | 'ừ' | 'ứ' | 'ự' | 'ử' | 'ữ'
            | 'Ù' | 'Ú' | 'Ụ' | 'Ủ' | 'Ũ' | 'Ư' | 'Ừ' | 'Ứ' | 'Ự' | 'Ử' | 'Ữ' => 'u',
            'ỳ' | 'ý' | 'ỵ' | 'ỷ' | 'ỹ' | 'Ỳ' | 'Ý' | 'Ỵ' | 'Ỷ' | 'Ỹ' => 'y',
            'đ' | 'Đ' => 'd',
            '_' | '-' | '.' => ' ',
            other => other.to_ascii_lowercase(),
        })
        .collect()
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

pub fn create_file(settings: &Settings, parent: &Path, name: &str) -> Result<PathBuf> {
    let mut name = sanitize_name(name)?;
    if Path::new(&name).extension().is_none() {
        name.push_str(".md");
    }
    let target = resolve_allowed(settings, &parent.join(name))?;
    OpenOptions::new().write(true).create_new(true).open(&target).map_err(|e| {
        if e.kind() == std::io::ErrorKind::AlreadyExists {
            AppError::msg("File đã tồn tại")
        } else {
            e.into()
        }
    })?;
    Ok(target)
}

pub fn create_dir(settings: &Settings, parent: &Path, name: &str) -> Result<PathBuf> {
    let name = sanitize_name(name)?;
    let target = resolve_allowed(settings, &parent.join(name))?;
    fs::create_dir(&target)?;
    Ok(target)
}

pub fn read_text(settings: &Settings, path: &Path) -> Result<String> {
    let path = resolve_allowed(settings, path)?;
    if fs::metadata(&path)?.len() > MAX_READ_BYTES {
        return Err(AppError::msg("File quá lớn để mở trong trình soạn thảo (tối đa 5 MB)"));
    }
    Ok(extractor::read_utf8(&path)?)
}

/// Chỉ cho phép ghi đè file văn bản thuần mà người dùng đang soạn (.txt, .md).
pub fn write_text(settings: &Settings, path: &Path, content: &str) -> Result<()> {
    let path = resolve_allowed(settings, path)?;
    if !EDITABLE_EXT.contains(&ext_of(&path).as_str()) {
        return Err(AppError::msg("Chỉ được lưu trực tiếp file .txt hoặc .md"));
    }
    fs::write(path, content)?;
    Ok(())
}

/// Lưu câu trả lời AI thành file MỚI trong `04_GhiChu_Va_DoiChieu` (không bao giờ ghi đè).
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
