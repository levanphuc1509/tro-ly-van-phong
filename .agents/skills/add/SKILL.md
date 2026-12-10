---
name: add
description: >-
  Trả lời nhanh câu hỏi phụ hoặc ghi nhận ý tưởng bổ sung của người dùng (khi người dùng gõ @add, /add, hoặc hỏi chen ngang)
  mà KHÔNG làm gián đoạn, chệch hướng hay mất tiến độ công việc chính đang triển khai.
---

# Skill `@add` — Hỏi Đáp Phụ & Ghi Nhận Ý Tưởng Song Song

Kích hoạt skill này bất cứ khi nào tin nhắn của người dùng có chứa `@add` (hoặc `/add`), hoặc khi người dùng hỏi một câu hỏi bên lề trong lúc dự án đang triển khai dở một hạng mục chính.

## Quy trình xử lý bắt buộc

1. **Giữ nguyên mạch việc chính (Zero Context Loss):**
   - **KHÔNG** hủy bỏ kế hoạch (`update_steps`), không dừng các tác vụ ngầm (`run_command` / subagent đang chạy), và không tự ý sửa đổi kiến trúc đang làm dở trừ khi người dùng yêu cầu đổi hướng rõ ràng.
2. **Trả lời câu hỏi `@add` ngắn gọn, đời thường (Vibe-Coding Friendly):**
   - Đặt câu trả lời cho phần `@add` trong một khung riêng dễ nhìn ở đầu phản hồi:
     > 💡 **Giải đáp nhanh (`@add`):** ...
   - Giải thích súc tích, dễ hiểu, không dùng thuật ngữ code phức tạp nếu không cần thiết.
   - Nếu nội dung `@add` là một **ý tưởng tính năng mới** chưa cần code ngay, hãy ghi nhận ngắn gọn vào mục *Ý tưởng chờ triển khai / Backlog* trong `AGENTS.md` (nếu phù hợp) để không bị quên.
3. **Quay lại / Tiếp tục ngay công việc chính:**
   - Ngay bên dưới khung `@add`, tiếp tục thực thi các bước tool/code của nhiệm vụ chính đang dang dở và báo cáo tiến độ bình thường.
