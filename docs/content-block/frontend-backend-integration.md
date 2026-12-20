# Hướng dẫn coder UI — tích hợp Content Block với Webshop backend

## Chuẩn bị

Đọc:

- `docs/content-block/frontend-plan.md`;
- `docs/content-block/implementation-report-complete.md`;
- `docs/content-block/ui-contract.json`;
- `src/server/openapi.json`.

Mọi request đi qua UI backend proxy tại `/api`. Không gọi trực tiếp port Webshop từ browser và không lưu access token trong document.

## Article/page editor flow

1. Load metadata bằng `GET /api/admin/posts/{id}`.
2. Load document bằng `GET /api/admin/posts/{id}/content/{language}`.
3. Load registry bằng `GET /api/content/blocks/registry`.
4. Dựng palette theo `allowed_for`.
5. Dựng inspector theo `props_schema`, `required_fields`, enum, min/max và UI hints.
6. Khi sửa, giữ nguyên block ID; clone phải cấp ID mới.
7. Validate bằng `POST /api/admin/content-blocks/validate`.
8. Preview bằng `POST /api/admin/content-blocks/preview`.
9. Save draft bằng `PUT /api/admin/posts/{id}/content/{language}` và gửi `expected_version`. Payload phải có `blocks` đúng envelope `{schema_version: 1, blocks: [...]}` khi editor đang dùng blocks; không gửi `excerpt` trong PATCH metadata.
10. Lưu metadata/category/tag bằng `PATCH /api/admin/posts/{id}`.
11. Publish bằng `POST /api/admin/posts/{id}/publish`.
12. Reload public để xác nhận chỉ revision đã publish xuất hiện.

## Conflict và trạng thái UI

- `401`: đưa về login/session refresh.
- `403`: hiển thị không đủ quyền.
- `404`: resource không còn hoặc không thuộc site.
- `409`: giữ document local, hiển thị compare/reload; không tự ghi đè.
- Nếu PUT trả `500`, kiểm tra migration content-block trên đúng database/site trước khi retry; không retry liên tục từ UI.
- `422`: đánh dấu lỗi theo `path`/`block_id`.
- `5xx`: giữ draft local, cho retry có kiểm soát.

UI phải có trạng thái `dirty`, `saving`, `saved`, `error`, `stale`, `loading`, `empty` và `unavailable`.

## Category/tag

- Load category: `GET /api/admin/terms?term_type=category&page=1&per_page=100`.
- Load tag: `GET /api/admin/terms?term_type=tag&page=1&per_page=100`.
- Gửi IDs dạng chuỗi trong `category_ids` và `tag_ids`.
- Sau PATCH, dùng response metadata để giữ checkbox.
- Không tự tạo term giả khi API lỗi.

## B4 design system UI

Các resource dùng các route trong `src/server/openapi.json`:

- `/api/admin/content/themes`
- `/api/admin/content/templates`
- `/api/admin/global/blocks`
- `/api/admin/content/patterns`

Luồng mỗi resource: list → create draft → edit → preview → update với `expected_version` → publish. Global block cần hiển thị reference/snapshot, version và dependency impact. Pattern apply phải hiển thị diff trước khi tạo revision.

## Public preview

Gọi `GET /api/content/render/{entity_type}/{id}` chỉ sau khi content có publication pointer. Response có `html`, revision, template, theme và global block composition. UI không được render draft như public.

## Test bắt buộc

- Round-trip unknown block không mất props.
- Clone ID mới.
- Nest/move cycle bị chặn.
- Validate lỗi theo path.
- Preview không chạy script.
- Save stale version trả `409`.
- Category/tag reload giữ checkbox.
- Publish rồi public render chỉ thấy bản published.
- Sau PUT thành công, lấy `content.version` từ response và dùng làm `expected_version` cho lần lưu tiếp theo.
- Login thật qua proxy với database test.
- Loading/empty/error/stale/unavailable states.
