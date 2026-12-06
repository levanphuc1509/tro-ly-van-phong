//! Trích xuất nội dung văn bản từ file, chia thành các "đơn vị" có vị trí (locator)
//! để AI trích dẫn: Điều/Chương (txt, md, docx), Slide (pptx), Sheet (xlsx), Trang (pdf).

use std::fs::File;
use std::io::Read;
use std::path::Path;

use quick_xml::events::Event;
use quick_xml::Reader;
use serde::Serialize;
use zip::ZipArchive;

use crate::error::{AppError, Result};
use crate::fs_tree::ext_of;

#[derive(Serialize, Clone, Debug)]
pub struct Unit {
    pub locator: String,
    pub text: String,
}

#[derive(Serialize, Clone, Debug)]
pub struct Extracted {
    pub file_name: String,
    pub path: String,
    pub units: Vec<Unit>,
}

pub fn is_supported(ext: &str) -> bool {
    matches!(ext, "txt" | "md" | "docx" | "xlsx" | "pptx" | "pdf")
}

pub fn extract(path: &Path) -> Result<Extracted> {
    let ext = ext_of(path);
    let units = match ext.as_str() {
        "txt" | "md" => split_by_clause(&read_utf8(path)?),
        "docx" => split_by_clause(&docx_text(path)?),
        "pptx" => pptx_units(path)?,
        "xlsx" => xlsx_units(path)?,
        "pdf" => pdf_units(path)?,
        other => return Err(AppError::msg(format!("Chưa hỗ trợ trích xuất .{other}"))),
    };
    Ok(Extracted {
        file_name: path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default(),
        path: path.to_string_lossy().into_owned(),
        units,
    })
}

pub fn read_utf8(path: &Path) -> Result<String> {
    let bytes = std::fs::read(path)?;
    let bytes = bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(&bytes);
    Ok(String::from_utf8_lossy(bytes).into_owned())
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

// ---------- OOXML (docx / pptx) ----------

fn read_entry(zip: &mut ZipArchive<File>, name: &str) -> Result<String> {
    let mut f = zip
        .by_name(name)
        .map_err(|e| AppError::msg(format!("Thiếu thành phần '{name}' trong file: {e}")))?;
    let mut s = String::new();
    f.read_to_string(&mut s)?;
    Ok(s)
}

/// Lấy chữ trong thẻ `<w:t>` / `<a:t>`, xuống dòng ở cuối mỗi `<w:p>` / `<a:p>`.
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
    ZipArchive::new(File::open(path)?)
        .map_err(|e| AppError::msg(format!("Không mở được file Office (có thể bị hỏng hoặc có mật khẩu): {e}")))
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

// ---------- xlsx ----------

fn xlsx_units(path: &Path) -> Result<Vec<Unit>> {
    use calamine::{open_workbook_auto, Reader as _};
    let mut wb = open_workbook_auto(path)
        .map_err(|e| AppError::msg(format!("Không đọc được file Excel: {e}")))?;
    let mut units = Vec::new();
    for name in wb.sheet_names().to_vec() {
        let Ok(range) = wb.worksheet_range(&name) else { continue };
        let first_row = range.start().map(|(r, _)| r as usize).unwrap_or(0);
        let mut text = String::new();
        for (i, row) in range.rows().enumerate() {
            let cells: Vec<String> = row.iter().map(|c| c.to_string()).collect();
            if cells.iter().all(|c| c.trim().is_empty()) {
                continue;
            }
            text.push_str(&format!("Dòng {}: {}\n", first_row + i + 1, cells.join(" | ")));
        }
        if !text.is_empty() {
            units.push(Unit { locator: format!("Sheet {name}"), text });
        }
    }
    Ok(units)
}

// ---------- pdf ----------

fn pdf_units(path: &Path) -> Result<Vec<Unit>> {
    let p = path.to_path_buf();
    // pdf-extract có thể panic với PDF lạ -> bắt lại để app không sập.
    let text = std::panic::catch_unwind(move || pdf_extract::extract_text(&p))
        .map_err(|_| AppError::msg("Không đọc được PDF này"))?
        .map_err(|e| AppError::msg(format!("Không đọc được PDF (có thể là bản scan, cần OCR): {e}")))?;
    let units: Vec<Unit> = text
        .split('\u{c}') // form-feed ngăn cách trang
        .enumerate()
        .filter(|(_, t)| !t.trim().is_empty())
        .map(|(i, t)| Unit { locator: format!("Trang {}", i + 1), text: t.trim().to_string() })
        .collect();
    if units.is_empty() {
        return Err(AppError::msg("PDF không có lớp chữ (có thể là bản scan, cần OCR)"));
    }
    Ok(units)
}
