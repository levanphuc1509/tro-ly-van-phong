//! Bộ lọc Văn bản Mật 100% Offline & Hộp thư chờ duyệt phân loại (Human-in-the-loop) kèm Hoàn tác (Undo).
//! Tuyệt đối KHÔNG gửi bất kỳ nội dung nào ra ngoài internet trong bước quét sơ bộ này.

use std::fs;
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

use serde::{Deserialize, Serialize};

use crate::error::{AppError, Result};
use crate::extractor;
use crate::fs_tree::{ext_of, is_hidden, normalize_vi, resolve_allowed, sanitize_name};
use crate::settings::Settings;

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct TriageItem {
    pub path: String,
    pub file_name: String,
    pub source_label: String,
    pub ext: String,
    pub size_kb: u64,
    pub modified_str: String,
    /// Nếu phát hiện dấu hiệu Mật / Nhạy cảm Offline -> Khóa mặc định không cho gửi AI
    pub is_secret: bool,
    pub secret_reason: Option<String>,
    /// Thư mục con gợi ý trong Hồ sơ công việc chính
    pub suggested_folder: String,
    /// Tên file chuẩn gọn gợi ý
    pub suggested_name: String,
    /// Đoạn xem trước ngắn (chỉ hiển thị trên máy cho người dùng tự đọc)
    pub local_preview: String,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct MovePlan {
    pub source_path: String,
    pub target_subfolder: String,
    pub new_file_name: String,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct UndoRecord {
    pub id: String,
    pub timestamp: String,
    pub from_path: String,
    pub to_path: String,
}

/// Kiểm tra từ khoá nhạy cảm / đóng dấu Mật hoàn toàn Offline bằng Rust.
pub fn detect_secret_in_text(text: &str) -> Option<String> {
    let upper = text.to_uppercase();
    // Kiểm tra có dấu chính xác trước để tránh bắt nhầm chữ "mật ong", "thân mật"
    const STRICT_VI: [(&str, &str); 9] = [
        ("TUYỆT MẬT", "Đóng dấu TUYỆT MẬT"),
        ("TỐI MẬT", "Đóng dấu TỐI MẬT"),
        ("VĂN BẢN MẬT", "Có cụm 'Văn bản mật'"),
        ("TÀI LIỆU MẬT", "Có cụm 'Tài liệu mật'"),
        ("ĐỘ MẬT", "Có ghi mức 'Độ mật'"),
        ("LƯU HÀNH NỘI BỘ", "Tài liệu lưu hành nội bộ"),
        ("KHÔNG PHỔ BIẾN", "Tài liệu hạn chế phổ biến"),
        ("BẢNG LƯƠNG", "Dữ liệu bảng lương nhạy cảm"),
        ("DANH SÁCH CCCD", "Dữ liệu căn cước cá nhân"),
    ];
    for (kw, reason) in STRICT_VI {
        if upper.contains(kw) {
            return Some(reason.to_string());
        }
    }

    // Kiểm tra thêm dạng tên file viết không dấu (VD: bang_luong_t12.xlsx, cong_van_mat.pdf)
    let norm = format!(" {} ", normalize_vi(text));
    const NORM_PATTERNS: [(&str, &str); 8] = [
        (" tuyet mat ", "Tên/nội dung có 'tuyệt mật'"),
        (" toi mat ", "Tên/nội dung có 'tối mật'"),
        (" van ban mat ", "Tên/nội dung có 'văn bản mật'"),
        (" tai lieu mat ", "Tên/nội dung có 'tài liệu mật'"),
        (" cv mat ", "Tên file nghi ngờ công văn mật"),
        (" bang luong ", "Nghi ngờ bảng lương nội bộ"),
        (" sao ke tai khoan ", "Nghi ngờ sao kê tài khoản"),
        (" mat khau ", "Chứa thông tin mật khẩu"),
    ];
    for (pat, reason) in NORM_PATTERNS {
        if norm.contains(pat) {
            return Some(reason.to_string());
        }
    }
    None
}

/// Kiểm tra một file trước khi gửi sang AI: kiểm tra cả tên file lẫn vài trăm chữ đầu tiên.
pub fn check_file_secret_offline(path: &Path) -> Option<String> {
    let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    if let Some(r) = detect_secret_in_text(&name) {
        return Some(format!("Tên file: {r}"));
    }
    let peek = extractor::quick_peek(path, 800);
    if !peek.is_empty() {
        if let Some(r) = detect_secret_in_text(&peek) {
            return Some(format!("Nội dung đầu trang: {r}"));
        }
    }
    None
}

/// Gợi ý thư mục đích dựa trên tên + đoạn mở đầu (Offline 100%, tức thì).
fn suggest_folder_offline(name: &str, preview: &str, ext: &str) -> String {
    let combined = normalize_vi(&format!("{name} {preview}"));
    if ["nghi dinh", "thong tu", "luat", "quyet dinh", "cong van", "chi thi", "huong dan"]
        .iter()
        .any(|k| combined.contains(k))
    {
        return "01_VanBan_Luat".into();
    }
    if ["du thao", "to trinh", "nhap", "de xuat"]
        .iter()
        .any(|k| combined.contains(k))
    {
        return "03_Ban_DuThao".into();
    }
    if matches!(ext, "jpg" | "jpeg" | "png" | "webp") {
        return "02_TaiLieu_ThamKhao".into();
    }
    "02_TaiLieu_ThamKhao".into()
}

/// Gợi ý đặt lại tên file gọn sạch (thêm ngày nếu tên file kiểu Zalo/điện thoại vô nghĩa như IMG_1234, z58392...).
fn suggest_clean_name(orig_name: &str, date_prefix: &str) -> String {
    let p = Path::new(orig_name);
    let ext = ext_of(p);
    let stem = p.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_else(|| orig_name.into());
    let lower = stem.to_lowercase();
    let looks_random = lower.starts_with("img_")
        || lower.starts_with("z4")
        || lower.starts_with("z5")
        || lower.starts_with("z6")
        || lower.starts_with("screenshot")
        || lower.starts_with("scan")
        || stem.chars().filter(|c| c.is_ascii_digit()).count() > stem.chars().count() / 2;

    let clean_stem = stem
        .replace(['_', ' '], "-")
        .split('-')
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join("-");

    if looks_random {
        if ext.is_empty() {
            format!("{date_prefix}_Tai-lieu-moi_{clean_stem}")
        } else {
            format!("{date_prefix}_Tai-lieu-moi_{clean_stem}.{ext}")
        }
    } else if ext.is_empty() {
        orig_name.to_string()
    } else {
        orig_name.to_string()
    }
}

/// Quét nhanh các file mới nhận trong `Downloads`, `Zalo Received Files`, `Desktop` (tối đa 40 file mới nhất).
pub fn scan_inbox_offline(settings: &Settings) -> Vec<TriageItem> {
    let mut raw_entries = Vec::new();
    for ex in &settings.extra_dirs {
        let dir = Path::new(&ex.path);
        if !dir.exists() {
            continue;
        }
        let Ok(rd) = fs::read_dir(dir) else { continue };
        for entry in rd.flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            if name.starts_with('.') || name.starts_with("~$") {
                continue;
            }
            let Ok(meta) = entry.metadata() else { continue };
            if meta.is_dir() || is_hidden(&meta) {
                continue;
            }
            let ext = ext_of(&entry.path());
            if !matches!(
                ext.as_str(),
                "pdf" | "docx" | "doc" | "xlsx" | "xls" | "pptx" | "txt" | "md" | "jpg" | "jpeg" | "png" | "webp"
            ) {
                continue;
            }
            let mtime = meta
                .modified()
                .ok()
                .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                .map(|d| d.as_secs())
                .unwrap_or(0);
            raw_entries.push((mtime, ex.label.clone(), entry.path(), name, ext, meta.len()));
        }
    }

    // Sắp xếp mới nhất lên đầu, chỉ lấy 35 file gần nhất để không bao giờ gây lag máy Celeron
    raw_entries.sort_by(|a, b| b.0.cmp(&a.0));
    raw_entries.truncate(35);

    let mut items = Vec::new();
    for (mtime, source_label, path, file_name, ext, len) in raw_entries {
        let dt = chrono::DateTime::from_timestamp(mtime as i64, 0)
            .map(|d| d.with_timezone(&chrono::Local))
            .unwrap_or_else(chrono::Local::now);
        let modified_str = dt.format("%d/%m/%Y %H:%M").to_string();
        let date_prefix = dt.format("%Y-%m-%d").to_string();

        let peek = extractor::quick_peek(&path, 500);
        let secret_reason = detect_secret_in_text(&file_name)
            .map(|r| format!("Tên file: {r}"))
            .or_else(|| detect_secret_in_text(&peek).map(|r| format!("Nội dung: {r}")));

        let preview: String = peek
            .lines()
            .map(str::trim)
            .filter(|l| !l.is_empty())
            .take(3)
            .collect::<Vec<_>>()
            .join(" · ")
            .chars()
            .take(180)
            .collect();

        let suggested_folder = suggest_folder_offline(&file_name, &preview, &ext);
        let suggested_name = suggest_clean_name(&file_name, &date_prefix);

        items.push(TriageItem {
            path: path.to_string_lossy().into_owned(),
            file_name,
            source_label,
            ext,
            size_kb: (len / 1024).max(1),
            modified_str,
            is_secret: secret_reason.is_some(),
            secret_reason,
            suggested_folder,
            suggested_name,
            local_preview: preview,
        });
    }
    items
}

/// Thực hiện di chuyển/đổi tên các file người dùng đã tick duyệt và lưu lịch sử Hoàn tác (Undo).
pub fn apply_moves(settings: &Settings, plans: &[MovePlan], history_path: &Path) -> Result<Vec<UndoRecord>> {
    let ws_root = PathBuf::from(&settings.workspace_dir);
    let mut history = load_history(history_path);
    let mut created = Vec::new();

    for p in plans {
        let src = resolve_allowed(settings, Path::new(&p.source_path))?;
        if !src.exists() {
            continue;
        }
        let sub = sanitize_name(&p.target_subfolder)?;
        let dest_dir = ws_root.join(&sub);
        fs::create_dir_all(&dest_dir)?;

        let clean_name = sanitize_name(&p.new_file_name)?;
        let mut dest = dest_dir.join(&clean_name);
        // Không bao giờ ghi đè file đã có: tự thêm (1), (2)...
        if dest.exists() {
            let stem = Path::new(&clean_name)
                .file_stem()
                .map(|s| s.to_string_lossy().into_owned())
                .unwrap_or_else(|| "Tai_lieu".into());
            let ext = ext_of(Path::new(&clean_name));
            for i in 1..100 {
                let candidate = if ext.is_empty() {
                    dest_dir.join(format!("{stem} ({i})"))
                } else {
                    dest_dir.join(format!("{stem} ({i}).{ext}"))
                };
                if !candidate.exists() {
                    dest = candidate;
                    break;
                }
            }
        }

        // Nếu khác ổ đĩa (VD: từ C:\Downloads sang D:\TroLyVanPhong), fs::rename sẽ lỗi -> fallback copy + remove
        if fs::rename(&src, &dest).is_err() {
            fs::copy(&src, &dest)?;
            fs::remove_file(&src)?;
        }

        let rec = UndoRecord {
            id: format!("undo-{}-{}", chrono::Local::now().timestamp_millis(), created.len()),
            timestamp: chrono::Local::now().format("%d/%m/%Y %H:%M:%S").to_string(),
            from_path: src.to_string_lossy().into_owned(),
            to_path: dest.to_string_lossy().into_owned(),
        };
        history.insert(0, rec.clone());
        created.push(rec);
    }

    history.truncate(50);
    save_history(history_path, &history)?;
    Ok(created)
}

/// Hoàn tác (Undo) một thao tác phân loại trước đó, trả file về đúng chỗ cũ.
pub fn undo_move(id: &str, history_path: &Path) -> Result<UndoRecord> {
    let mut history = load_history(history_path);
    let idx = history
        .iter()
        .position(|r| r.id == id)
        .ok_or_else(|| AppError::msg("Không tìm thấy lịch sử thao tác này để hoàn tác"))?;
    let rec = history[idx].clone();

    let cur = PathBuf::from(&rec.to_path);
    let orig = PathBuf::from(&rec.from_path);
    if !cur.exists() {
        return Err(AppError::msg("File đã bị xoá hoặc đổi chỗ thủ công, không thể hoàn tác tự động"));
    }
    if orig.exists() {
        return Err(AppError::msg("Ở vị trí cũ đã có một file trùng tên, không tự ghi đè để bảo vệ dữ liệu"));
    }
    if let Some(parent) = orig.parent() {
        fs::create_dir_all(parent)?;
    }
    if fs::rename(&cur, &orig).is_err() {
        fs::copy(&cur, &orig)?;
        fs::remove_file(&cur)?;
    }
    history.remove(idx);
    save_history(history_path, &history)?;
    Ok(rec)
}

pub fn load_history(path: &Path) -> Vec<UndoRecord> {
    fs::read_to_string(path)
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default()
}

fn save_history(path: &Path, list: &[UndoRecord]) -> Result<()> {
    let s = serde_json::to_string_pretty(list).map_err(|e| AppError::msg(e.to_string()))?;
    fs::write(path, s)?;
    Ok(())
}
