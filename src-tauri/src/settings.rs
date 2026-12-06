use std::{fs, path::{Path, PathBuf}};
use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(rename_all = "camelCase", default)]
pub struct Settings {
    pub workspace_dir: String,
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

impl Default for Settings {
    fn default() -> Self {
        Self {
            workspace_dir: default_workspace().to_string_lossy().into_owned(),
            api_endpoint: "https://api.openai.com/v1".into(),
            api_key: String::new(),
            model: "gpt-4o-mini".into(),
            use_mock: true,
        }
    }
}

pub fn load(path: &Path) -> Settings {
    fs::read_to_string(path)
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default()
}

pub fn save(path: &Path, s: &Settings) -> crate::error::Result<()> {
    let json = serde_json::to_string_pretty(s).map_err(|e| crate::error::AppError::msg(e.to_string()))?;
    fs::write(path, json)?;
    Ok(())
}
