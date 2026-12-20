# Báo cáo triển khai B3 — Content block service, preview và publication

Ngày báo cáo: 2026-12-17
Trạng thái: **Đang triển khai một phần**

## 1. Phạm vi đã thực hiện

B3 đã nối registry/content block của B1 với schema `contents` và publication pointer của B2.

Luồng hiện có:

```text
validate document → sanitize/validate → render HTML → lưu revision → publish pointer → public read
```

B3 chưa được xem là hoàn tất toàn bộ vì các phần compare, idempotency, audit riêng, CLI và integration proxy vẫn còn thiếu.

## 2. Phần backend đã code

### Validator và sanitizer

Mọi document block đi qua validator trước khi lưu:

- kiểm tra schema version;
- kiểm tra block ID trùng;
- kiểm tra type/version và content type;
- kiểm tra required props và primitive type;
- kiểm tra children policy;
- kiểm tra giới hạn số block và độ sâu;
- kiểm tra URL nguy hiểm;
- giữ unknown block dưới dạng warning theo policy.

HTML/text output được escape và nội dung HTML legacy tiếp tục được sanitize bằng cơ chế hiện có.

### Lưu block document

`WriteContent` đã hỗ trợ document block và lưu:

- `contents.blocks`;
- `contents.blocks_schema_version`;
- `contents.body_format = blocks`;
- HTML render vào `contents.body`;
- `contents.rendered_at`;
- hash, word count và reading time trên HTML render.

Nội dung HTML cũ vẫn dùng `body_format = html` và không bị chuyển đổi tự động.

### Renderer nền tảng

Đã triển khai renderer cơ bản cho:

- `paragraph`;
- `heading`;
- `image`;
- `button`;
- `cta`;
- `section`;
- `column`;
- `columns`;
- `divider`.

Block chưa có renderer riêng không được tự biến thành nội dung khác; validator và policy quyết định việc tiếp tục.

### Preview và registry

Đã thêm:

```text
POST /api/admin/content-blocks/validate
POST /api/admin/content-blocks/preview
GET  /api/content/blocks/registry
```

Preview không ghi database và không cập nhật publication pointer. Validate/preview yêu cầu quyền CMS phù hợp.

### Public publication

Khi publish:

- bài viết được chuyển sang trạng thái published;
- revision current được chọn;
- `content_publications` được tạo hoặc cập nhật trong cùng transaction.

Khi unpublish:

- bài viết chuyển về draft;
- publication pointer tương ứng bị xóa.

Public detail ưu tiên đọc revision được `content_publications` trỏ tới, không đọc draft current tùy ý.

### Restore

Restore chỉ chuyển `is_current` sang revision đã tồn tại, không tạo dòng mới và không sửa lịch sử; Save sau đó mới tạo revision tiếp theo.

## 3. Tệp đã thay đổi

- `src/modules/content_blocks/mod.rs`
- `src/modules/cms/service.rs`
- `src/modules/cms/handler.rs`
- `src/modules/cms/mod.rs`
- `src/modules/mod.rs`

Các migration và checkpoint B2 tiếp tục được giữ nguyên.

## 4. Kiểm thử đã chạy

```text
cargo fmt --check                         PASS
cargo check --all-targets                 PASS
cargo test --lib modules::content_blocks  PASS
```

Kết quả content block:

```text
4 passed; 0 failed
```

Các test đã xác nhận:

- document hợp lệ;
- duplicate block ID bị chặn;
- required props bị chặn;
- unsafe URL bị chặn;
- unknown block được cảnh báo;
- renderer escape được nội dung nguy hiểm;
- block được render thành HTML theo đúng thứ tự.

Các cảnh báo compiler hiện có thuộc các module khác và không làm fail build/test B3 hiện tại.

## 5. Phần B3 còn thiếu

Các mục sau chưa hoàn tất:

- API compare revision;
- idempotency key cho mutation;
- audit log chuyên biệt cho save/preview/publish/restore;
- permission riêng cho `content.view`, `content.edit`, `content.preview`, `content.publish`, `content.restore`;
- CLI validate/preview/publish/revisions;
- HTTP integration test qua backend và UI proxy;
- OpenAPI contract chi tiết cho các route mới;
- renderer đầy đủ cho list/gallery và các block nghiệp vụ;
- kiểm tra reference media/product/post/term trực tiếp với database;
- test concurrent save/publish và conflict `409`;
- test transaction rollback khi render hoặc publication lỗi.

## 6. Trạng thái readiness

```text
schema_ready    = true
registry_ready  = true
validator_ready = true
storage_ready   = true
preview_ready   = true
publication_ready = true (nền tảng cơ bản)
renderer_ready  = partial
api_ready       = partial
cli_ready       = false
proxy_tested    = false
```

## 7. Kết luận

B3 đã có nền tảng backend chạy được cho validate, preview, lưu block, render HTML cơ bản, publish và public read theo publication pointer. Chưa nên phát hành B3 như bản hoàn tất cho production trước khi hoàn thành các mục còn thiếu ở phần 5, đặc biệt là permission chi tiết, idempotency, audit, integration test và OpenAPI.

Chưa commit hoặc push thay đổi B3.

## Cập nhật B3 — 2026-12-18

Đã bổ sung API compare revision chỉ đọc:

```text
POST /api/admin/posts/{id}/content/{language}/compare
```

Payload:

```json
{"from_version": 1, "to_version": 2}
```

Response trả `changed` và danh sách thay đổi theo JSON path, không sửa current revision hoặc publication pointer. Page được resolve bằng entity `page`, article bằng `post`.

B3 chưa đóng production gate. Các phần còn lại cần làm/kiểm chứng là idempotency thống nhất cho mutation, audit riêng cho content, permission chi tiết, HTTP E2E qua proxy/database thật, transaction rollback/concurrent conflict và CLI B3 hoàn chỉnh.
