# Báo cáo hoàn tất triển khai Content Editor Frontend

Ngày cập nhật: 2026-12-18

## Phạm vi đã thực hiện

Đã triển khai content editor cho trang chỉnh sửa article/page theo các tài liệu:

- `docs/content-block/frontend-plan.md`
- `docs/content-block/ui-contract.json`
- `docs/content-block/b4-ui-handoff.md`
- `ui/rule-design/design.md`

Editor được thiết kế theo native DOM/factory function, component hóa và đi qua UI backend proxy.

## 1. Kiến trúc module

Module chính:

- `ui/src/modules/content-editor/content-editor.js`
- `ui/src/modules/content-editor/editor-layout.js`
- `ui/src/modules/content-editor/editor-components.js`
- `ui/src/modules/content-editor/content-contract.js`
- `ui/src/modules/content-editor/content-state.js`
- `ui/src/modules/content-editor/content-commands.js`
- `ui/src/modules/content-editor/content-api.js`
- `ui/src/modules/content-editor/content-renderer.js`
- `ui/src/modules/content-editor/autosave.js`
- `ui/src/modules/content-editor/content-diff.js`
- `ui/src/modules/content-editor/pickers.js`
- `ui/src/modules/content-editor/registry-cache.js`
- `ui/src/modules/content-editor/content-errors.js`

Các component có thể tái sử dụng độc lập:

- `createContentEditor`
- `createEditorToolbar`
- `createBlockTree`
- `createBlockCanvas`
- `createEditorSidebar`
- `createDocumentSettingsPanel`
- `createSeoSettingsPanel`
- `createBlockPalette`
- `createBlockInspector`
- `createValidationSummary`
- `createCategoryTree`
- `createAutosave`
- `renderContentPreview`

## 2. Tích hợp route edit

Editor đã được tích hợp vào:

- `/admin/articles/{id}/edit`
- `/admin/pages/{id}/edit`
- Route tạo mới article/page dùng document rỗng `{ blocks: [] }`.

Dữ liệu cũ chỉ có `body/content` được chuyển thành paragraph block để không mất nội dung.

Metadata và document được tách riêng:

- Metadata: title, slug, excerpt và thông tin hiển thị.
- Document: danh sách block được lưu ở content API.

## 3. Layout editor

Cấu trúc hiển thị:

```text
Header admin
  └── Content editor toolbar cố định
        ├── Tiêu đề bài viết bên trái
        └── Lưu / Preview bên phải

Content editor
  ├── Tree bên trái
  ├── Canvas ở giữa
  └── Sidebar bên phải
```

Đã xử lý:

- Toolbar tách khỏi content editor.
- Toolbar sticky, nền semantic riêng, chiều cao gọn.
- Sidebar sticky, nền semantic riêng và scroll nội bộ.
- Tree, canvas và sidebar có vùng scroll riêng.
- Khóa scroll toàn trang ở trang edit.
- Chỉ trang edit được mở full width; các trang admin khác vẫn giữ max width 1500px.
- Canvas không còn khung bao ngoài và được giới hạn hiển thị khoảng 75% vùng trung tâm.
- Tree rộng 320px để hiển thị cấu trúc block rõ hơn.

## 4. Canvas và block editor

Canvas hỗ trợ:

- Chọn block.
- Hiển thị block theo document.
- Hiển thị block con.
- Inspector chỉnh props block.
- Preview local an toàn.

Đã bỏ tiêu đề và khung thừa quanh canvas theo yêu cầu thiết kế.

Tree hỗ trợ:

- Hiển thị cấu trúc cha/con.
- Chọn block tương ứng trên canvas.
- Scroll nội bộ.
- Giữ ID block ổn định.

## 5. Block palette

Block palette lấy trực tiếp từ `ui-contract.json` và lọc theo `allowed_for`.

Các nhóm được tách rõ:

- Content
- Layout
- Business nếu registry có

Block hiển thị dạng icon + tên, gồm paragraph, heading, image, button, section, columns, column, product grid, post grid và CTA.

Clone block cấp ID mới cho toàn bộ cây con.

## 6. Sidebar

Sidebar có ba tab:

### Hiển thị

- Tên bài viết
- Feature image
- Excerpt
- Status
- Ngày
- Slug
- Author
- Danh mục
- Tags
- Inspector của block đang chọn

### SEO

- SEO title
- SEO description
- Canonical URL
- Robots

### Block

- Thư viện block dựng sẵn theo registry.

Tab sidebar và accordion giữ nguyên trạng thái khi editor render lại:

- Tab Hiển thị/SEO/Block không tự nhảy về tab đầu tiên.
- Accordion Danh mục và Tags giữ nguyên mở/đóng.
- Chọn block không làm mất tab hiện tại.

## 7. Danh mục và checkbox cây

Danh mục dùng API thật qua UI proxy:

```text
GET /api/admin/terms?term_type=category&page=1&per_page=100
```

Đã triển khai:

- Tải nhiều trang nếu tổng số danh mục vượt 100.
- Dựng cây theo `parent_id`.
- Hiển thị checkbox trước tên danh mục.
- Thụt cấp danh mục con.
- Lưu danh sách ID đã chọn vào `category_ids`.
- Hiển thị lỗi trong accordion nếu API lỗi.

Checkbox thay đổi chỉ cập nhật metadata và checkbox hiện tại, không render lại toàn bộ editor hoặc sidebar.

## 8. API client và state

Đã có API boundary cho:

- Registry
- Content document
- Validate
- Preview
- Save draft
- Versions
- Restore
- Publish

Tất cả request đi qua `/api` UI proxy.

Đã bổ sung:

- Chuẩn hóa lỗi 401/403/404/409/422/5xx.
- Giữ `path`, `block_id`, `code` và error details.
- Registry cache theo schema/contract version và ETag metadata.
- Immutable document state.
- Undo/redo.
- Insert/update/move/nest/duplicate/delete.
- Chặn di chuyển block vào cây con của chính nó.
- Unknown block được giữ nguyên khi round-trip.

## 9. Preview, autosave và history

Preview local:

- Render paragraph, heading, image, button/CTA và block con.
- Dùng DOM/textContent.
- Không chạy HTML hoặc script từ props.

Autosave adapter:

- Debounce.
- Queue tuần tự.
- Giữ document mới nhất.
- Trạng thái dirty/saving/saved/error.

History/diff model:

- So sánh theo block ID.
- Nhận diện added/changed/removed.
- Có revision history model.

MediaPicker và LinkPicker:

- Có adapter độc lập.
- Link chỉ cho URL nội bộ hoặc HTTPS.
- Media API thật vẫn có thể nối sau qua adapter.

## 10. Tuân thủ rule design

Editor dùng:

- Font Montserrat kế thừa từ hệ thống.
- Semantic color token cho light/dark.
- Không dùng gradient.
- Không dùng shadow.
- Border 1px.
- Radius không vượt quá 6px trong phần mới.
- Outline 1px và offset 0 theo rule chung.
- Nền toolbar, tree, canvas và sidebar dùng token theme.
- Không khóa màu trắng cho dark theme.

## 11. Kiểm thử

Đã chạy:

```text
npm test -- --run src/modules/content-editor
npm run build
```

Kết quả hiện tại:

- 4 content-editor test files passed.
- 14 content-editor tests passed.
- Vite production build passed.

Các test bao phủ:

- Contract validation.
- Unknown block preservation.
- Immutable state.
- Registry cache.
- Command stack undo/redo.
- Clone ID.
- Error normalization.
- Preview chống script.
- Autosave queue.
- Link policy.
- Revision diff.
- Editor component assembly.
- Preview toggle.

## 12. Phần chưa xác nhận production

Các phần frontend đã có boundary nhưng chưa thể đánh dấu production nếu chưa chạy backend thật:

- Response document chính thức từ backend.
- Validate/preview API thật.
- Autosave save draft thật qua UI proxy.
- Media picker API thật.
- Revision history, restore và publish API thật.
- Conflict `409` qua database thật.
- Public composition đầy đủ theme/template/global block.
- E2E login, proxy và database thật.

Không tự suy đoán payload backend ngoài contract hiện có.

## Kết luận

Content editor frontend đã đạt mức editor UI MVP có thể thao tác độc lập với fixture hoặc API adapter. Các vùng toolbar, tree, canvas, sidebar, palette, inspector, validation, preview, category tree và SEO đã được component hóa. Trạng thái tab, accordion và checkbox được giữ ổn định; thao tác metadata không còn render lại toàn bộ editor. Bước tiếp theo là nối các adapter với OpenAPI/backend production và chạy E2E qua UI proxy.

## Backend handoff sau khi frontend hoàn tất

Backend đã nối các luồng để UI gọi production contract:

- Article/page content dùng đúng entity `post` hoặc `page`.
- Save content nhận `expected_version`, validate block document và ghi revision bất biến.
- Public content chỉ đọc `content_publications`, không lộ draft.
- Publish page/article cập nhật publication pointer.
- Metadata patch nhận `category_ids` và `tag_ids`, kiểm tra term active và thay assignment nguyên tử.
- Detail trả lại category/tag IDs cho checkbox UI.
- B4 public render trả content revision cùng template published, theme published binding và global block dependency snapshot.
- B4 audit ghi render invalidation có fingerprint; publish/update/archive/restore/unpublish đều tạo invalidation.
- CLI B4 bổ sung:

```bash
webshop content invalidations
webshop content process-invalidations --limit 100
webshop content rebuild-invalidations --limit 100
webshop content dependencies 123
```

`rebuild-invalidations` hiện là marker/worker boundary: nó chuyển invalidation sang `processed`; cache backend thật vẫn cần được gắn vào worker trước production scale.

## Luồng UI cần gọi

```text
GET  /api/admin/posts/{id}
GET  /api/admin/posts/{id}/content/{language}
POST /api/admin/content-blocks/validate
POST /api/admin/content-blocks/preview
PUT  /api/admin/posts/{id}/content/{language}
PATCH /api/admin/posts/{id}
POST /api/admin/posts/{id}/publish
POST /api/admin/posts/{id}/unpublish
GET  /api/admin/posts/{id}/content/{language}/versions
POST /api/admin/posts/{id}/content/{language}/versions/{version}/restore
```

Metadata PATCH mẫu:

```json
{
  "title": "Tiêu đề mới",
  "slug": "tieu-de-moi",
  "category_ids": ["1", "2"],
  "tag_ids": ["5"],
  "featured_image_id": "10",
  "visibility": "public"
}
```

Content save mẫu:

```json
{
  "expected_version": 3,
  "excerpt": "Mô tả",
  "change_note": "Cập nhật block",
  "blocks": {
    "schema_version": 1,
    "blocks": []
  }
}
```

UI phải xử lý `401`, `403`, `404`, `409`, `422` và giữ bản local khi `expected_version` bị stale. Không retry tự động bằng payload cũ.

## Trạng thái kiểm chứng

`cargo check --all-targets` và `cargo build --bins` đã pass. Unit test cycle/token đã pass. Còn cần chạy trên database test: login E2E qua middleware, public composition với dữ liệu thật, cache worker thật và migration recovery matrix. Không chạy các kiểm tra này trên database production.
