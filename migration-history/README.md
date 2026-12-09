# Retired migration history

Các SQL trong thư mục này **không thuộc thư mục migration chạy tự động**.
Chúng là bản sao nguyên byte từ commit `3809b0d` để giữ SHA-384 của lịch sử SQLx:

- `20261127000100`: cấp admin cho tài khoản cá nhân;
- `20261127000200`: reset mật khẩu cho tài khoản cá nhân;
- `20261129000200`: bảng worker chưa được backend Webshop triển khai.

`run_migrations()` chỉ đưa một bản ghi lưu trữ vào bộ kiểm tra khi version đó đã có
trong `_sqlx_migrations`. SQLx xác minh checksum/dirty state và bỏ qua SQL đã áp dụng.
Database mới không nạp hay chạy các SQL này. Không sửa byte, checksum hoặc đánh dấu
migration thành công để bỏ qua lỗi. Không dùng thư mục này làm migration source.

Bảng worker có sẵn trên database cũ không bị xóa tự động; cần kiểm tra dependency
và backup trước khi quyết định dọn dữ liệu. Code Webshop hiện không còn dùng
`app_settings`, `projects` hoặc worker legacy; các migration tương ứng không nằm
trong `migrations/`.
