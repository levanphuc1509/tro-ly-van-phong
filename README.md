# Trợ Lý Văn Phòng (skeleton Tauri v2)

Giao diện 3 vùng: **Explorer + nguồn AI** | **Tab workspace** | **AI Notebook**.

## Cây thư mục
```
tro-ly-van-phong/
├─ package.json            # chỉ chứa @tauri-apps/cli (không cần bundler)
├─ app-icon.png            # icon gốc (sinh lại: npx tauri icon app-icon.png)
├─ src/                    # giao diện (HTML/CSS/JS thuần)
│  ├─ index.html
│  ├─ styles.css
│  └─ main.js
└─ src-tauri/
   ├─ Cargo.toml · build.rs · tauri.conf.json
   ├─ capabilities/default.json
   ├─ icons/
   └─ src/
      ├─ main.rs · lib.rs   # khởi động, đăng ký lệnh
      ├─ commands.rs        # lệnh Tauri + AppState
      ├─ error.rs           # lỗi tiếng Việt, serialize cho UI
      ├─ settings.rs        # cài đặt (settings.json trong AppData)
      ├─ fs_tree.rs         # duyệt/đọc/ghi an toàn, lưu ghi chú
      ├─ extractor.rs       # txt/md/docx/pptx/xlsx/pdf -> đơn vị có vị trí
      ├─ ai_client.rs       # mock + OpenAI-compatible
      └─ win32_office.rs    # trait OfficeTabManager + ExternalLauncher
```

## Chạy thử trên Windows
1. Cài **Rust** (rustup, toolchain MSVC + "Desktop development with C++" của Visual Studio Build Tools) và **Node.js LTS**. WebView2 đã có sẵn trên Windows 10/11.
2. Trong thư mục dự án: `npm install`
3. Chạy: `npm run dev` (lần đầu biên dịch khá lâu)
4. Đóng gói bộ cài: `npm run build` (ra file NSIS trong `src-tauri/target/release/bundle/`)

Thư mục làm việc mặc định: `Documents\TroLyVanPhong` (tự tạo sẵn 5 thư mục con `01_VanBan_Luat` .. `05_Ban_SaoLuu`, trong đó ghi chú từ AI lưu vào `04_GhiChu_Va_DoiChieu`).
Mặc định AI chạy chế độ **mô phỏng**; tắt trong ⚙ Cài đặt nhanh và nhập endpoint/key để gọi API thật.

## Bước tiếp theo
- **Win32 Office tab**: thêm `DockedManager` implement `OfficeTabManager` (xem các bước trong `try_dock`), UI báo `set_bounds` khi resize; lỗi thì rơi về `ExternalLauncher`.
- **ZeroClaw**: thêm hàm `ask_zeroclaw` trong `ai_client.rs` cùng chữ ký với `ask_openai_compatible`, chọn theo một trường `backend` trong Settings.
- Lưu API key bằng Windows Credential Manager; chia nhỏ ngữ cảnh/RAG khi nguồn lớn; OCR cho PDF scan.
