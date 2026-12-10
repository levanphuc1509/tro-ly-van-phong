use std::{fs, path::{Path, PathBuf}};
use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
#[serde(rename_all = "camelCase", default)]
pub struct ExtraFolder {
    pub label: String,
    pub path: String,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(rename_all = "camelCase", default)]
pub struct Settings {
    pub workspace_dir: String,
    /// Các thư mục hay dùng ngoài thư mục chính (Downloads, Zalo Received Files, Desktop, Ổ D:...)
    pub extra_dirs: Vec<ExtraFolder>,
    /// Nhà cung cấp AI: "gemini" (mặc định) hoặc "openai"
    pub provider: String,
    pub api_endpoint: String,
    /// TODO: về sau lưu trong Windows Credential Manager thay vì file JSON.
    pub api_key: String,
    pub model: String,
    pub use_mock: bool,
}

pub fn default_workspace() -> PathBuf {
    dirs::document_dir()
        .or_else(dirs::home_dir)
        .unwrap_or_else(|| PathBuf::from("."))
        .join("TroLyVanPhong")
}

/// Tự động dò các thư mục thực tế hay có file của dân văn phòng (Downloads, Zalo, Desktop).
pub fn detect_common_folders() -> Vec<ExtraFolder> {
    let mut list = Vec::new();
    if let Some(dl) = dirs::download_dir() {
        if dl.exists() {
            list.push(ExtraFolder {
                label: "📥 Tải về (Downloads)".into(),
                path: dl.to_string_lossy().into_owned(),
            });
        }
    }
    if let Some(doc) = dirs::document_dir() {
        let zalo = doc.join("Zalo Received Files");
        if zalo.exists() {
            list.push(ExtraFolder {
                label: "💬 File nhận từ Zalo".into(),
                path: zalo.to_string_lossy().into_owned(),
            });
        }
    }
    if let Some(desk) = dirs::desktop_dir() {
        if desk.exists() {
            list.push(ExtraFolder {
                label: "🖥 Màn hình chính (Desktop)".into(),
                path: desk.to_string_lossy().into_owned(),
            });
        }
    }
    list
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            workspace_dir: default_workspace().to_string_lossy().into_owned(),
            extra_dirs: detect_common_folders(),
            provider: "gemini".into(),
            api_endpoint: "https://generativelanguage.googleapis.com/v1beta/openai".into(),
            api_key: String::new(),
            model: "gemini-2.5-flash".into(),
            use_mock: true,
        }
    }
}

pub fn load(path: &Path) -> Settings {
    let mut s: Settings = fs::read_to_string(path)
        .ok()
        .and_then(|txt| serde_json::from_str(&txt).ok())
        .unwrap_or_default();
    if s.extra_dirs.is_empty() {
        s.extra_dirs = detect_common_folders();
    }
    if s.provider.trim().is_empty() {
        s.provider = if s.api_endpoint.contains("googleapis.com") {
            "gemini".into()
        } else {
            "openai".into()
        };
    }
    s
}

pub fn save(path: &Path, s: &Settings) -> crate::error::Result<()> {
    let json = serde_json::to_string_pretty(s).map_err(|e| crate::error::AppError::msg(e.to_string()))?;
    fs::write(path, json)?;
    Ok(())
}
