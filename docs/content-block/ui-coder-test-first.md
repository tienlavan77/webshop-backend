# Hướng dẫn coder UI — triển khai và test từ UI xuống backend

Ngày cập nhật: 2026-12-18

Tài liệu này dành cho coder frontend. Mục tiêu là hoàn thiện UI trước, sau đó kiểm thử toàn bộ luồng thật qua UI backend proxy, middleware, API và database test.

## 1. Tài liệu phải đọc

- `docs/content-block/frontend-plan.md`
- `docs/content-block/implementation-report-complete.md`
- `docs/content-block/frontend-backend-integration.md`
- `docs/content-block/ui-contract.json`
- `src/server/openapi.json`

Không tự đoán route hoặc payload ngoài OpenAPI và contract.

## 2. Quy tắc kết nối

- Browser chỉ gọi UI backend proxy bằng đường dẫn `/api`.
- Không gọi trực tiếp port Webshop từ browser.
- Không lưu access token trong document, block props hoặc local recovery data.
- Giữ `site`, `language`, `entity_type` và `entity_id` trong state rõ ràng.
- Mọi mutation phải gửi `expected_version` hiện tại.
- `409` phải giữ bản local và cho người dùng compare/reload; không tự ghi đè.

## 3. Thứ tự code UI

### F0 — Khung route và session

Tạo các route UI:

```text
/admin/articles/{id}/edit
/admin/pages/{id}/edit
/admin/articles/new
/admin/pages/new
```

Tạo API client dùng chung với các trạng thái:

```text
loading | loaded | dirty | saving | saved | stale | error | unavailable
```

### F1 — Load dữ liệu thật

Khi mở editor:

```http
GET /api/admin/posts/{id}
GET /api/admin/posts/{id}/content/{language}
GET /api/content/blocks/registry
GET /api/admin/terms?term_type=category&page=1&per_page=100
GET /api/admin/terms?term_type=tag&page=1&per_page=100
```

Nếu document cũ chỉ có `body`, chuyển thành paragraph block ở lớp adapter UI; không sửa dữ liệu nguồn ngay lúc load.

### F2 — Editor UI

Triển khai và kết nối:

- `BlockCanvas`;
- `BlockTree`;
- `BlockPalette`;
- `BlockInspector`;
- `BlockValidationSummary`;
- document state bất biến;
- insert/edit/move/nest/duplicate/delete;
- undo/redo.

Quy tắc:

- sửa/move giữ nguyên block ID;
- clone cấp ID mới cho toàn bộ cây con;
- không nest vào chính cây con;
- block không hỗ trợ children không nhận child;
- unknown block hiển thị read-only nhưng giữ nguyên props.

### F3 — Metadata và sidebar

Sidebar phải chỉnh được:

- title;
- slug;
- excerpt;
- featured image;
- visibility;
- category IDs;
- tag IDs;
- SEO fields qua API SEO hiện hành.

Payload metadata:

```json
{
  "title": "Tiêu đề",
  "slug": "tieu-de",
  "category_ids": ["1", "2"],
  "tag_ids": ["5"],
  "featured_image_id": "10",
  "visibility": "public"
}
```

Gửi bằng:

```http
PATCH /api/admin/posts/{id}
```

Sau response, cập nhật state từ server; không chỉ cập nhật optimistic state.

### F4 — Validate, preview và save draft

Luồng nút Save:

1. Validate local.
2. Gọi backend validate:

```http
POST /api/admin/content-blocks/validate
```

3. Nếu không có blocker, gọi preview:

```http
POST /api/admin/content-blocks/preview
```

4. Hiển thị preview an toàn, không chạy script/HTML tùy ý.
5. Lưu document:

```http
PUT /api/admin/posts/{id}/content/{language}
```

Payload:

```json
{
  "expected_version": 3,
  "excerpt": "Mô tả",
  "change_note": "Cập nhật nội dung",
  "blocks": {
    "schema_version": 1,
    "blocks": []
  }
}
```

Autosave phải debounce và tuần tự hóa request. Response cũ không được ghi đè state mới.

### F5 — History, publish và restore

Hiển thị history:

```http
GET /api/admin/posts/{id}/content/{language}/versions?page=1&per_page=20
GET /api/admin/posts/{id}/content/{language}/versions/{version}
```

Publish:

```http
POST /api/admin/posts/{id}/publish
```

Restore:

```http
POST /api/admin/posts/{id}/content/{language}/versions/{version}/restore
```

Unpublish:

```http
POST /api/admin/posts/{id}/unpublish
```

Restore chọn revision đã tồn tại làm current; UI thay document/version ngay từ response và không tự publish sau restore.

### F6 — Theme/template/global block/pattern

Dùng các route trong OpenAPI:

```text
/api/admin/content/themes
/api/admin/content/templates
/api/admin/global/blocks
/api/admin/content/patterns
```

Mỗi resource phải có list, create draft, detail, edit, preview, update với `expected_version`, publish, restore và unpublish.

Global block phải hiển thị:

- reference hay snapshot;
- version;
- dependency impact;
- trạng thái draft/published/archived.

Pattern apply phải có preview và diff trước khi tạo revision.

## 4. Kiểm thử UI bắt buộc

### Kiểm thử đăng nhập

- Mở UI khi chưa login: chuyển tới login.
- Login thành công: request có session/bearer qua proxy.
- Token không xuất hiện trong document hoặc local recovery.
- User thiếu quyền thấy `403`.

### Kiểm thử editor

- Load article/page.
- Thêm paragraph, heading, image, button, section.
- Move/nest/clone/delete.
- Undo/redo.
- Reload không mất block/props.
- Unknown block vẫn còn sau round-trip.

### Kiểm thử save và conflict

- Sửa document rồi save.
- Kiểm tra version tăng.
- Mở hai tab, tab thứ hai save trước.
- Tab đầu save phải nhận `409`.
- UI giữ bản local và hiển thị compare/reload.
- Không retry ghi đè tự động.

### Kiểm thử category/tag

- Mở cây category/tag.
- Chọn/bỏ chọn checkbox.
- Save metadata.
- Reload editor.
- Checkbox phải khớp `category_ids`/`tag_ids` từ backend.
- Term không tồn tại phải hiển thị lỗi, không ghi một phần.

### Kiểm thử publication

- Save draft.
- Gọi preview, xác nhận nội dung mới.
- Publish.
- Mở public page, chỉ bản published xuất hiện.
- Sửa draft tiếp theo nhưng chưa publish: public vẫn giữ bản cũ.
- Unpublish: public không còn nội dung.
- Restore: chọn revision hiện có làm current, cập nhật editor ngay, không tự publish; Save sau đó mới tạo revision mới.

### Kiểm thử B4 design system

- Tạo/publish theme.
- Tạo template gắn theme.
- Tạo/publish global block.
- Tạo/publish pattern.
- Apply pattern và xác nhận block IDs mới.
- Tạo cycle reference và xác nhận `409`.
- Publish lại cùng idempotency key không tạo bản ghi trùng.

## 5. Kiểm thử public composition

Sau khi UI publish content, template, theme và global block, gọi qua UI proxy:

```http
GET /api/content/render/post/{id}
```

Response cần có:

```json
{
  "html": "...",
  "version": 3,
  "template": {},
  "theme": {},
  "global_blocks": []
}
```

Kiểm tra:

- draft không xuất hiện;
- archived resource không được dùng;
- public output đổi sau publish;
- global block snapshot giữ đúng version;
- template/theme đúng content type.

## 6. Kiểm thử invalidation từ UI

UI không tự cập nhật trạng thái cache bằng giả định. Sau publish/update:

1. UI hiển thị trạng thái saving/saved.
2. Backend tạo invalidation.
3. Worker/CLI xử lý invalidation.
4. UI gọi public preview lại và nhận output mới.

CLI kiểm tra dành cho môi trường test:

```bash
webshop content invalidations --site <site>
webshop content process-invalidations --site <site> --limit 100
```

## 7. E2E test qua UI proxy

Fixture test phải có:

- database disposable;
- migration đầy đủ;
- admin và user thường;
- login thật;
- UI proxy thật;
- request bearer/session thật;
- database assertion sau mutation.

Không dùng mock response cho test production flow. Mock chỉ dùng cho unit test component.

## 8. Tiêu chí bàn giao UI

UI coder bàn giao khi:

- editor article/page chạy được qua proxy;
- save/preview/publish/restore chạy với database test;
- category/tag lưu và reload đúng;
- conflict `409` được xử lý an toàn;
- B4 theme/template/global/pattern có flow cơ bản;
- public render không lộ draft;
- test UI pass và báo riêng test mock, integration, E2E;
- không còn endpoint hoặc payload tự suy đoán.
