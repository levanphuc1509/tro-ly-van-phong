# AGENTS.md — Ngữ cảnh & Kim chỉ nam Dự án `Trợ Lý Văn Phòng`

> **QUY TẮC BẮT BUỘC CHO MỌI AI AGENT LÀM VIỆC TRÊN DỰ ÁN NÀY:**
> 1. **100% Vibe Coding:** Chủ dự án tập trung vào ý tưởng và trải nghiệm thực tế của người dùng, không chuyên sâu về code. Agent phải chủ động chọn giải pháp an toàn nhất, không đi đường tắt gây tốn RAM/CPU, tự kiểm tra biên dịch sạch (`cargo check` 0 lỗi, 0 dead-code warning) và giải thích bằng ngôn ngữ đời thường.
> 2. **Luôn cập nhật `AGENTS.md` sau mỗi lần sửa đổi:** Bất cứ khi nào thêm/sửa/xoá module, thay đổi kiến trúc hoặc chốt quy tắc mới, **BẮT BUỘC cập nhật lại file `AGENTS.md` này ngay trong cùng lượt làm việc** để các AI phiên sau nắm đúng trạng thái thật của dự án.
> 3. **Hỗ trợ hỏi chen ngang (`@add`):** Nếu người dùng gõ `@add` (hoặc `/add`), đọc và tuân thủ `.agents/skills/add/SKILL.md` — trả lời gọn câu hỏi phụ mà không làm đứt tiến độ việc chính.
> 4. **Chủ động báo nâng cấp `/teamwork` + mức suy luận `Medium`:** Khi dự án bước vào giai đoạn phình to / phức tạp (ví dụ: chạm mốc > 20–25 file mã nguồn, hoặc bắt đầu triển khai song song nhiều mảng độc lập phức tạp như *Gmail OAuth2 + SQLite FTS5 toàn máy + Sửa XML Word Track Changes + Lịch nhắc việc*), Agent **PHẢI chủ động nhắc chủ dự án** bật `/teamwork` và nâng mức model lên `Medium` để chia việc cho nhiều Agent làm song song và kiểm chéo lỗi chặt chẽ hơn.

---

## 1. Chân dung Người dùng & Phần cứng Mục tiêu (Target Baseline)

### Người dùng thực tế
- **Đối tượng:** Nhân viên văn phòng, hành chính, kế toán, công chức/viên chức Việt Nam (hình mẫu trực tiếp: **mẹ của chủ dự án** — không rành công nghệ, không biết code).
- **Công cụ làm việc hàng ngày:**
  - **Chính (90% thời gian):** Microsoft Word (cả `.docx` mới lẫn `.doc` 97-2003 cũ), Microsoft Excel (`.xlsx`, `.xls`), Gmail (trên Cốc Cốc / Chrome).
  - **Phụ / Giao tiếp bên ngoài:** Zalo PC (nhận file, ảnh chụp công văn), Cổng Dịch vụ công & các trang web cơ quan nhà nước (người dùng tự thao tác đăng nhập/nộp hồ sơ; ứng dụng đóng vai trò nhắc lịch, gắn mác quan trọng và chuẩn bị sẵn file đúng biểu mẫu).

### Phần cứng cơ sở bắt buộc phải chạy mượt & mát máy (Baseline Hardware)
- **CPU:** `Intel Celeron G1840 @ 2.80GHz` (2 nhân 2 luồng, kiến trúc Haswell 2014 — **KHÔNG có tập lệnh AVX2/AVX-512**).
- **RAM:** `8 GB DDR3` (Windows 10 + Zalo PC + Cốc Cốc + Chrome mở sẵn đã chiếm ~6 GB $\rightarrow$ **ứng dụng phải giữ mức RAM cực thấp, tuyệt đối không gây tràn RAM hay đơ nóng máy**).
- **GPU:** Onboard `Intel HD Graphics` (~113 MB) — không có GPU rời.
- **Ổ cứng:** `224 GB SSD` (trống ~100 GB) $\rightarrow$ **Bộ cài siêu nhỏ gọn (< 15–20 MB), không thêm crate rác**.

---

## 2. Các Quy tắc Kỹ thuật Sống còn & Chống Tràn RAM / Nóng Máy (Hard Constraints)

1. **Cấm Chạy Ngầm Quét Liên Tục & Cấm Đi Đường Tắt Tốn RAM:**
   - **0% CPU khi nghỉ (Zero Background Polling):** Tuyệt đối KHÔNG tạo vòng lặp chạy ngầm quét ổ cứng 24/24 làm nóng chip Celeron 2 nhân. Mọi thao tác I/O chạy dạng **một-lần (one-shot)** trong `tauri::async_runtime::spawn_blocking` rồi kết thúc và trả sạch bộ nhớ ngay lập tức.
   - **CẤM gọi `powershell.exe` phụ trợ cho tác vụ thường xuyên:** Bật PowerShell ngốn 40–60 MB RAM/.NET và mất 1–2 giây mỗi lần gọi. Phải gọi trực tiếp **Native Win32 C API / COM (`windows` crate)** ngay trong Rust (như `windowscodecs.dll` WIC cho nén ảnh và `IDispatch` cho xuất PDF Office).
   - **CẤM Local AI / Runtime nặng:** Không nhúng Local LLM, PyTorch, ONNX AVX2, Tesseract/PaddleOCR nặng, Python, Docker, Electron hay LibreOffice headless. Không bật cờ `-C target-feature=+avx2`.
2. **Khóa Trần Bảo Vệ RAM & Đọc File Đang Mở (File-Lock Safety):**
   - **Trần dung lượng an toàn:** Kiểm tra kích thước file *trước khi đọc vào RAM* (`<= 20 MB` cho tài liệu văn bản, `<= 25 MB` cho ảnh chụp, tối đa `3.000 dòng/sheet` khi trích xuất Excel; `quick_peek` bỏ qua file `> 6 MB` và không tự bung PDF nặng khi quét danh sách).
   - **Đọc chia sẻ (`FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE`):** Mọi thao tác đọc file trên Windows phải đi qua `fs_tree::open_shared_read` để đọc/trích xuất/xuất PDF mượt mà **ngay cả khi người dùng đang mở chính file đó trên Microsoft Word hoặc Excel**.
   - **Ép WebView2 tiết kiệm RAM:** Duy trì `additionalBrowserArgs` trong `tauri.conf.json` (tắt Translate, Edge Sidebar, SmartScreen phụ, background networking, giới hạn 1 renderer process) và giải phóng ngay chuỗi ảnh Base64 trên JS khi đóng tab.
3. **Cấm Code Chết (Zero Dead Code) & Giao diện Thân Thiện:**
   - Không dùng `#![allow(dead_code)]` để che giấu hàm/struct thừa. Mọi đợt sửa code phải kiểm tra `cargo check` không còn cảnh báo code thừa.
   - Giao diện HTML/CSS/JS thuần, không `backdrop-filter: blur()`, chữ to (`15px+`), tiếng Việt đời thường (kể cả lỗi mạng, lỗi quá tải 429 Gemini cũng phải dịch ra câu hướng dẫn dễ hiểu).

---

## 3. Năm Trụ cột Chức năng Cốt lõi & Trạng thái Triển khai

### Trụ cột 1: Định vị & Tìm kiếm File Đa Thư Mục — **[ĐÃ TRIỂN KHAI BƯỚC 1]**
- Tự động gắn `Hồ sơ công việc chính` (`Documents\TroLyVanPhong`) cùng `Downloads`, `Documents\Zalo Received Files`, `Desktop` và cho phép gắn thêm thư mục/ổ đĩa bất kỳ (`Ổ D:\...`).
- Tìm kiếm nhanh cả **có dấu lẫn không dấu** (`fs_tree::search_files` + `normalize_vi`), có giới hạn độ sâu và số thư mục duyệt để phản hồi tức thì không ăn CPU.
- *(Dự kiến nâng cấp giai đoạn sau: SQLite FTS5 lưu chỉ mục bền vững nếu số lượng file lên tới hàng trăm nghìn).*

### Trụ cột 2: Phân loại File Chủ động & "Cổng Kiểm duyệt Văn bản Mật" — **[ĐÃ TRIỂN KHAI]**
- **Quét 100% Offline bằng Rust (`triage.rs`):** Kiểm tra tên file + đoạn mở đầu để bắt dấu hiệu nhạy cảm (`MẬT`, `TỐI MẬT`, `TUYỆT MẬT`, `LƯU HÀNH NỘI BỘ`, `BẢNG LƯƠNG`, `CCCD`...). Tự động gắn nhãn đỏ 🔒 **NGHI NGỜ MẬT — KHÔNG GỬI AI** ở cả cây thư mục, hộp thư phân loại, công cụ hỏi đáp và công cụ chuyển đổi ảnh.
- **Hộp thư chờ duyệt & Hoàn tác (Undo):** Gợi ý đặt lại tên file Zalo/điện thoại gọn gàng + gợi ý thư mục đích; lưu lịch sử vào `triage_undo.json` để bấm **Hoàn tác** trả file về vị trí cũ bất cứ lúc nào.

### Trụ cột 3: Chuyển đổi Định dạng Văn phòng Chuẩn xác (Ảnh / PDF $\leftrightarrow$ Word / Excel) — **[ĐÃ TRIỂN KHAI]**
- **Nén ảnh siêu tốc bằng Native Win32 WIC (`img_opt.rs`):** Dùng thẳng `IWICImagingFactory` của Windows thu gọn ảnh về `<= 1650px`, JPEG chất lượng `82%` trong `< 30ms`, giảm 80–90% dung lượng, tốn < 2 MB RAM, không gọi PowerShell.
- **Word / Excel (`.doc`, `.docx`, `.xls`, `.xlsx`) $\rightarrow$ PDF (`converter.rs`):** Gọi trực tiếp COM `IDispatch` (`Word.Application` / `Excel.Application`) trên bản sao chia sẻ tạm, luôn đảm bảo gọi `Quit()` dọn sạch tiến trình Office ẩn, giữ 100% phông chữ và quốc hiệu tiêu ngữ.
- **Ảnh chụp / Digital PDF $\rightarrow$ Word (`.docx`) & Excel (`.xlsx`):**
  - Digital PDF trích xuất Offline 0đ; Ảnh chụp gửi qua **Gemini Vision** (`gemini-2.5-flash`).
  - Giao diện **Đối chiếu 2 bên** cho phép sửa trực tiếp chữ/ô bảng và tô vàng cảnh báo `uncertainItems` (chữ mờ/dấu đè).
  - Tự đóng gói `.docx` (Times New Roman 13pt, khổ A4 căn lề chuẩn Nghị định 30) và `.xlsx` (nhận diện số tiền Việt Nam `1.250.000` thành ô Number thật tính `SUM` được ngay, bảo toàn mã có số `0` đầu).

### Trụ cột 4: Trợ lý AI Thực chiến (Gemini) — "Không biết nói Không biết" & Tra cứu Web Nhà nước — **[ĐÃ TRIỂN KHAI CỐT LÕI]**
- Mặc định kết nối **Google Gemini (`gemini-2.5-flash`)** kèm nút **"Kiểm tra kết nối AI ngay"** và thông báo lỗi tiếng Việt thân thiện.
- Hỗ trợ đọc cả file văn phòng mới lẫn cũ: `.txt`, `.md`, `.docx`, **`.doc` (97-2003 MS-DOC PieceTable)**, `.xlsx`, **`.xls` (97-2003)**, `.pptx`, `.pdf`.
- **Tầng 1 (Mặc định):** Chỉ trả lời từ tài liệu đã chọn kèm trích dẫn vị trí. Không có thông tin thì trả về `notFoundInLocal = true` và nói thẳng không có.
- **Tầng 2 (Hỏi ý kiến trước khi tra ngoài):** Khi người dùng bấm xác nhận, gọi Gemini Interactions API (`google_search`) và lọc URL theo Whitelist chính thống (`*.gov.vn`, `chinhphu.vn`, `vbpl.vn`, `dichvucong.gov.vn`, `thuvienphapluat.vn`, `luatvietnam.vn`).
- *(Chờ triển khai giai đoạn tiếp theo: `templates.rs` — Lưu văn bản cũ của mẹ làm Mẫu kỹ năng / Skill soạn thảo + xuất Track Changes).*

### Trụ cột 5: Lịch nhắc việc, Gmail & Đầu việc Hành chính — **[GIAI ĐOẠN TIẾP THEO]**
- Bảng quản lý việc & lịch nhắc tối giản gắn trực tiếp **Đầu việc $\leftrightarrow$ File trong máy $\leftrightarrow$ Link Dịch vụ công / Ghi chú Zalo**.
- Tích hợp Gmail (OAuth2) tải đính kèm về hộp thư phân loại & tạo thư nháp (Draft); thông báo hạn nộp qua Windows Native Notification.

---

## 4. Cấu trúc Thư mục Hiện tại (Đã đồng bộ thực tế)

```text
tro-ly-van-phong/
├─ AGENTS.md                  # Ngữ cảnh & quy tắc sống còn (LUÔN CẬP NHẬT KHI SỬA CODE)
├─ README.md                  # Hướng dẫn cài đặt & chạy nhanh
├─ .agents/skills/add/        # Skill @add trả lời câu hỏi phụ không đứt mạch việc chính
├─ package.json               # Chỉ chứa @tauri-apps/cli (Zero-Bloat, không bundler)
├─ src/                       # Giao diện HTML/CSS/JS thuần, chữ to rõ, giải phóng RAM khi đóng tab
│  ├─ index.html
│  ├─ styles.css
│  └─ main.js
└─ src-tauri/                 # Lõi Rust siêu nhẹ, 0 dead-code, Native Win32/COM
   ├─ Cargo.toml              # Tối ưu cả profile.dev (opt-level 1/2) lẫn profile.release (size "s", LTO)
   ├─ tauri.conf.json         # Đã gắn cờ additionalBrowserArgs ép WebView2 tiết kiệm RAM tối đa
   └─ src/
      ├─ main.rs · lib.rs     # Khởi tạo Tauri siêu tốc (không chặn cửa sổ chính)
      ├─ commands.rs          # Tauri commands bất đồng bộ (spawn_blocking one-shot)
      ├─ settings.rs          # Cấu hình Gemini mặc định + tự dò Downloads, Zalo, Desktop
      ├─ error.rs             # Chuẩn hoá lỗi tiếng Việt cho UI
      ├─ fs_tree.rs           # Đa thư mục, tìm kiếm không dấu, đọc chia sẻ FILE_SHARE_READ
      ├─ triage.rs            # Lọc Văn bản Mật 100% Offline + Phân loại đổi tên + Hoàn tác (Undo)
      ├─ extractor.rs         # Đọc txt/md/docx/doc(97-2003)/xlsx/xls/pptx/pdf có khóa trần RAM
      ├─ img_opt.rs           # Nén ảnh siêu tốc bằng Native Win32 WIC (<30ms, 0 PowerShell)
      ├─ converter.rs         # Xuất PDF qua Native COM IDispatch + Đúc file .docx / .xlsx chuẩn
      ├─ ai_client.rs         # Gemini Grounded QA + Vision JSON + Tra cứu Whitelist .gov.vn
      └─ win32_office.rs      # Mở file bằng ứng dụng mặc định trên Windows (0 dead-code)
```
