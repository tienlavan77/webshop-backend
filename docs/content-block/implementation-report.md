
## Backend nối tiếp sau khi UI editor hoàn tất

Sau khi đọc `implementation-report-complete.md`, backend đã nối thêm:

- CMS content write/read chọn đúng `entity_type` `post` hoặc `page` thay vì hardcode `post`.
- Publish/unpublish page cập nhật đúng `content_publications`.
- Public content chỉ đọc publication pointer.
- Metadata patch nhận `category_ids` và `tag_ids`, kiểm tra term active đúng `term_type`, rồi thay assignment trong cùng transaction.
- Detail admin trả lại `category_ids` và `tag_ids` để UI giữ trạng thái checkbox sau reload.
- Preview/validate/restore/publish/unpublish/archive và public render B4 đã có route tương ứng trong OpenAPI.

Các bước kiểm tra production còn lại là chạy `webshop migrate` trên database test, login qua UI proxy, rồi kiểm thử article/page: load → sửa block → validate → preview → save draft → category/tag → publish → public read. Không chạy migration trên site production trong bước này.
