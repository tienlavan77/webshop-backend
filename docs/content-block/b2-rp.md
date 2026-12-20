# Báo cáo triển khai B2 — Content block storage và recovery

Ngày báo cáo: 2026-12-17
Trạng thái: **Hoàn tất**

## 1. Phạm vi

B2 triển khai lớp lưu trữ cho nội dung dạng block trên nền `contents` hiện có, đồng thời bổ sung cơ chế checkpoint và recovery an toàn cho migration.

B2 không triển khai API chỉnh sửa block, renderer HTML, editor frontend hoặc MCP.

## 2. Thay đổi schema

Migration: `20261215004600_content_blocks_schema`

Đã bổ sung vào bảng `contents`:

- `blocks JSON NULL`: document block gốc.
- `blocks_schema_version SMALLINT UNSIGNED NULL`: phiên bản schema của document.
- `rendered_at DATETIME(3) NULL`: thời điểm render HTML thành công.
- `idx_contents_blocks_schema_version`.
- `idx_contents_format` trên entity, relation, language và body format.

Đã tạo bảng `content_publications` để tách con trỏ bản public khỏi trạng thái draft/current của `contents`.

Bảng có:

- định danh entity, relation và ngôn ngữ;
- `content_id` tham chiếu `contents.id`;
- `published_version`, `published_at`, `published_by`;
- unique publication theo entity/ngôn ngữ;
- foreign key bảo vệ content và người xuất bản.

Migration không cập nhật các dòng `contents` hiện có, không tự chuyển HTML sang blocks và không tự tạo publication record.

## 3. Tương thích dữ liệu cũ

Các bản ghi HTML hiện có tiếp tục dùng:

- `body_format = html`;
- `body` làm nguồn nội dung;
- `blocks = NULL`;
- nguyên vẹn `content_hash`, `version`, `is_current` và dữ liệu văn bản.

Không thay đổi ý nghĩa của `is_current`, không thay đổi lịch sử SQLx và không sửa dữ liệu WordPress nguồn.

## 4. Recovery và checkpoint

Đã cập nhật:

- profile migration cho blog/shop;
- migration checkpoint catalog;
- rollback SQL dùng cho disposable/dev;
- recovery test bảo đảm migration có thể tiếp tục tại từng checkpoint.

Checkpoint của migration B2 gồm 6 bước độc lập:

1. thêm `blocks`;
2. thêm `blocks_schema_version`;
3. thêm `rendered_at`;
4. thêm index schema version;
5. thêm index body format;
6. tạo `content_publications`.

Runner nhận diện bước đã hoàn tất, không chạy lại DDL và giữ nguyên dữ liệu khi migration bị gián đoạn.

## 5. Kết quả kiểm thử

Đã chạy thành công:

```text
cargo fmt --check
cargo check --all-targets
cargo test --lib infrastructure::database::recovery::tests::checkpoint_catalog_covers_immutable_migrations
cargo test --lib modules::content_blocks -- --nocapture
```

Kết quả content block:

```text
3 passed; 0 failed
```

Recovery matrix disposable:

```text
Verified 243 interrupted migration checkpoints across 58 migrations
1 passed; 0 failed
```

Recovery test cũng xác nhận một dòng `contents` HTML hiện hữu vẫn giữ nguyên body, hash, version, current state và không bị tự ghi `blocks`.

Các cảnh báo compiler hiện có thuộc module khác, không làm fail build hoặc test B2.

## 6. Phân loại trạng thái sau B2

```text
schema_ready   = true
registry_ready = true  (từ B1)
renderer_ready = false
api_ready      = false
```

B2 chỉ cung cấp nền schema và recovery. Chưa có endpoint để tạo/sửa/publish block và chưa có renderer production.

## 7. Tệp chính

- `migrations/20261215004600_content_blocks_schema.up.sql`
- `migrations/20261215004600_content_blocks_schema.down.sql`
- `migration-history/schema-checkpoints.json`
- `src/infrastructure/database/profile.rs`
- `src/infrastructure/database/recovery.rs`
- `src/modules/content_blocks/mod.rs`
- `docs/content-block/b2.md`

## 8. Bước tiếp theo

B3 triển khai API và service cho content block:

- đọc document và registry;
- validate document trước khi lưu;
- operation plan có optimistic version check;
- tạo draft version;
- preview/render HTML;
- publish qua `content_publications`;
- phân quyền và audit log.

Chưa commit hoặc push thay đổi B2.
