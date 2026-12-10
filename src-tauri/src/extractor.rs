//! Trích xuất nội dung văn bản từ file, chia thành các "đơn vị" có vị trí (locator)
//! để AI trích dẫn: Điều/Chương (txt, md, docx, doc), Slide (pptx), Sheet (xlsx, xls), Trang (pdf).
//!
//! CÁC CHỐT BẢO VỆ RAM & CHỐNG XUNG ĐỘT FILE TRÊN MÁY CELERON G1840:
//!  1. Đặt trần dung lượng `MAX_EXTRACT_FILE_BYTES` (20 MB) trước khi giải nén vào RAM.
//!  2. Mọi thao tác mở file đều dùng `open_shared_read` (`FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE`)
//!     để đọc mượt ngay cả khi mẹ đang mở chính file đó trên Microsoft Word / Excel!
//!  3. Hỗ trợ trực tiếp cả định dạng cũ `.doc` và `.xls` (Office 97–2003 rất phổ biến ở cơ quan nhà nước)
//!     bằng cách bóc tách trực tiếp luồng FIB/PieceTable chuẩn MS-DOC qua `cfb` mà không cần mở Word nặng máy.

use std::fs::File;
use std::io::{Cursor, Read};
use std::path::Path;

use quick_xml::events::Event;
use quick_xml::Reader;
use serde::Serialize;
use zip::ZipArchive;

use crate::error::{AppError, Result};
use crate::fs_tree::{ext_of, open_shared_read};

/// Trần an toàn 20 MB cho 1 file tài liệu để RAM không bao giờ bị vọt cao trên máy 8GB DDR3.
const MAX_EXTRACT_FILE_BYTES: u64 = 20 * 1024 * 1024;
/// Trần giới hạn số dòng đọc trên mỗi Sheet Excel để tránh treo CPU nếu gặp bảng 500.000 dòng trống/log.
const MAX_EXCEL_ROWS_PER_SHEET: usize = 3_000;

#[derive(Serialize, Clone, Debug)]
pub struct Unit {
    pub locator: String,
    pub text: String,
}

#[derive(Serialize, Clone, Debug)]
pub struct Extracted {
    pub file_name: String,
    pub units: Vec<Unit>,
}

pub fn is_supported(ext: &str) -> bool {
    matches!(ext, "txt" | "md" | "docx" | "doc" | "xlsx" | "xls" | "pptx" | "pdf")
}

pub fn is_convertible_image(ext: &str) -> bool {
    matches!(ext, "jpg" | "jpeg" | "png" | "webp" | "bmp")
}

fn check_size_cap(path: &Path, limit_bytes: u64) -> Result<u64> {
    let len = std::fs::metadata(path)?.len();
    if len > limit_bytes {
        return Err(AppError::msg(format!(
            "Tệp quá lớn ({:.1} MB > mức an toàn {:.0} MB để bảo vệ RAM máy không bị đơ). Hãy tách nhỏ tệp trước khi đưa vào AI.",
            len as f64 / (1024.0 * 1024.0),
            limit_bytes as f64 / (1024.0 * 1024.0)
        )));
    }
    Ok(len)
}

/// Đọc nhanh tối đa vài trăm ký tự đầu tiên phục vụ quét Offline phát hiện Văn bản Mật.
/// Cực kỳ tiết kiệm CPU/RAM: không đụng tới file > 6 MB khi đang quét danh sách hộp thư.
pub fn quick_peek(path: &Path, max_chars: usize) -> String {
    let Ok(meta) = std::fs::metadata(path) else { return String::new() };
    if meta.len() > 6 * 1024 * 1024 || meta.len() == 0 {
        return String::new();
    }
    let ext = ext_of(path);
    let raw = match ext.as_str() {
        "txt" | "md" => read_utf8_capped(path, 16 * 1024).unwrap_or_default(),
        "docx" => docx_text(path).unwrap_or_default(),
        "doc" => doc_legacy_text(path).unwrap_or_default(),
        "xlsx" | "xls" => spreadsheet_units(path, 40)
            .ok()
            .and_then(|u| u.into_iter().next().map(|x| x.text))
            .unwrap_or_default(),
        // Lưu ý: KHÔNG tự động bung toàn bộ PDF trong lúc quét danh sách hộp thư để tránh ăn CPU 2 nhân!
        _ => String::new(),
    };
    raw.chars().take(max_chars).collect()
}

pub fn extract(path: &Path) -> Result<Extracted> {
    check_size_cap(path, MAX_EXTRACT_FILE_BYTES)?;
    let ext = ext_of(path);
    let units = match ext.as_str() {
        "txt" | "md" => split_by_clause(&read_utf8(path)?),
        "docx" => split_by_clause(&docx_text(path)?),
        "doc" => split_by_clause(&doc_legacy_text(path)?),
        "pptx" => pptx_units(path)?,
        "xlsx" | "xls" => spreadsheet_units(path, MAX_EXCEL_ROWS_PER_SHEET)?,
        "pdf" => pdf_units(path)?,
        other => return Err(AppError::msg(format!("Chưa hỗ trợ trích xuất định dạng .{other}"))),
    };
    if units.is_empty() {
        return Err(AppError::msg("Tệp không có nội dung chữ đọc được"));
    }
    Ok(Extracted {
        file_name: path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default(),
        units,
    })
}

pub fn read_utf8(path: &Path) -> Result<String> {
    read_utf8_capped(path, 5 * 1024 * 1024)
}

fn read_utf8_capped(path: &Path, max_bytes: usize) -> Result<String> {
    let mut f = open_shared_read(path)?;
    let mut bytes = Vec::new();
    (&mut f).take(max_bytes as u64).read_to_end(&mut bytes)?;
    let slice = bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(&bytes);
    Ok(String::from_utf8_lossy(slice).into_owned())
}

// ---------- Văn bản thuần: tách theo "Điều N" / "Chương X" ----------

fn clause_locator(line: &str) -> Option<String> {
    for kw in ["Điều", "Chương"] {
        if let Some(rest) = line.strip_prefix(kw).and_then(|r| r.strip_prefix(' ')) {
            let num: String = rest.chars().take_while(|c| c.is_alphanumeric()).collect();
            let ok = match kw {
                "Điều" => num.chars().next().is_some_and(|c| c.is_ascii_digit()),
                _ => !num.is_empty(),
            };
            if ok {
                return Some(format!("{kw} {num}"));
            }
        }
    }
    None
}

fn push_unit(units: &mut Vec<Unit>, locator: &str, buf: &mut String) {
    if !buf.trim().is_empty() {
        units.push(Unit { locator: locator.to_string(), text: std::mem::take(buf) });
    }
    buf.clear();
}

pub fn split_by_clause(text: &str) -> Vec<Unit> {
    let mut units = Vec::new();
    let mut loc = "Mở đầu".to_string();
    let mut buf = String::new();
    for line in text.lines() {
        let t = line.trim();
        if let Some(new_loc) = clause_locator(t) {
            push_unit(&mut units, &loc, &mut buf);
            loc = new_loc;
        }
        if !t.is_empty() {
            buf.push_str(t);
            buf.push('\n');
        }
    }
    push_unit(&mut units, &loc, &mut buf);
    units
}

// ---------- OOXML (docx / pptx) — mở qua FILE_SHARE_READ ----------

fn read_entry(zip: &mut ZipArchive<File>, name: &str) -> Result<String> {
    let mut f = zip
        .by_name(name)
        .map_err(|e| AppError::msg(format!("Thiếu thành phần '{name}' trong file: {e}")))?;
    let mut s = String::new();
    f.read_to_string(&mut s)?;
    Ok(s)
}

fn ooxml_text(xml: &str) -> String {
    let mut reader = Reader::from_str(xml);
    let mut out = String::new();
    let mut in_text = false;
    loop {
        match reader.read_event() {
            Ok(Event::Start(e)) if e.local_name().as_ref() == b"t" => in_text = true,
            Ok(Event::End(e)) => match e.local_name().as_ref() {
                b"t" => in_text = false,
                b"p" => out.push('\n'),
                _ => {}
            },
            Ok(Event::Text(t)) if in_text => {
                if let Ok(s) = t.unescape() {
                    out.push_str(&s);
                }
            }
            Ok(Event::Eof) | Err(_) => break,
            _ => {}
        }
    }
    out
}

fn open_zip(path: &Path) -> Result<ZipArchive<File>> {
    let file = open_shared_read(path)?;
    ZipArchive::new(file).map_err(|e| {
        AppError::msg(format!(
            "Không mở được file Office (có thể bị hỏng hoặc đặt mật khẩu bảo vệ): {e}"
        ))
    })
}

fn docx_text(path: &Path) -> Result<String> {
    let mut zip = open_zip(path)?;
    Ok(ooxml_text(&read_entry(&mut zip, "word/document.xml")?))
}

fn pptx_units(path: &Path) -> Result<Vec<Unit>> {
    let mut zip = open_zip(path)?;
    let mut slides: Vec<(u32, String)> = zip
        .file_names()
        .filter_map(|n| {
            let num = n.strip_prefix("ppt/slides/slide")?.strip_suffix(".xml")?.parse::<u32>().ok()?;
            Some((num, n.to_string()))
        })
        .collect();
    slides.sort();
    let mut units = Vec::new();
    for (num, name) in slides {
        let text = ooxml_text(&read_entry(&mut zip, &name)?);
        if !text.trim().is_empty() {
            units.push(Unit { locator: format!("Slide {num}"), text });
        }
    }
    Ok(units)
}

// ---------- Định dạng Word cũ `.doc` (Office 97-2003 OLE Compound File - chuẩn MS-DOC) ----------

fn doc_legacy_text(path: &Path) -> Result<String> {
    let file = open_shared_read(path)?;
    // Trường hợp một số phần mềm cũ lưu RTF/HTML/XML nhưng đặt đuôi `.doc`
    if let Ok(mut comp) = cfb::CompoundFile::open(file) {
        let mut word_doc = Vec::new();
        {
            let mut s = comp
                .open_stream("/WordDocument")
                .or_else(|_| comp.open_stream("WordDocument"))
                .map_err(|_| AppError::msg("Tệp .doc cũ không đúng cấu trúc Word 97-2003"))?;
            s.read_to_end(&mut word_doc)?;
        }
        if word_doc.len() < 0x01AA {
            return Err(AppError::msg("Tệp .doc quá ngắn hoặc bị lỗi"));
        }

        // Đọc cờ fWhichTblStm ở offset 0x000A (bit 9 = 0x0200 -> dùng "1Table", ngược lại "0Table")
        let flags = u16::from_le_bytes([word_doc[0x0A], word_doc[0x0B]]);
        let table_name = if (flags & 0x0200) != 0 { "/1Table" } else { "/0Table" };
        // Đọc vị trí Clx trong FibRgFcLcb97: fcClx ở offset 0x01A2, lcbClx ở offset 0x01A6
        let fc_clx = u32::from_le_bytes([
            word_doc[0x01A2],
            word_doc[0x01A3],
            word_doc[0x01A4],
            word_doc[0x01A5],
        ]) as usize;
        let lcb_clx = u32::from_le_bytes([
            word_doc[0x01A6],
            word_doc[0x01A7],
            word_doc[0x01A8],
            word_doc[0x01A9],
        ]) as usize;

        if lcb_clx > 0 {
            let alt_name = table_name.trim_start_matches('/');
            if let Ok(mut tbl_stream) = comp.open_stream(table_name).or_else(|_| comp.open_stream(alt_name)) {
                let mut tbl_bytes = Vec::new();
                tbl_stream.read_to_end(&mut tbl_bytes)?;
                if fc_clx + lcb_clx <= tbl_bytes.len() {
                    if let Some(parsed) = parse_msdoc_clx(&word_doc, &tbl_bytes[fc_clx..fc_clx + lcb_clx]) {
                        if !parsed.trim().is_empty() {
                            return Ok(parsed);
                        }
                    }
                }
            }
        }
        // Fallback quét chuỗi UTF-16LE tiếng Việt trong WordDocument nếu bảng PieceTable bị biến thể
        return Ok(salvage_utf16_vietnamese(&word_doc));
    }

    // Nếu không phải OLE Compound File (ví dụ file RTF hoặc text đổi đuôi .doc) -> đọc văn bản thuần
    let raw = read_utf8_capped(path, 5 * 1024 * 1024)?;
    if raw.trim_start().starts_with("{\\rtf") {
        return Err(AppError::msg(
            "Tệp .doc này thực chất là định dạng RTF cũ. Hãy mở bằng Word và lưu thành .docx hoặc .pdf để đọc chính xác 100%.",
        ));
    }
    Ok(raw)
}

/// Giải mã chuẩn bảng Piece Table (Pcdt / PlcPcd) của định dạng MS-DOC 97-2003 (giữ đúng 100% dấu tiếng Việt Unicode!).
fn parse_msdoc_clx(word_doc: &[u8], clx: &[u8]) -> Option<String> {
    let mut pos = 0usize;
    // Bỏ qua các khối RgPrc (clxt == 0x01)
    while pos < clx.len() && clx[pos] == 0x01 {
        if pos + 3 > clx.len() {
            return None;
        }
        let cb = i16::from_le_bytes([clx[pos + 1], clx[pos + 2]]).max(0) as usize;
        pos += 3 + cb;
    }
    // Khối Pcdt bắt đầu bằng clxt == 0x02, theo sau là 4 byte độ dài PlcPcd
    if pos + 5 > clx.len() || clx[pos] != 0x02 {
        return None;
    }
    let lcb = u32::from_le_bytes([clx[pos + 1], clx[pos + 2], clx[pos + 3], clx[pos + 4]]) as usize;
    pos += 5;
    if pos + lcb > clx.len() || lcb < 4 {
        return None;
    }
    let plc = &clx[pos..pos + lcb];
    // PlcPcd gồm (n + 1) mảng u32 CP (4 byte mỗi phần tử) + n cấu trúc PCD (8 byte mỗi phần tử) -> lcb = 4*(n+1) + 8*n = 12*n + 4
    if (lcb - 4) % 12 != 0 {
        return None;
    }
    let n = (lcb - 4) / 12;
    let pcd_offset = (n + 1) * 4;
    let mut out = String::new();

    for i in 0..n {
        let cp_start = u32::from_le_bytes(plc[i * 4..i * 4 + 4].try_into().ok()?) as usize;
        let cp_end = u32::from_le_bytes(plc[(i + 1) * 4..(i + 1) * 4 + 4].try_into().ok()?) as usize;
        if cp_end <= cp_start {
            continue;
        }
        let char_count = cp_end - cp_start;
        let pcd = &plc[pcd_offset + i * 8..pcd_offset + (i + 1) * 8];
        let fc_raw = u32::from_le_bytes([pcd[2], pcd[3], pcd[4], pcd[5]]);
        let is_compressed = (fc_raw & 0x4000_0000) != 0;
        let fc = (fc_raw & 0x3FFF_FFFF) as usize;

        if is_compressed {
            // Văn bản 8-bit nén (CP1252): byte offset thật = fc / 2
            let byte_off = fc / 2;
            let end = (byte_off + char_count).min(word_doc.len());
            if byte_off < end {
                for &b in &word_doc[byte_off..end] {
                    push_doc_char(&mut out, b as u16);
                }
            }
        } else {
            // Văn bản UTF-16LE (chứa toàn bộ tiếng Việt có dấu): 2 byte mỗi ký tự
            let end = (fc + char_count * 2).min(word_doc.len());
            if fc + 1 < end {
                for chunk in word_doc[fc..end].chunks_exact(2) {
                    let code = u16::from_le_bytes([chunk[0], chunk[1]]);
                    push_doc_char(&mut out, code);
                }
            }
        }
    }
    Some(out)
}

fn push_doc_char(out: &mut String, code: u16) {
    match code {
        0x000D | 0x000B | 0x000C => out.push('\n'),
        0x0007 => out.push('\t'), // kết thúc ô bảng trong Word .doc
        0x0009 => out.push('\t'),
        c if c < 0x0020 => {} // bỏ các mã điều khiển trường ẩn của Word (0x13, 0x14, 0x15, 0x01...)
        c => {
            if let Some(ch) = char::from_u32(c as u32) {
                out.push(ch);
            }
        }
    }
}

fn salvage_utf16_vietnamese(buf: &[u8]) -> String {
    let start = buf.len().min(0x0800);
    let mut out = String::new();
    let mut run = String::new();
    for chunk in buf[start..].chunks_exact(2) {
        let code = u16::from_le_bytes([chunk[0], chunk[1]]);
        if code == 0x000D || code == 0x000A {
            if run.chars().count() >= 4 {
                out.push_str(&run);
                out.push('\n');
            }
            run.clear();
        } else if (0x0020..=0x024F).contains(&code) || (0x1E00..=0x1EFF).contains(&code) {
            if let Some(ch) = char::from_u32(code as u32) {
                run.push(ch);
            }
        } else {
            if run.chars().count() >= 12 {
                out.push_str(&run);
                out.push('\n');
            }
            run.clear();
        }
    }
    out
}

// ---------- Excel (.xlsx & .xls 97-2003) — Mở qua FILE_SHARE_READ + Giới hạn dòng bảo vệ RAM ----------

fn spreadsheet_units(path: &Path, max_rows_per_sheet: usize) -> Result<Vec<Unit>> {
    use calamine::{open_workbook_auto_from_rs, Reader as _};
    let mut bytes = Vec::new();
    open_shared_read(path)?.read_to_end(&mut bytes)?;
    let reader = Cursor::new(bytes);
    let mut wb = open_workbook_auto_from_rs(reader)
        .map_err(|e| AppError::msg(format!("Không đọc được bảng tính Excel: {e}")))?;

    let mut units = Vec::new();
    for name in wb.sheet_names().to_vec() {
        let Ok(range) = wb.worksheet_range(&name) else { continue };
        let first_row = range.start().map(|(r, _)| r as usize).unwrap_or(0);
        let mut text = String::new();
        let mut non_empty_count = 0usize;
        for (i, row) in range.rows().enumerate() {
            let cells: Vec<String> = row.iter().map(|c| c.to_string()).collect();
            if cells.iter().all(|c| c.trim().is_empty()) {
                continue;
            }
            non_empty_count += 1;
            if non_empty_count > max_rows_per_sheet {
                text.push_str(&format!(
                    "... [Đã dừng ở {} dòng để bảo vệ RAM máy tính] ...\n",
                    max_rows_per_sheet
                ));
                break;
            }
            text.push_str(&format!("Dòng {}: {}\n", first_row + i + 1, cells.join(" | ")));
        }
        if !text.is_empty() {
            units.push(Unit { locator: format!("Sheet {name}"), text });
        }
    }
    Ok(units)
}

// ---------- PDF (đọc từ bộ nhớ đã mở qua FILE_SHARE_READ để không bị khoá khi đang mở trên trình xem PDF) ----------

fn pdf_units(path: &Path) -> Result<Vec<Unit>> {
    let mut bytes = Vec::new();
    open_shared_read(path)?.read_to_end(&mut bytes)?;
    let text = std::panic::catch_unwind(move || pdf_extract::extract_text_from_mem(&bytes))
        .map_err(|_| AppError::msg("Tệp PDF có cấu trúc phức tạp không thể giải mã chữ trực tiếp"))?
        .map_err(|e| {
            AppError::msg(format!(
                "Không đọc được lớp chữ PDF (có thể là bản chụp/scan): {e}"
            ))
        })?;
    let units: Vec<Unit> = text
        .split('\u{c}')
        .enumerate()
        .filter(|(_, t)| !t.trim().is_empty())
        .map(|(i, t)| Unit { locator: format!("Trang {}", i + 1), text: t.trim().to_string() })
        .collect();
    if units.is_empty() {
        return Err(AppError::msg(
            "PDF này là bản chụp scan (không có lớp chữ sẵn). Hãy chụp ảnh trang cần lấy bảng để chuyển bằng công cụ Đổi Ảnh sang Word/Excel.",
        ));
    }
    Ok(units)
}
