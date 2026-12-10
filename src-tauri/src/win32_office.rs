//! Quản lý mở tài liệu bằng ứng dụng mặc định trên Windows (`ShellExecute` qua crate `open`).
//! Đã gỡ bỏ hoàn toàn `#![allow(dead_code)]` và các hàm/struct khung chưa sử dụng để giữ binary gọn sạch 100%.

use std::path::Path;

use serde::Serialize;

use crate::error::{AppError, Result};
use crate::fs_tree::ext_of;

#[derive(Serialize, Clone, Copy, PartialEq, Debug)]
#[serde(rename_all = "lowercase")]
pub enum OfficeKind {
    Word,
    Excel,
    PowerPoint,
    Pdf,
    Other,
}

#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct OfficeTabInfo {
    pub id: String,
    pub path: String,
    pub kind: OfficeKind,
    pub note: String,
}

pub trait OfficeTabManager: Send {
    fn open(&mut self, path: &Path) -> Result<OfficeTabInfo>;
    fn close(&mut self, id: &str) -> Result<()>;
}

pub fn kind_of(path: &Path) -> OfficeKind {
    match ext_of(path).as_str() {
        "doc" | "docx" | "dotx" => OfficeKind::Word,
        "xls" | "xlsx" | "xlsm" => OfficeKind::Excel,
        "ppt" | "pptx" => OfficeKind::PowerPoint,
        "pdf" => OfficeKind::Pdf,
        _ => OfficeKind::Other,
    }
}

#[derive(Default)]
pub struct ExternalLauncher {
    next: u64,
    tabs: Vec<OfficeTabInfo>,
}

impl OfficeTabManager for ExternalLauncher {
    fn open(&mut self, path: &Path) -> Result<OfficeTabInfo> {
        open::that(path).map_err(|e| AppError::msg(format!("Không mở được tệp: {e}")))?;
        self.next += 1;
        let info = OfficeTabInfo {
            id: format!("office-{}", self.next),
            path: path.to_string_lossy().into_owned(),
            kind: kind_of(path),
            note: "Đã mở bằng phần mềm mặc định trên máy".into(),
        };
        self.tabs.push(info.clone());
        Ok(info)
    }

    fn close(&mut self, id: &str) -> Result<()> {
        self.tabs.retain(|t| t.id != id);
        Ok(())
    }
}
