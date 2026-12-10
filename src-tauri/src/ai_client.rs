//! Tầng giao tiếp AI ưu tiên Google Gemini (tương thích cả OpenAI-compatible khác):
//!  1. Nguyên tắc Zero-Hallucination ("Không biết nói Không biết"):
//!     - Tầng 1: Chỉ dùng tài liệu trên máy. Nếu không tìm thấy thông tin, bật cờ `not_found_in_local = true`
//!       để giao diện hiện nút hỏi ý kiến người dùng có muốn tra cứu Cổng thông tin Nhà nước không.
//!  2. Tầng 2 (Chỉ chạy khi người dùng bấm đồng ý):
//!     - Gọi Gemini Interactions API bật `google_search` khoá chặt truy vấn vào Whitelist cổng thông tin Nhà nước
//!       (`chinhphu.vn`, `vanban.chinhphu.vn`, `vbpl.vn`, `dichvucong.gov.vn`, `*.gov.vn`, `thuvienphapluat.vn`, `luatvietnam.vn`)
//!       và lọc lại URL trích dẫn trước khi hiển thị.
//!  3. Gemini Vision: nhận ảnh đã nén từ `img_opt.rs` -> trả về `StructuredDoc` (đoạn văn + bảng biểu + danh sách chữ mờ).

use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::converter::{DocTable, StructuredDoc};
use crate::error::{AppError, Result};
use crate::extractor::Extracted;
use crate::img_opt::OptimizedImage;
use crate::settings::Settings;

const MAX_CONTEXT_CHARS: usize = 80_000;

/// Danh sách tên miền chính thống được phép trích dẫn khi tra cứu văn bản Nhà nước.
const GOV_WHITELIST: [&str; 7] = [
    "gov.vn",
    "chinhphu.vn",
    "vbpl.vn",
    "dichvucong.gov.vn",
    "dangcongsan.vn",
    "thuvienphapluat.vn",
    "luatvietnam.vn",
];

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
#[serde(rename_all = "camelCase", default)]
pub struct Citation {
    pub file: String,
    pub locator: String,
    pub quote: String,
    /// Dùng khi tra cứu từ Cổng thông tin Nhà nước
    pub url: Option<String>,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
#[serde(rename_all = "camelCase", default)]
pub struct Answer {
    #[serde(alias = "answer")]
    pub text: String,
    pub citations: Vec<Citation>,
    pub warnings: Vec<String>,
    /// True khi trong tài liệu trên máy không có thông tin -> UI sẽ hiện nút hỏi ý kiến tra cứu Web Nhà nước
    #[serde(alias = "not_found")]
    pub not_found_in_local: bool,
}

fn instruction(action: &str, question: &str) -> String {
    let base = match action {
        "summarize" => "Tóm tắt các ý chính của các tài liệu đã chọn, gạch đầu dòng rõ ràng, dễ hiểu cho cán bộ văn phòng.".to_string(),
        "compare" => "Đối chiếu các tài liệu: nêu điểm giống nhau, điểm khác nhau và số liệu/điều khoản thay đổi (nếu có).".to_string(),
        "find_clause" => format!("Tìm chính xác các điều khoản, mục hoặc số liệu liên quan đến: {question}"),
        "suggest_edit" => "Đọc bản dự thảo trong tài liệu và góp ý chỉnh sửa lỗi chính tả, thể thức hành chính, diễn đạt hoặc chỗ thiếu sót. Không tự bịa thêm số liệu.".to_string(),
        _ => String::new(),
    };
    match (base.is_empty(), question.trim().is_empty() || action == "find_clause") {
        (true, _) => question.to_string(),
        (false, true) => base,
        (false, false) => format!("{base}\nYêu cầu cụ thể: {question}"),
    }
}

fn build_context(sources: &[Extracted]) -> String {
    let mut budget = MAX_CONTEXT_CHARS;
    let mut out = String::new();
    'outer: for s in sources {
        for u in &s.units {
            if budget == 0 {
                out.push_str("\n[... đã cắt bớt phần sau do văn bản quá dài ...]\n");
                break 'outer;
            }
            let t: String = u.text.chars().take(budget).collect();
            budget -= t.chars().count();
            out.push_str(&format!("[[{} | {}]]\n{}\n", s.file_name, u.locator, t));
        }
    }
    out
}

fn effective_endpoint(cfg: &Settings) -> String {
    let ep = cfg.api_endpoint.trim();
    if ep.is_empty() || cfg.provider == "gemini" && ep.contains("api.openai.com") {
        "https://generativelanguage.googleapis.com/v1beta/openai".into()
    } else {
        ep.trim_end_matches('/').to_string()
    }
}

fn effective_model(cfg: &Settings) -> String {
    let m = cfg.model.trim();
    if m.is_empty() || (cfg.provider == "gemini" && m.starts_with("gpt-")) {
        "gemini-2.5-flash".into()
    } else {
        m.to_string()
    }
}

/// Chuyển các lỗi mạng / quá hạn mức 429 / sai khoá API thành câu tiếng Việt đời thường cho người lớn tuổi dễ hiểu.
fn friendly_api_error(status: reqwest::StatusCode, raw_detail: &str) -> AppError {
    let code = status.as_u16();
    let lower = raw_detail.to_lowercase();
    if code == 429 || lower.contains("quota") || lower.contains("rate limit") || lower.contains("resource_exhausted") {
        return AppError::msg(
            "⏳ AI Gemini miễn phí đang tạm bận do nhận nhiều yêu cầu liên tiếp. Bạn vui lòng đợi khoảng 15 giây rồi bấm lại nhé!",
        );
    }
    if code == 401 || code == 403 || lower.contains("api key not valid") || lower.contains("permission") {
        return AppError::msg(
            "🔑 Mã kết nối Gemini (API Key) chưa đúng hoặc đã hết hiệu lực. Hãy vào '⚙ Cài đặt & Gemini' để kiểm tra lại mã.",
        );
    }
    if code >= 500 {
        return AppError::msg(
            "🌐 Máy chủ AI của Google đang bảo trì hoặc quá tải tạm thời. Vui lòng thử lại sau ít phút.",
        );
    }
    AppError::msg(format!("AI báo lỗi ({code}): {raw_detail}"))
}

fn friendly_net_err(e: reqwest::Error) -> AppError {
    if e.is_timeout() {
        AppError::msg("⏳ Mạng phản hồi quá lâu (hết thời gian chờ). Hãy kiểm tra lại kết nối Wi-Fi/mạng cơ quan rồi thử lại.")
    } else if e.is_connect() {
        AppError::msg("🌐 Không kết nối được Internet. Hãy kiểm tra dây mạng hoặc Wi-Fi của máy tính.")
    } else {
        AppError::msg(format!("🌐 Đường truyền mạng chập chờn: {e}"))
    }
}

/// Kiểm tra nhanh kết nối AI (nút "Kiểm tra kết nối" trong Cài đặt).
pub async fn test_connection(cfg: &Settings) -> Result<String> {
    if cfg.use_mock {
        return Ok("Đang bật chế độ Dùng thử Offline (chưa gọi mạng). Bỏ tick 'Chế độ dùng thử' và dán mã Gemini API Key để dùng AI thật.".into());
    }
    if cfg.api_key.trim().is_empty() {
        return Err(AppError::msg("Chưa nhập mã API Key. Bạn có thể lấy mã miễn phí tại aistudio.google.com/apikey"));
    }
    let url = format!("{}/chat/completions", effective_endpoint(cfg));
    let model = effective_model(cfg);
    let client = reqwest::Client::builder().timeout(Duration::from_secs(25)).build()?;
    let resp = client
        .post(&url)
        .bearer_auth(cfg.api_key.trim())
        .json(&json!({
            "model": model,
            "max_tokens": 30,
            "messages": [{ "role": "user", "content": "Trả lời ngắn gọn: Kết nối thành công" }]
        }))
        .send()
        .await
        .map_err(friendly_net_err)?;
    let status = resp.status();
    let body: serde_json::Value = resp.json().await.unwrap_or_default();
    if !status.is_success() {
        let detail = body["error"]["message"]
            .as_str()
            .or_else(|| body[0]["error"]["message"].as_str())
            .unwrap_or("Kiểm tra lại mã API Key hoặc tên mô hình");
        return Err(friendly_api_error(status, detail));
    }
    let reply = body["choices"][0]["message"]["content"]
        .as_str()
        .unwrap_or("OK")
        .trim();
    Ok(format!("✅ Kết nối Gemini thành công! Mô hình `{model}` phản hồi: “{reply}”"))
}

/// Tầng 1: Hỏi AI CHỈ dựa trên tài liệu trong máy (Cấm bịa đặt).
pub async fn ask(cfg: &Settings, action: &str, question: &str, sources: &[Extracted]) -> Result<Answer> {
    let instr = instruction(action, question);
    if cfg.use_mock || cfg.api_key.trim().is_empty() {
        return Ok(mock(&instr, question, sources));
    }
    ask_grounded_local(cfg, &instr, sources).await
}

fn mock(instr: &str, raw_question: &str, sources: &[Extracted]) -> Answer {
    // Trong chế độ mô phỏng, nếu người dùng hỏi thử một điều không có trong nguồn thì vẫn demo luôn nút tra cứu .gov.vn
    let q_lower = raw_question.to_lowercase();
    if !q_lower.is_empty() && (q_lower.contains("nghị định") || q_lower.contains("luật") || q_lower.contains("quy định mới")) {
        let found_any = sources.iter().any(|s| {
            s.units.iter().any(|u| u.text.to_lowercase().contains(&q_lower))
        });
        if !found_any {
            return Answer {
                text: "(Chế độ dùng thử Offline) Trong các tài liệu đang chọn trên máy không tìm thấy thông tin này. Tôi không tự suy diễn để tránh sai sót.".into(),
                citations: vec![],
                warnings: vec!["Chưa gắn mã Gemini API Key nên đang chạy chế độ mô phỏng.".into()],
                not_found_in_local: true,
            };
        }
    }

    let mut text = format!("(Chế độ dùng thử Offline – hãy dán Gemini API Key trong Cài đặt để bật AI thật)\n\nYêu cầu: {instr}\n\nĐã đọc {} tài liệu trên máy:\n", sources.len());
    let mut citations = Vec::new();
    for s in sources {
        text.push_str(&format!("• {} ({} phần)\n", s.file_name, s.units.len()));
        if let Some(u) = s.units.first() {
            citations.push(Citation {
                file: s.file_name.clone(),
                locator: u.locator.clone(),
                quote: u.text.chars().take(120).collect::<String>().replace('\n', " "),
                url: None,
            });
        }
    }
    Answer {
        text,
        citations,
        warnings: vec![],
        not_found_in_local: false,
    }
}

async fn ask_grounded_local(cfg: &Settings, instr: &str, sources: &[Extracted]) -> Result<Answer> {
    let system = "Bạn là Trợ lý Văn phòng chuẩn xác tuyệt đối. \
NGUYÊN TẮC SỐNG CÒN (CẤM BỊA ĐẶT): \
1. CHỈ ĐƯỢC PHÉP trả lời dựa trên nội dung trong phần NGUỒN được cung cấp bên dưới. \
2. Nếu trong NGUỒN không có thông tin để trả lời câu hỏi, BẮT BUỘC đặt \"notFoundInLocal\": true và ghi rõ trong \"answer\": \"Trong các tài liệu đã chọn trên máy không có thông tin này.\" — TUYỆT ĐỐI KHÔNG tự lấy kiến thức bên ngoài hay suy diễn số liệu, điều luật. \
3. Mỗi nguồn được đánh dấu dạng [[tên file | vị trí]]. Mọi thông tin nêu ra phải trích dẫn đúng 'file' và 'locator' từ dấu [[...]], kèm 'quote' nguyên văn ngắn gọn (dưới 30 từ). \
4. Trả về DUY NHẤT một JSON hợp lệ theo mẫu: \
{\"answer\": \"...\", \"notFoundInLocal\": false, \"citations\": [{\"file\": \"...\", \"locator\": \"...\", \"quote\": \"...\"}]}";

    let user = format!("NGUỒN TÀI LIỆU TRÊN MÁY:\n{}\n\nYÊU CẦU CỦA NGƯỜI DÙNG: {}", build_context(sources), instr);

    let url = format!("{}/chat/completions", effective_endpoint(cfg));
    let client = reqwest::Client::builder().timeout(Duration::from_secs(120)).build()?;
    let resp = client
        .post(url)
        .bearer_auth(cfg.api_key.trim())
        .json(&json!({
            "model": effective_model(cfg),
            "temperature": 0.1,
            "messages": [
                { "role": "system", "content": system },
                { "role": "user", "content": user }
            ]
        }))
        .send()
        .await
        .map_err(friendly_net_err)?;

    let status = resp.status();
    let body: serde_json::Value = resp.json().await.map_err(friendly_net_err)?;
    if !status.is_success() {
        let detail = body["error"]["message"]
            .as_str()
            .or_else(|| body[0]["error"]["message"].as_str())
            .unwrap_or("không rõ nguyên nhân");
        return Err(friendly_api_error(status, detail));
    }
    let content = body["choices"][0]["message"]["content"]
        .as_str()
        .ok_or_else(|| AppError::msg("Phản hồi từ AI không đúng định dạng"))?;
    Ok(parse_answer(content))
}

/// Tầng 2: CHỈ chạy khi người dùng chủ động bấm nút "Đồng ý tìm trên Cổng thông tin Nhà nước".
/// Sử dụng Gemini Interactions API kèm công cụ `google_search` và kiểm duyệt Whitelist tên miền.
pub async fn search_official_gov(cfg: &Settings, question: &str) -> Result<Answer> {
    if question.trim().is_empty() {
        return Err(AppError::msg("Hãy nhập câu hỏi cần tra cứu."));
    }
    if cfg.use_mock || cfg.api_key.trim().is_empty() {
        let encoded_q = question.trim().replace(' ', "+");
        return Ok(Answer {
            text: format!(
                "(Chế độ dùng thử Offline) Khi dán mã Gemini API Key, ứng dụng sẽ tự động tra cứu câu hỏi “{}” trên Cổng thông tin Chính phủ và tóm tắt kèm số hiệu văn bản.\n\nBạn vẫn có thể bấm trực tiếp vào các đường dẫn tra cứu chính thống bên dưới để mở trên trình duyệt:",
                question.trim()
            ),
            citations: vec![
                Citation {
                    file: "Hệ thống Văn bản Quy phạm Pháp luật Chính phủ".into(),
                    locator: "vanban.chinhphu.vn".into(),
                    quote: "Tra cứu trực tiếp trên Cổng thông tin Chính phủ".into(),
                    url: Some(format!("https://www.google.com/search?q=site:chinhphu.vn+OR+site:vbpl.vn+{encoded_q}")),
                },
                Citation {
                    file: "Cổng Dịch vụ công Quốc gia".into(),
                    locator: "dichvucong.gov.vn".into(),
                    quote: "Tra cứu thủ tục hành chính & biểu mẫu".into(),
                    url: Some(format!("https://www.google.com/search?q=site:dichvucong.gov.vn+{encoded_q}")),
                },
            ],
            warnings: vec![],
            not_found_in_local: false,
        });
    }

    let model = effective_model(cfg);
    let prompt = format!(
        "Bạn là chuyên viên tra cứu văn bản pháp luật & hành chính Nhà nước Việt Nam.\n\
Hãy dùng Google Search để tra cứu thông tin chính xác cho câu hỏi sau, CHỈ ưu tiên lấy nguồn từ các cổng thông tin chính thức của Nhà nước Việt Nam \
(chinhphu.vn, vanban.chinhphu.vn, vbpl.vn, dichvucong.gov.vn, các trang *.gov.vn) và nguồn tra cứu hiệu lực văn bản uy tín (thuvienphapluat.vn, luatvietnam.vn).\n\
Yêu cầu bắt buộc:\n\
- Nêu rõ Số hiệu văn bản, Ngày ban hành, Cơ quan ban hành và Tình trạng hiệu lực (nếu xác định được).\n\
- Nếu không tìm thấy văn bản chính thức nào quy định rõ, phải nói thẳng là chưa tìm thấy văn bản chính thức, tuyệt đối không tự bịa số hiệu nghị định/thông tư.\n\n\
Câu hỏi cần tra cứu: {question}"
    );

    let client = reqwest::Client::builder().timeout(Duration::from_secs(90)).build()?;
    // Gọi Gemini Interactions API chuẩn mới nhất với công cụ google_search
    let resp = client
        .post("https://generativelanguage.googleapis.com/v1beta/interactions")
        .header("x-goog-api-key", cfg.api_key.trim())
        .header("Api-Revision", "2026-05-20")
        .json(&json!({
            "model": model,
            "input": prompt,
            "tools": [{ "type": "google_search" }]
        }))
        .send()
        .await?;

    if resp.status().is_success() {
        let body: serde_json::Value = resp.json().await?;
        let mut out_text = String::new();
        let mut citations = Vec::new();
        let mut filtered_out = 0usize;

        if let Some(steps) = body["steps"].as_array() {
            for st in steps {
                if st["type"].as_str() == Some("model_output") {
                    if let Some(contents) = st["content"].as_array() {
                        for c in contents {
                            if let Some(t) = c["text"].as_str() {
                                if !out_text.is_empty() {
                                    out_text.push('\n');
                                }
                                out_text.push_str(t);
                            }
                            if let Some(anns) = c["annotations"].as_array() {
                                for a in anns {
                                    if let Some(url) = a["url"].as_str() {
                                        let title = a["title"].as_str().unwrap_or("Nguồn tra cứu");
                                        if is_whitelisted_url(url) || is_whitelisted_url(title) {
                                            if !citations.iter().any(|x: &Citation| x.url.as_deref() == Some(url)) {
                                                citations.push(Citation {
                                                    file: title.to_string(),
                                                    locator: "Cổng thông tin chính thống".into(),
                                                    quote: "Bấm để mở trang gốc trên trình duyệt".into(),
                                                    url: Some(url.to_string()),
                                                });
                                            }
                                        } else {
                                            filtered_out += 1;
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }

        if !out_text.trim().is_empty() {
            let mut warnings = Vec::new();
            if filtered_out > 0 {
                warnings.push(format!(
                    "Đã tự động ẩn {filtered_out} đường dẫn ngoài danh sách trang chính thống để đảm bảo độ tin cậy."
                ));
            }
            if citations.is_empty() {
                let encoded_q = question.trim().replace(' ', "+");
                citations.push(Citation {
                    file: "Mở kết quả đối chiếu trên chinhphu.vn & vbpl.vn".into(),
                    locator: "Kiểm chứng trực tiếp".into(),
                    quote: "Bấm để kiểm tra văn bản gốc trên Cổng thông tin Chính phủ".into(),
                    url: Some(format!("https://www.google.com/search?q=site:chinhphu.vn+OR+site:vbpl.vn+{encoded_q}")),
                });
            }
            return Ok(Answer {
                text: out_text,
                citations,
                warnings,
                not_found_in_local: false,
            });
        }
    }

    // Fallback sang generateContent REST cổ điển kèm google_search nếu Interactions chưa bật cho model đang chọn
    let gen_url = format!(
        "https://generativelanguage.googleapis.com/v1beta/models/{}:generateContent",
        model
    );
    let resp2 = client
        .post(&gen_url)
        .header("x-goog-api-key", cfg.api_key.trim())
        .json(&json!({
            "contents": [{ "parts": [{ "text": prompt }] }],
            "tools": [{ "google_search": {} }]
        }))
        .send()
        .await
        .map_err(friendly_net_err)?;

    let status2 = resp2.status();
    let body2: serde_json::Value = resp2.json().await.map_err(friendly_net_err)?;
    if !status2.is_success() {
        let detail = body2["error"]["message"].as_str().unwrap_or("Không gọi được công cụ tra cứu");
        return Err(friendly_api_error(status2, detail));
    }

    let text = body2["candidates"][0]["content"]["parts"]
        .as_array()
        .map(|parts| {
            parts
                .iter()
                .filter_map(|p| p["text"].as_str())
                .collect::<Vec<_>>()
                .join("\n")
        })
        .unwrap_or_default();

    let mut citations = Vec::new();
    if let Some(chunks) = body2["candidates"][0]["groundingMetadata"]["groundingChunks"].as_array() {
        for ch in chunks {
            if let Some(uri) = ch["web"]["uri"].as_str() {
                let title = ch["web"]["title"].as_str().unwrap_or("Nguồn tra cứu");
                if is_whitelisted_url(uri) || is_whitelisted_url(title) {
                    citations.push(Citation {
                        file: title.to_string(),
                        locator: "Cổng thông tin chính thống".into(),
                        quote: "Bấm để mở trang gốc trên trình duyệt".into(),
                        url: Some(uri.to_string()),
                    });
                }
            }
        }
    }
    if citations.is_empty() {
        let encoded_q = question.trim().replace(' ', "+");
        citations.push(Citation {
            file: "Tra cứu đối chiếu trên chinhphu.vn / vbpl.vn".into(),
            locator: "Cổng thông tin Chính phủ".into(),
            quote: "Bấm để xem trực tiếp danh sách văn bản gốc".into(),
            url: Some(format!("https://www.google.com/search?q=site:chinhphu.vn+OR+site:vbpl.vn+{encoded_q}")),
        });
    }

    Ok(Answer {
        text: if text.trim().is_empty() {
            "Không tìm thấy văn bản chính thống phù hợp.".into()
        } else {
            text
        },
        citations,
        warnings: vec![],
        not_found_in_local: false,
    })
}

fn is_whitelisted_url(url_or_title: &str) -> bool {
    let lower = url_or_title.to_lowercase();
    GOV_WHITELIST.iter().any(|d| lower.contains(d))
}

/// Dùng Gemini Vision bóc tách Ảnh chụp công văn / bảng biểu đã nén -> `StructuredDoc` để xuất ra Word / Excel.
pub async fn extract_image_to_structured(cfg: &Settings, opt_img: &OptimizedImage, file_name: &str) -> Result<StructuredDoc> {
    let stats = format!(
        "Đã tối ưu ảnh bằng Rust: {} KB → {} KB ({}×{} px) để gửi nhanh & nét chữ cao.",
        opt_img.orig_kb, opt_img.compressed_kb, opt_img.width, opt_img.height
    );

    if cfg.use_mock || cfg.api_key.trim().is_empty() {
        return Ok(StructuredDoc {
            title: format!("Bản xem trước mẫu từ ảnh {file_name}"),
            paragraphs: vec![
                "CỘNG HÒA XÃ HỘI CHỦ NGHĨA VIỆT NAM".into(),
                "Độc lập - Tự do - Hạnh phúc".into(),
                "(Đang ở chế độ Dùng thử Offline — hãy dán Gemini API Key trong Cài đặt để AI đọc chữ và bảng thật từ ảnh chụp này)".into(),
            ],
            tables: vec![DocTable {
                title: "Bảng số liệu mẫu (xuất thử sang Excel tính SUM được ngay)".into(),
                rows: vec![
                    vec!["STT".into(), "Nội dung hạng mục".into(), "Số lượng".into(), "Thành tiền (VNĐ)".into()],
                    vec!["1".into(), "Giấy in A4 văn phòng".into(), "15".into(), "1.125.000".into()],
                    vec!["2".into(), "Mực máy in Canon".into(), "4".into(), "880.000".into()],
                ],
            }],
            uncertain_items: vec!["Chế độ thử nghiệm: chưa gọi Gemini Vision thật".into()],
            stats_note: stats,
        });
    }

    let system = "Bạn là chuyên gia số hoá văn bản hành chính và bảng biểu kế toán Việt Nam. \
Hãy đọc thật kỹ hình ảnh tài liệu/công văn được gửi (kể cả chữ có dấu đỏ đè lên) và trả về DUY NHẤT một JSON chuẩn theo cấu trúc: \
{ \
  \"title\": \"Tiêu đề chính hoặc trích yếu văn bản\", \
  \"paragraphs\": [\"Đoạn văn 1 (giữ đúng dấu tiếng Việt, số ký hiệu, ngày tháng)\", \"Đoạn văn 2...\"], \
  \"tables\": [ \
    { \"title\": \"Tên bảng (nếu có)\", \"rows\": [[\"Cột 1\", \"Cột 2\"], [\"Giá trị 1\", \"1250000\"]] } \
  ], \
  \"uncertainItems\": [\"Ghi rõ những từ/con số bị mờ hoặc con dấu che mà bạn không chắc chắn 100% để người dùng kiểm tra lại\"] \
} \
Lưu ý: \
- TUYỆT ĐỐI KHÔNG bịa chữ không có trên ảnh. Chữ nào mờ không đọc được hãy ghi [chữ mờ] và liệt kê vào uncertainItems. \
- Trong bảng số liệu, giữ nguyên con số chính xác từng chữ số.";

    let data_url = format!("data:{};base64,{}", opt_img.mime, opt_img.base64_data);
    let url = format!("{}/chat/completions", effective_endpoint(cfg));
    let client = reqwest::Client::builder().timeout(Duration::from_secs(120)).build()?;
    let resp = client
        .post(url)
        .bearer_auth(cfg.api_key.trim())
        .json(&json!({
            "model": effective_model(cfg),
            "temperature": 0.1,
            "messages": [
                { "role": "system", "content": system },
                {
                    "role": "user",
                    "content": [
                        { "type": "text", "text": "Hãy bóc tách toàn bộ chữ và bảng biểu trong ảnh tài liệu này sang JSON chuẩn." },
                        { "type": "image_url", "image_url": { "url": data_url } }
                    ]
                }
            ]
        }))
        .send()
        .await
        .map_err(friendly_net_err)?;

    let status = resp.status();
    let body: serde_json::Value = resp.json().await.map_err(friendly_net_err)?;
    if !status.is_success() {
        let detail = body["error"]["message"]
            .as_str()
            .or_else(|| body[0]["error"]["message"].as_str())
            .unwrap_or("không rõ nguyên nhân");
        return Err(friendly_api_error(status, detail));
    }
    let content = body["choices"][0]["message"]["content"]
        .as_str()
        .ok_or_else(|| AppError::msg("Phản hồi nhận diện ảnh không đúng định dạng"))?;

    let mut parsed = parse_structured_doc(content);
    parsed.stats_note = stats;
    Ok(parsed)
}

fn strip_code_fence(content: &str) -> &str {
    let t = content.trim();
    let t = t
        .strip_prefix("```json")
        .or_else(|| t.strip_prefix("```JSON"))
        .or_else(|| t.strip_prefix("```"))
        .unwrap_or(t);
    t.trim().trim_end_matches("```").trim()
}

fn parse_answer(content: &str) -> Answer {
    let clean = strip_code_fence(content);
    serde_json::from_str::<Answer>(clean).unwrap_or_else(|_| {
        let lower = content.to_lowercase();
        let not_found = lower.contains("không có thông tin") || lower.contains("không tìm thấy");
        Answer {
            text: content.to_string(),
            citations: vec![],
            warnings: vec![],
            not_found_in_local: not_found,
        }
    })
}

fn parse_structured_doc(content: &str) -> StructuredDoc {
    let clean = strip_code_fence(content);
    serde_json::from_str::<StructuredDoc>(clean).unwrap_or_else(|_| StructuredDoc {
        title: "Nội dung nhận diện từ ảnh".into(),
        paragraphs: content.lines().map(|l| l.to_string()).collect(),
        tables: vec![],
        uncertain_items: vec!["Mô hình trả về văn bản tự do thay vì bảng cấu trúc — hãy kiểm tra lại trước khi lưu.".into()],
        stats_note: String::new(),
    })
}
