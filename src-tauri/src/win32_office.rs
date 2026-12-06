//! Khung cho tab Office. Bản đầu: mở bằng ứng dụng mặc định (chế độ `External`).
//! Về sau: thêm một `DockedManager` implement cùng trait để gắn cửa sổ Word/Excel/PowerPoint
//! vào vùng tab (chế độ `Docked`), và giữ `ExternalLauncher` làm phương án dự phòng.

#![allow(dead_code)]

use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::error::{AppError, Result};
use crate::fs_tree::ext_of;

#[derive(Serialize, Clone, Copy, PartialEq, Debug)]
#[serde(rename_all = "lowercase")]
pub enum OfficeKind { Word, Excel, PowerPoint, Pdf, Other }

#[derive(Serialize, Clone, Copy, PartialEq, Debug)]
#[serde(rename_all = "lowercase")]
pub enum HostMode { External, Docked }

#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct OfficeTabInfo {
    pub id: String,
    pub path: String,
    pub kind: OfficeKind,
    pub mode: HostMode,
    pub note: String,
}

/// Vùng hiển thị (toạ độ pixel so với cửa sổ chính) mà UI báo xuống khi resize.
#[derive(Deserialize, Clone, Copy, Debug)]
pub struct Rect { pub x: i32, pub y: i32, pub w: i32, pub h: i32 }

pub trait OfficeTabManager: Send {
    fn open(&mut self, path: &Path) -> Result<OfficeTabInfo>;
    fn close(&mut self, id: &str) -> Result<()>;
    /// Chỉ có ý nghĩa khi `Docked`; bản `External` bỏ qua.
    fn set_bounds(&mut self, id: &str, rect: Rect) -> Result<()>;
    fn list(&self) -> Vec<OfficeTabInfo>;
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

/// Phương án dự phòng: ShellExecute qua crate `open` (xử lý Unicode đúng trên Windows).
#[derive(Default)]
pub struct ExternalLauncher {
    next: u64,
    tabs: Vec<OfficeTabInfo>,
}

impl OfficeTabManager for ExternalLauncher {
    fn open(&mut self, path: &Path) -> Result<OfficeTabInfo> {
        open::that(path).map_err(|e| AppError::msg(format!("Không mở được file: {e}")))?;
        self.next += 1;
        let info = OfficeTabInfo {
            id: format!("office-{}", self.next),
            path: path.to_string_lossy().into_owned(),
            kind: kind_of(path),
            mode: HostMode::External,
            note: "Đã mở bằng ứng dụng mặc định của Windows".into(),
        };
        self.tabs.push(info.clone());
        Ok(info)
    }
    fn close(&mut self, id: &str) -> Result<()> {
        self.tabs.retain(|t| t.id != id);
        Ok(())
    }
    fn set_bounds(&mut self, _id: &str, _rect: Rect) -> Result<()> {
        Ok(())
    }
    fn list(&self) -> Vec<OfficeTabInfo> {
        self.tabs.clone()
    }
}

/// TODO (docking, chỉ Windows). Các bước dự kiến:
///  1. Khởi chạy tiến trình Office (CreateProcess) và đợi cửa sổ chính xuất hiện (EnumWindows theo PID).
///  2. Lấy HWND cửa sổ Tauri (`window.hwnd()`), gọi SetParent(office_hwnd, tauri_hwnd).
///  3. Đổi style: bỏ WS_CAPTION | WS_THICKFRAME, thêm WS_CHILD (SetWindowLongPtrW).
///  4. MoveWindow(office_hwnd, x, y, w, h) mỗi khi UI gọi `set_bounds`.
///  5. Nếu bước nào lỗi (Office chạy quyền khác, UWP, v.v.) -> quay về `ExternalLauncher`.
pub fn try_dock(_pid: u32, _parent_hwnd: isize) -> Result<isize> {
    Err(AppError::msg("Docking cửa sổ Office chưa được triển khai"))
}
