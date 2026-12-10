//! Bộ chuyển đổi định dạng văn phòng siêu nhẹ, KHÔNG gọi `powershell.exe` hay thư viện nặng:
//!  1. Word / Excel -> PDF: Gọi TRỰC TIẾP COM `IDispatch` của Windows bằng Rust thuần (`ole32.dll` / `oleaut32.dll`),
//!     không bật tiến trình PowerShell/.NET ngầm (tiết kiệm 50 MB RAM, không nháy cửa sổ, giữ 100% căn lề & phông chữ).
//!  2. Dựng trực tiếp file `.docx` và `.xlsx` chuẩn OOXML bằng crate `zip` có sẵn (0 KB bloatware!),
//!     hỗ trợ giữ đúng kiểu số (Excel tính `SUM` được ngay), kẻ khung bảng, phông Times New Roman cỡ 13.
//!  3. PDF có lớp chữ -> Word / Excel cục bộ hoặc Ảnh chụp Zalo -> Gemini Vision JSON -> Đối chiếu & Lưu Word/Excel.

use std::fs::{self, File};
use std::io::Write;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipWriter};

use crate::error::{AppError, Result};
use crate::fs_tree::sanitize_name;

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
#[serde(rename_all = "camelCase", default)]
pub struct DocTable {
    pub title: String,
    pub rows: Vec<Vec<String>>,
}

/// Cấu trúc JSON trung gian để hiển thị Đối chiếu 2 bên (Ảnh/PDF gốc <-> Kết quả)
/// trước khi xuất ra file `.docx` hoặc `.xlsx` thật.
#[derive(Serialize, Deserialize, Clone, Debug, Default)]
#[serde(rename_all = "camelCase", default)]
pub struct StructuredDoc {
    pub title: String,
    pub paragraphs: Vec<String>,
    pub tables: Vec<DocTable>,
    /// Danh sách các chữ mờ/con dấu đè mà AI không chắc chắn 100% để tô vàng nhắc người dùng kiểm tra
    pub uncertain_items: Vec<String>,
    pub stats_note: String,
}

/// Xuất Word (.doc/.docx) hoặc Excel (.xls/.xlsx) sang PDF chuẩn 100% qua Native Win32 COM `IDispatch` (0% PowerShell).
pub fn office_to_pdf(input: &Path, output_dir: &Path) -> Result<PathBuf> {
    fs::create_dir_all(output_dir)?;
    let stem = input
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| "Van_ban".into());
    let out_pdf = unique_output_path(output_dir, &stem, "pdf");

    let ext = input
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| e.to_lowercase())
        .unwrap_or_default();

    // Tạo bản sao tạm để đọc an toàn ngay cả khi người dùng đang mở chính file đó trên Word/Excel!
    let tmp_in = std::env::temp_dir().join(format!(
        "tlvp_export_{}.{ext}",
        chrono::Local::now().timestamp_millis()
    ));
    crate::fs_tree::copy_shared(input, &tmp_in)?;

    let res = export_via_native_com(&tmp_in, &out_pdf, &ext);
    let _ = fs::remove_file(&tmp_in);
    res?;

    if !out_pdf.exists() {
        return Err(AppError::msg(
            "Microsoft Office chưa tạo được tệp PDF. Hãy kiểm tra máy đã cài Microsoft Word/Excel chưa.",
        ));
    }
    Ok(out_pdf)
}

#[cfg(not(windows))]
fn export_via_native_com(_input: &Path, _output: &Path, _ext: &str) -> Result<()> {
    Err(AppError::msg("Tính năng xuất PDF qua Microsoft Office chỉ hỗ trợ trên Windows"))
}

#[cfg(windows)]
fn export_via_native_com(input: &Path, output: &Path, ext: &str) -> Result<()> {
    use windows::core::{BSTR, GUID, PCWSTR};
    use windows::Win32::Foundation::{VARIANT_BOOL, VARIANT_FALSE, VARIANT_TRUE};
    use windows::Win32::System::Com::{
        CLSIDFromProgID, CoCreateInstance, CoInitializeEx, CoUninitialize, IDispatch,
        CLSCTX_LOCAL_SERVER, COINIT_APARTMENTTHREADED, DISPATCH_METHOD, DISPATCH_PROPERTYGET,
        DISPATCH_PROPERTYPUT, DISPPARAMS,
    };
    use windows::Win32::System::Ole::DISPID_PROPERTYPUT;
    use windows::Win32::System::Variant::{
        VariantClear, VARIANT, VT_BOOL, VT_BSTR, VT_DISPATCH, VT_I4,
    };

    struct ComAptGuard(bool);
    impl Drop for ComAptGuard {
        fn drop(&mut self) {
            if self.0 {
                unsafe { CoUninitialize() };
            }
        }
    }

    fn wide_null(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    fn var_i4(val: i32) -> VARIANT {
        let mut v = VARIANT::default();
        unsafe {
            (*v.Anonymous.Anonymous).vt = VT_I4;
            (*v.Anonymous.Anonymous).Anonymous.lVal = val;
        }
        v
    }

    fn var_bool(val: bool) -> VARIANT {
        let mut v = VARIANT::default();
        unsafe {
            (*v.Anonymous.Anonymous).vt = VT_BOOL;
            (*v.Anonymous.Anonymous).Anonymous.boolVal =
                if val { VARIANT_TRUE } else { VARIANT_FALSE };
        }
        v
    }

    fn var_bstr(s: &str) -> VARIANT {
        let mut v = VARIANT::default();
        unsafe {
            (*v.Anonymous.Anonymous).vt = VT_BSTR;
            (*v.Anonymous.Anonymous).Anonymous.bstrVal = std::mem::ManuallyDrop::new(BSTR::from(s));
        }
        v
    }

    unsafe fn disp_id(disp: &IDispatch, name: &str) -> Result<i32> {
        let w = wide_null(name);
        let ptr = PCWSTR(w.as_ptr());
        let mut id = 0i32;
        unsafe {
            disp.GetIDsOfNames(&GUID::zeroed(), &ptr, 1, 0, &mut id)
                .map_err(|e| AppError::msg(format!("COM không tìm thấy thuộc tính '{name}': {e}")))?;
        }
        Ok(id)
    }

    unsafe fn disp_put(disp: &IDispatch, name: &str, mut val: VARIANT) -> Result<()> {
        let id = unsafe { disp_id(disp, name)? };
        let mut named = DISPID_PROPERTYPUT;
        let params = DISPPARAMS {
            rgvarg: &mut val,
            rgdispidNamedArgs: &mut named,
            cArgs: 1,
            cNamedArgs: 1,
        };
        let res = unsafe {
            disp.Invoke(
                id,
                &GUID::zeroed(),
                0,
                DISPATCH_PROPERTYPUT,
                &params,
                None,
                None,
                None,
            )
        };
        let _ = unsafe { VariantClear(&mut val) };
        res.map_err(|e| AppError::msg(format!("COM đặt '{name}' lỗi: {e}")))
    }

    unsafe fn disp_get_obj(disp: &IDispatch, name: &str) -> Result<IDispatch> {
        let id = unsafe { disp_id(disp, name)? };
        let params = DISPPARAMS::default();
        let mut result = VARIANT::default();
        unsafe {
            disp.Invoke(
                id,
                &GUID::zeroed(),
                0,
                DISPATCH_PROPERTYGET,
                &params,
                Some(&mut result),
                None,
                None,
            )
            .map_err(|e| AppError::msg(format!("COM đọc '{name}' lỗi: {e}")))?;

            let vt = (*result.Anonymous.Anonymous).vt;
            if vt != VT_DISPATCH {
                let _ = VariantClear(&mut result);
                return Err(AppError::msg(format!("'{name}' không trả về đối tượng COM")));
            }
            let obj = (*result.Anonymous.Anonymous)
                .Anonymous
                .pdispVal
                .as_ref()
                .cloned();
            let _ = VariantClear(&mut result);
            obj.ok_or_else(|| AppError::msg(format!("Đối tượng '{name}' rỗng")))
        }
    }

    // Lưu ý: COM IDispatch::Invoke yêu cầu mảng tham số theo thứ tự ĐẢO NGƯỢC (từ tham số cuối lên tham số đầu)!
    unsafe fn disp_call(disp: &IDispatch, name: &str, args_in_normal_order: Vec<VARIANT>) -> Result<VARIANT> {
        let id = unsafe { disp_id(disp, name)? };
        let mut rev_args: Vec<VARIANT> = args_in_normal_order.into_iter().rev().collect();
        let params = DISPPARAMS {
            rgvarg: if rev_args.is_empty() {
                std::ptr::null_mut()
            } else {
                rev_args.as_mut_ptr()
            },
            rgdispidNamedArgs: std::ptr::null_mut(),
            cArgs: rev_args.len() as u32,
            cNamedArgs: 0,
        };
        let mut result = VARIANT::default();
        let invoke_res = unsafe {
            disp.Invoke(
                id,
                &GUID::zeroed(),
                0,
                DISPATCH_METHOD,
                &params,
                Some(&mut result),
                None,
                None,
            )
        };
        for a in &mut rev_args {
            let _ = unsafe { VariantClear(a) };
        }
        invoke_res.map_err(|e| AppError::msg(format!("Gọi lệnh Office '{name}' thất bại: {e}")))?;
        Ok(result)
    }

    unsafe fn extract_dispatch(mut v: VARIANT, label: &str) -> Result<IDispatch> {
        unsafe {
            let obj = if (*v.Anonymous.Anonymous).vt == VT_DISPATCH {
                (*v.Anonymous.Anonymous).Anonymous.pdispVal.as_ref().cloned()
            } else {
                None
            };
            let _ = VariantClear(&mut v);
            obj.ok_or_else(|| AppError::msg(format!("Không mở được '{label}' trong Microsoft Office")))
        }
    }

    let hr = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
    let _guard = ComAptGuard(hr.is_ok());

    let in_str = input.to_string_lossy().into_owned();
    let out_str = output.to_string_lossy().into_owned();

    unsafe {
        match ext {
            "doc" | "docx" => {
                let prog = wide_null("Word.Application");
                let clsid = CLSIDFromProgID(PCWSTR(prog.as_ptr())).map_err(|_| {
                    AppError::msg("Máy chưa cài đặt Microsoft Word nên không thể xuất PDF chuẩn.")
                })?;
                let app: IDispatch = CoCreateInstance(&clsid, None, CLSCTX_LOCAL_SERVER)
                    .map_err(|e| AppError::msg(format!("Không khởi động được Microsoft Word chạy ẩn: {e}")))?;

                let _ = disp_put(&app, "Visible", var_bool(false));
                let _ = disp_put(&app, "DisplayAlerts", var_i4(0)); // wdAlertsNone = 0

                let work_res = (|| -> Result<()> {
                    let docs = disp_get_obj(&app, "Documents")?;
                    // Documents.Open(FileName, ConfirmConversions=false, ReadOnly=true)
                    let doc_var = disp_call(
                        &docs,
                        "Open",
                        vec![var_bstr(&in_str), var_bool(false), var_bool(true)],
                    )?;
                    let doc = extract_dispatch(doc_var, &in_str)?;

                    // Document.ExportAsFixedFormat(OutputFileName, wdExportFormatPDF = 17)
                    let mut export_res = disp_call(
                        &doc,
                        "ExportAsFixedFormat",
                        vec![var_bstr(&out_str), var_i4(17)],
                    );
                    if let Ok(ref mut rv) = export_res {
                        let _ = VariantClear(rv);
                    }
                    // Luôn đóng tài liệu không lưu thay đổi (wdDoNotSaveChanges = 0)
                    if let Ok(mut cv) = disp_call(&doc, "Close", vec![var_i4(0)]) {
                        let _ = VariantClear(&mut cv);
                    }
                    export_res.map(|_| ())
                })();

                // BẮT BUỘC gọi Quit(0) trong mọi trường hợp để không bao giờ rò rỉ tiến trình WINWORD.EXE ngầm ăn RAM!
                if let Ok(mut qv) = disp_call(&app, "Quit", vec![var_i4(0)]) {
                    let _ = VariantClear(&mut qv);
                }
                let _ = VARIANT_BOOL::default();
                work_res
            }
            "xls" | "xlsx" => {
                let prog = wide_null("Excel.Application");
                let clsid = CLSIDFromProgID(PCWSTR(prog.as_ptr())).map_err(|_| {
                    AppError::msg("Máy chưa cài đặt Microsoft Excel nên không thể xuất PDF chuẩn.")
                })?;
                let app: IDispatch = CoCreateInstance(&clsid, None, CLSCTX_LOCAL_SERVER)
                    .map_err(|e| AppError::msg(format!("Không khởi động được Microsoft Excel chạy ẩn: {e}")))?;

                let _ = disp_put(&app, "Visible", var_bool(false));
                let _ = disp_put(&app, "DisplayAlerts", var_bool(false));

                let work_res = (|| -> Result<()> {
                    let books = disp_get_obj(&app, "Workbooks")?;
                    // Workbooks.Open(Filename, UpdateLinks=0, ReadOnly=true)
                    let wb_var = disp_call(
                        &books,
                        "Open",
                        vec![var_bstr(&in_str), var_i4(0), var_bool(true)],
                    )?;
                    let wb = extract_dispatch(wb_var, &in_str)?;

                    // Workbook.ExportAsFixedFormat(xlTypePDF = 0, Filename)
                    let mut export_res = disp_call(
                        &wb,
                        "ExportAsFixedFormat",
                        vec![var_i4(0), var_bstr(&out_str)],
                    );
                    if let Ok(ref mut rv) = export_res {
                        let _ = VariantClear(rv);
                    }
                    if let Ok(mut cv) = disp_call(&wb, "Close", vec![var_bool(false)]) {
                        let _ = VariantClear(&mut cv);
                    }
                    export_res.map(|_| ())
                })();

                // BẮT BUỘC gọi Quit() để đóng sạch tiến trình EXCEL.EXE ẩn
                if let Ok(mut qv) = disp_call(&app, "Quit", vec![]) {
                    let _ = VariantClear(&mut qv);
                }
                work_res
            }
            _ => Err(AppError::msg(
                "Chỉ hỗ trợ xuất PDF trực tiếp từ file Word (.doc, .docx) hoặc Excel (.xls, .xlsx)",
            )),
        }
    }
}

/// Chuyển PDF có sẵn lớp chữ (Digital PDF) sang cấu trúc `StructuredDoc` hoàn toàn Offline trên máy (tốn 0đ API).
pub fn digital_pdf_to_structured(path: &Path) -> Result<StructuredDoc> {
    let extracted = crate::extractor::extract(path)?;
    let mut paragraphs = Vec::new();
    let mut tables = Vec::new();

    for u in extracted.units {
        let mut current_table_rows: Vec<Vec<String>> = Vec::new();
        for line in u.text.lines() {
            let trimmed = line.trim();
            if trimmed.is_empty() {
                continue;
            }
            let cols: Vec<String> = if trimmed.contains('\t') {
                trimmed.split('\t').map(|s| s.trim().to_string()).collect()
            } else if trimmed.contains("   ") {
                trimmed
                    .split("  ")
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(String::from)
                    .collect()
            } else {
                Vec::new()
            };

            if cols.len() >= 2 {
                current_table_rows.push(cols);
            } else {
                if current_table_rows.len() >= 2 {
                    tables.push(DocTable {
                        title: format!("Bảng trích từ {}", u.locator),
                        rows: std::mem::take(&mut current_table_rows),
                    });
                } else {
                    for r in current_table_rows.drain(..) {
                        paragraphs.push(r.join(" "));
                    }
                }
                paragraphs.push(trimmed.to_string());
            }
        }
        if current_table_rows.len() >= 2 {
            tables.push(DocTable {
                title: format!("Bảng trích từ {}", u.locator),
                rows: current_table_rows,
            });
        }
    }

    Ok(StructuredDoc {
        title: extracted.file_name,
        paragraphs,
        tables,
        uncertain_items: vec![],
        stats_note: "Đã trích xuất trực tiếp lớp chữ có sẵn trong PDF ngay trên máy (tốc độ cao, không tốn mạng).".into(),
    })
}

/// Dựng file Word `.docx` thật (chuẩn phông Times New Roman cỡ 13pt hành chính Việt Nam, có bảng kẻ khung rõ ràng).
pub fn write_docx(doc: &StructuredDoc, output_dir: &Path, desired_stem: &str) -> Result<PathBuf> {
    fs::create_dir_all(output_dir)?;
    let stem = sanitize_name(desired_stem).unwrap_or_else(|_| "Van_ban_chuyen_doi".into());
    let stem = stem.strip_suffix(".docx").unwrap_or(&stem);
    let out_path = unique_output_path(output_dir, stem, "docx");

    let file = File::create(&out_path)?;
    let mut zip = ZipWriter::new(file);
    let opts = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);

    zip.start_file("[Content_Types].xml", opts).map_err(zip_err)?;
    zip.write_all(
        br#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types">
  <Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/>
  <Default Extension="xml" ContentType="application/xml"/>
  <Override PartName="/word/document.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml"/>
  <Override PartName="/word/styles.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.styles+xml"/>
</Types>"#,
    )?;

    zip.start_file("_rels/.rels", opts).map_err(zip_err)?;
    zip.write_all(
        br#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
  <Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="word/document.xml"/>
</Relationships>"#,
    )?;

    zip.start_file("word/_rels/document.xml.rels", opts).map_err(zip_err)?;
    zip.write_all(
        br#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
  <Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/styles" Target="styles.xml"/>
</Relationships>"#,
    )?;

    zip.start_file("word/styles.xml", opts).map_err(zip_err)?;
    zip.write_all(
        br#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<w:styles xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
  <w:docDefaults>
    <w:rPrDefault>
      <w:rPr>
        <w:rFonts w:ascii="Times New Roman" w:hAnsi="Times New Roman" w:cs="Times New Roman"/>
        <w:sz w:val="26"/>
        <w:szCs w:val="26"/>
      </w:rPr>
    </w:rPrDefault>
    <w:pPrDefault>
      <w:pPr>
        <w:spacing w:after="120" w:line="312" w:lineRule="auto"/>
      </w:pPr>
    </w:pPrDefault>
  </w:docDefaults>
</w:styles>"#,
    )?;

    let mut body = String::with_capacity(8192);
    if !doc.title.trim().is_empty() {
        body.push_str(&format!(
            r#"<w:p><w:pPr><w:jc w:val="center"/></w:pPr><w:r><w:rPr><w:b/><w:sz w:val="28"/></w:rPr><w:t>{}</w:t></w:r></w:p>"#,
            xml_escape(&doc.title)
        ));
    }
    for p in &doc.paragraphs {
        for line in p.lines() {
            body.push_str(&format!(
                r#"<w:p><w:r><w:t xml:space="preserve">{}</w:t></w:r></w:p>"#,
                xml_escape(line)
            ));
        }
    }
    for tbl in &doc.tables {
        if !tbl.title.trim().is_empty() {
            body.push_str(&format!(
                r#"<w:p><w:r><w:rPr><w:b/></w:rPr><w:t>{}</w:t></w:r></w:p>"#,
                xml_escape(&tbl.title)
            ));
        }
        let max_cols = tbl.rows.iter().map(|r| r.len()).max().unwrap_or(0);
        if max_cols == 0 {
            continue;
        }
        body.push_str(
            r#"<w:tbl><w:tblPr><w:tblW w:w="5000" w:type="pct"/><w:tblBorders>
            <w:top w:val="single" w:sz="6" w:space="0" w:color="333333"/>
            <w:left w:val="single" w:sz="6" w:space="0" w:color="333333"/>
            <w:bottom w:val="single" w:sz="6" w:space="0" w:color="333333"/>
            <w:right w:val="single" w:sz="6" w:space="0" w:color="333333"/>
            <w:insideH w:val="single" w:sz="4" w:space="0" w:color="555555"/>
            <w:insideV w:val="single" w:sz="4" w:space="0" w:color="555555"/>
            </w:tblBorders></w:tblPr>"#,
        );
        for (ri, row) in tbl.rows.iter().enumerate() {
            body.push_str("<w:tr>");
            for ci in 0..max_cols {
                let cell = row.get(ci).map(String::as_str).unwrap_or("");
                let bold = if ri == 0 { "<w:rPr><w:b/></w:rPr>" } else { "" };
                body.push_str(&format!(
                    r#"<w:tc><w:tcPr><w:tcMar><w:top w:w="80" w:type="dxa"/><w:bottom w:w="80" w:type="dxa"/><w:left w:w="120" w:type="dxa"/><w:right w:w="120" w:type="dxa"/></w:tcMar></w:tcPr><w:p><w:r>{bold}<w:t xml:space="preserve">{}</w:t></w:r></w:p></w:tc>"#,
                    xml_escape(cell)
                ));
            }
            body.push_str("</w:tr>");
        }
        body.push_str("</w:tbl><w:p/>");
    }

    let doc_xml = format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
  <w:body>
    {body}
    <w:sectPr>
      <w:pgSz w:w="11906" w:h="16838"/>
      <w:pgMar w:top="1134" w:right="850" w:bottom="1134" w:left="1701"/>
    </w:sectPr>
  </w:body>
</w:document>"#
    );
    zip.start_file("word/document.xml", opts).map_err(zip_err)?;
    zip.write_all(doc_xml.as_bytes())?;
    zip.finish().map_err(zip_err)?;
    Ok(out_path)
}

/// Dựng file Excel `.xlsx` thật (ô số được lưu đúng kiểu Number để Excel tính công thức SUM/AVERAGE được ngay!).
pub fn write_xlsx(doc: &StructuredDoc, output_dir: &Path, desired_stem: &str) -> Result<PathBuf> {
    fs::create_dir_all(output_dir)?;
    let stem = sanitize_name(desired_stem).unwrap_or_else(|_| "Bang_so_lieu".into());
    let stem = stem.strip_suffix(".xlsx").unwrap_or(&stem);
    let out_path = unique_output_path(output_dir, stem, "xlsx");

    let file = File::create(&out_path)?;
    let mut zip = ZipWriter::new(file);
    let opts = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);

    zip.start_file("[Content_Types].xml", opts).map_err(zip_err)?;
    zip.write_all(
        br#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types">
  <Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/>
  <Default Extension="xml" ContentType="application/xml"/>
  <Override PartName="/xl/workbook.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml"/>
  <Override PartName="/xl/worksheets/sheet1.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml"/>
  <Override PartName="/xl/styles.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.styles+xml"/>
</Types>"#,
    )?;

    zip.start_file("_rels/.rels", opts).map_err(zip_err)?;
    zip.write_all(
        br#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
  <Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="xl/workbook.xml"/>
</Relationships>"#,
    )?;

    zip.start_file("xl/_rels/workbook.xml.rels", opts).map_err(zip_err)?;
    zip.write_all(
        br#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
  <Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet" Target="worksheets/sheet1.xml"/>
  <Relationship Id="rId2" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/styles" Target="styles.xml"/>
</Relationships>"#,
    )?;

    zip.start_file("xl/workbook.xml", opts).map_err(zip_err)?;
    zip.write_all(
        br#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<workbook xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships">
  <sheets>
    <sheet name="KetQua" sheetId="1" r:id="rId1"/>
  </sheets>
</workbook>"#,
    )?;

    zip.start_file("xl/styles.xml", opts).map_err(zip_err)?;
    zip.write_all(
        br#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<styleSheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main">
  <fonts count="2">
    <font><sz val="12"/><name val="Times New Roman"/></font>
    <font><b/><sz val="12"/><name val="Times New Roman"/></font>
  </fonts>
  <fills count="3">
    <fill><patternFill patternType="none"/></fill>
    <fill><patternFill patternType="gray125"/></fill>
    <fill><patternFill patternType="solid"><fgColor rgb="FFE8F0FE"/></patternFill></fill>
  </fills>
  <borders count="2">
    <border><left/><right/><top/><bottom/><diagonal/></border>
    <border>
      <left style="thin"><color auto="1"/></left>
      <right style="thin"><color auto="1"/></right>
      <top style="thin"><color auto="1"/></top>
      <bottom style="thin"><color auto="1"/></bottom>
      <diagonal/>
    </border>
  </borders>
  <cellStyleXfs count="1"><xf numFmtId="0" fontId="0" fillId="0" borderId="0"/></cellStyleXfs>
  <cellXfs count="3">
    <xf numFmtId="0" fontId="0" fillId="0" borderId="0" xfId="0"/>
    <xf numFmtId="0" fontId="1" fillId="2" borderId="1" xfId="0" applyFont="1" applyFill="1" applyBorder="1"/>
    <xf numFmtId="0" fontId="0" fillId="0" borderId="1" xfId="0" applyBorder="1" applyAlignment="1"><alignment wrapText="1"/></xf>
  </cellXfs>
</styleSheet>"#,
    )?;

    let mut sheet_rows = String::with_capacity(8192);
    let mut row_idx: usize = 1;

    if !doc.title.trim().is_empty() {
        sheet_rows.push_str(&xlsx_text_cell_row(row_idx, &[doc.title.clone()], 1));
        row_idx += 2;
    }

    if !doc.tables.is_empty() {
        for tbl in &doc.tables {
            if !tbl.title.trim().is_empty() {
                sheet_rows.push_str(&xlsx_text_cell_row(row_idx, &[tbl.title.clone()], 1));
                row_idx += 1;
            }
            for (ri, r) in tbl.rows.iter().enumerate() {
                let style = if ri == 0 { 1 } else { 2 };
                sheet_rows.push_str(&xlsx_mixed_row(row_idx, r, style));
                row_idx += 1;
            }
            row_idx += 1;
        }
    }

    if !doc.paragraphs.is_empty() {
        for p in &doc.paragraphs {
            sheet_rows.push_str(&xlsx_text_cell_row(row_idx, &[p.clone()], 0));
            row_idx += 1;
        }
    }

    let sheet_xml = format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main">
  <cols>
    <col min="1" max="12" width="22" customWidth="1"/>
  </cols>
  <sheetData>
    {sheet_rows}
  </sheetData>
</worksheet>"#
    );
    zip.start_file("xl/worksheets/sheet1.xml", opts).map_err(zip_err)?;
    zip.write_all(sheet_xml.as_bytes())?;
    zip.finish().map_err(zip_err)?;
    Ok(out_path)
}

fn xlsx_col_name(mut col_zero_based: usize) -> String {
    let mut s = Vec::new();
    loop {
        s.push((b'A' + (col_zero_based % 26) as u8) as char);
        if col_zero_based < 26 {
            break;
        }
        col_zero_based = col_zero_based / 26 - 1;
    }
    s.into_iter().rev().collect()
}

fn parse_vn_number(raw: &str) -> Option<f64> {
    let s = raw.trim();
    if s.is_empty() || (s.len() > 1 && s.starts_with('0') && !s.starts_with("0.") && !s.starts_with("0,")) {
        return None;
    }
    let dot_count = s.chars().filter(|&c| c == '.').count();
    let comma_count = s.chars().filter(|&c| c == ',').count();
    let normalized = if dot_count >= 2 && comma_count == 0 {
        s.replace('.', "")
    } else if dot_count == 1 && comma_count == 0 {
        let after = s.split('.').nth(1).unwrap_or("");
        if after.len() == 3 && s.len() >= 5 {
            s.replace('.', "")
        } else {
            s.to_string()
        }
    } else if comma_count == 1 && dot_count == 0 {
        s.replace(',', ".")
    } else {
        s.replace(',', "")
    };
    normalized.parse::<f64>().ok().filter(|v| v.is_finite())
}

fn xlsx_text_cell_row(row_idx: usize, cells: &[String], style: u8) -> String {
    let mut out = format!(r#"<row r="{row_idx}">"#);
    for (ci, val) in cells.iter().enumerate() {
        let addr = format!("{}{}", xlsx_col_name(ci), row_idx);
        out.push_str(&format!(
            r#"<c r="{addr}" s="{style}" t="inlineStr"><is><t xml:space="preserve">{}</t></is></c>"#,
            xml_escape(val)
        ));
    }
    out.push_str("</row>");
    out
}

fn xlsx_mixed_row(row_idx: usize, cells: &[String], style: u8) -> String {
    let mut out = format!(r#"<row r="{row_idx}">"#);
    for (ci, val) in cells.iter().enumerate() {
        let addr = format!("{}{}", xlsx_col_name(ci), row_idx);
        if style != 1 {
            if let Some(num) = parse_vn_number(val) {
                out.push_str(&format!(r#"<c r="{addr}" s="{style}"><v>{num}</v></c>"#));
                continue;
            }
        }
        out.push_str(&format!(
            r#"<c r="{addr}" s="{style}" t="inlineStr"><is><t xml:space="preserve">{}</t></is></c>"#,
            xml_escape(val)
        ));
    }
    out.push_str("</row>");
    out
}

fn unique_output_path(dir: &Path, stem: &str, ext: &str) -> PathBuf {
    let first = dir.join(format!("{stem}.{ext}"));
    if !first.exists() {
        return first;
    }
    for n in 1..200 {
        let p = dir.join(format!("{stem} ({n}).{ext}"));
        if !p.exists() {
            return p;
        }
    }
    dir.join(format!("{stem}_{}.{ext}", chrono::Local::now().timestamp()))
}

fn xml_escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            c if c.is_control() && c != '\n' && c != '\t' => {}
            other => out.push(other),
        }
    }
    out
}

fn zip_err(e: zip::result::ZipError) -> AppError {
    AppError::msg(format!("Lỗi đóng gói file Office: {e}"))
}
