# Backend review sau báo cáo frontend — 2026-12-18

## Kết quả đối chiếu

Frontend đã dùng đúng hướng cho chuỗi metadata rồi content, nhưng lỗi Save cần tách theo HTTP status. Backend nhận `PUT /api/admin/posts/{id}/content/{language}` với `expected_version`; khi editor gửi blocks, body phải có envelope `schema_version` và `blocks`.

Các điểm backend đã sửa:

- OpenAPI khai báo trường `blocks` trong `cms_WriteContent`.
- Route content history, version detail và restore xác định đúng entity `page` hoặc `post`; page không còn bị truy vấn như post.
- Metadata category/tag của page đọc đúng `term_assignments.entity_type`.
- Route thống kê bài dùng `/api/admin/posts/status/counts`.

## Hướng dẫn coder frontend kiểm tra Save

1. Load content trước khi sửa và lấy `content.version` làm `expected_version`.
2. PATCH metadata riêng; không gửi `excerpt` hoặc `blocks` trong PATCH.
3. PUT content với `{expected_version, excerpt, change_note, blocks}`.
4. Chỉ đánh dấu Saved sau khi cả hai request thành công.
5. Gán `content.version` từ response PUT vào editor state.
6. Lần lưu tiếp theo phải dùng version mới.
7. Với `409`, giữ document local và yêu cầu reload/compare.
8. Với `500`, không retry vô hạn; kiểm tra migration/schema đúng database site.

## Kiểm tra database khi PUT trả 500

```sql
SHOW COLUMNS FROM contents;
```

Phải có `blocks`, `blocks_schema_version`, `rendered_at`. Nếu thiếu, chạy migration bằng CLI của đúng site/database rồi thử lại.

## Trạng thái xác nhận

`cargo fmt --check`, `cargo check --all-targets` và JSON validation của OpenAPI đã pass. Chưa coi Save là E2E pass cho đến khi UI gửi request qua proxy thật và nhận HTTP 200 từ database site đang chạy.
