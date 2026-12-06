use serde::{Serialize, Serializer};

#[derive(Debug, thiserror::Error)]
pub enum AppError {
    #[error("Lỗi tệp: {0}")]
    Io(#[from] std::io::Error),
    #[error("Lỗi mạng: {0}")]
    Net(#[from] reqwest::Error),
    #[error("{0}")]
    Msg(String),
}

impl AppError {
    pub fn msg(m: impl Into<String>) -> Self {
        AppError::Msg(m.into())
    }
}

// Tauri cần lỗi serialize được -> gửi thẳng thành chuỗi tiếng Việt cho UI.
impl Serialize for AppError {
    fn serialize<S: Serializer>(&self, s: S) -> std::result::Result<S::Ok, S::Error> {
        s.serialize_str(&self.to_string())
    }
}

pub type Result<T> = std::result::Result<T, AppError>;
