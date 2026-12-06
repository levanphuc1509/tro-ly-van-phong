//! Tầng giao tiếp AI. Hiện có 2 chế độ:
//!  - Mô phỏng (mock): không gọi mạng, dùng để thử giao diện.
//!  - OpenAI-compatible `/chat/completions`: chạy được với nhiều dịch vụ/máy chủ cục bộ.
//! TODO: thay/bổ sung bằng backend ZeroClaw khi có đặc tả API (thêm 1 hàm cùng chữ ký `ask_*`).

use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::error::{AppError, Result};
use crate::extractor::Extracted;
use crate::settings::Settings;

const MAX_CONTEXT_CHARS: usize = 80_000;

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
pub struct Citation {
    pub file: String,
    pub locator: String,
    #[serde(default)]
    pub quote: String,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
pub struct Answer {
    #[serde(alias = "answer")]
    pub text: String,
    #[serde(default)]
    pub citations: Vec<Citation>,
    #[serde(default)]
    pub warnings: Vec<String>,
}

fn instruction(action: &str, question: &str) -> String {
    let base = match action {
        "summarize" => "Tóm tắt các ý chính của các nguồn đã chọn, gạch đầu dòng ngắn gọn.".to_string(),
        "compare" => "Đối chiếu các nguồn: nêu điểm giống, điểm khác và mâu thuẫn (nếu có).".to_string(),
        "find_clause" => format!("Tìm các điều khoản/đoạn liên quan đến: {question}"),
        "suggest_edit" => "Đọc bản nháp trong các nguồn và đề xuất chỉnh sửa (diễn đạt, lỗi, thiếu sót). Không tự viết lại toàn bộ.".to_string(),
        _ => String::new(),
    };
    match (base.is_empty(), question.trim().is_empty() || action == "find_clause") {
        (true, _) => question.to_string(),
        (false, true) => base,
        (false, false) => format!("{base}\nYêu cầu thêm: {question}"),
    }
}

fn build_context(sources: &[Extracted]) -> String {
    let mut budget = MAX_CONTEXT_CHARS;
    let mut out = String::new();
    'outer: for s in sources {
        for u in &s.units {
            if budget == 0 {
                out.push_str("\n[... đã cắt bớt do quá dài ...]\n");
                break 'outer;
            }
            let t: String = u.text.chars().take(budget).collect();
            budget -= t.chars().count();
            out.push_str(&format!("[[{} | {}]]\n{}\n", s.file_name, u.locator, t));
        }
    }
    out
}

pub async fn ask(cfg: &Settings, action: &str, question: &str, sources: &[Extracted]) -> Result<Answer> {
    let instr = instruction(action, question);
    if cfg.use_mock || cfg.api_endpoint.trim().is_empty() {
        return Ok(mock(&instr, sources));
    }
    ask_openai_compatible(cfg, &instr, sources).await
}

fn mock(instr: &str, sources: &[Extracted]) -> Answer {
    let mut text = format!("(Chế độ mô phỏng – chưa gọi AI thật)\n\nYêu cầu: {instr}\n\nĐã đọc {} nguồn:\n", sources.len());
    let mut citations = Vec::new();
    for s in sources {
        text.push_str(&format!("• {} – {} mục\n", s.file_name, s.units.len()));
        if let Some(u) = s.units.first() {
            citations.push(Citation {
                file: s.file_name.clone(),
                locator: u.locator.clone(),
                quote: u.text.chars().take(120).collect::<String>().replace('\n', " "),
            });
        }
    }
    text.push_str("\nKhi cấu hình API thật, câu trả lời sẽ nằm ở đây kèm trích dẫn.");
    Answer { text, citations, warnings: vec![] }
}

async fn ask_openai_compatible(cfg: &Settings, instr: &str, sources: &[Extracted]) -> Result<Answer> {
    let system = "Bạn là trợ lý văn phòng. CHỈ dùng thông tin trong các nguồn được cung cấp; \
nếu không có, hãy nói rõ là không tìm thấy. Mỗi nguồn được đánh dấu dạng [[tên file | vị trí]]. \
Trả về DUY NHẤT một JSON: {\"answer\": string, \"citations\": [{\"file\": string, \"locator\": string, \"quote\": string}]}. \
'file' và 'locator' phải lấy đúng từ dấu [[...]]; 'quote' là trích đoạn ngắn (dưới 25 từ).";
    let user = format!("NGUỒN:\n{}\n\nYÊU CẦU: {}", build_context(sources), instr);

    let url = format!("{}/chat/completions", cfg.api_endpoint.trim_end_matches('/'));
    let client = reqwest::Client::builder().timeout(Duration::from_secs(120)).build()?;
    let mut req = client.post(url).json(&json!({
        "model": cfg.model,
        "temperature": 0.2,
        "messages": [
            { "role": "system", "content": system },
            { "role": "user", "content": user }
        ]
    }));
    if !cfg.api_key.trim().is_empty() {
        req = req.bearer_auth(cfg.api_key.trim());
    }
    let resp = req.send().await?;
    let status = resp.status();
    let body: serde_json::Value = resp.json().await?;
    if !status.is_success() {
        let detail = body["error"]["message"].as_str().unwrap_or("không rõ nguyên nhân");
        return Err(AppError::msg(format!("API trả lỗi {status}: {detail}")));
    }
    let content = body["choices"][0]["message"]["content"]
        .as_str()
        .ok_or_else(|| AppError::msg("Phản hồi API không đúng định dạng"))?;
    Ok(parse_answer(content))
}

fn parse_answer(content: &str) -> Answer {
    let t = content.trim();
    let t = t.strip_prefix("```json").or_else(|| t.strip_prefix("```")).unwrap_or(t);
    let t = t.trim().trim_end_matches("```").trim();
    serde_json::from_str::<Answer>(t).unwrap_or_else(|_| Answer {
        text: content.to_string(),
        citations: vec![],
        warnings: vec!["Mô hình không trả về trích dẫn có cấu trúc.".into()],
    })
}
