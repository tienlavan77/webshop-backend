# Báo cáo cập nhật Content Editor và luồng lưu bài

Ngày: 2026-12-18.

## 1. Kết luận hiện tại

Content Editor đã được tích hợp vào trang sửa bài viết và trang. Các thay đổi UI và request đã được kiểm thử bằng API giả lập. **Chưa xác nhận hoàn tất luồng lưu blocks trên backend thật và mở lại bài sau khi lưu.**

Báo cáo này cập nhật trạng thái thực tế sau các sửa lỗi gần đây; không coi những mô tả hoàn tất trong báo cáo cũ là bằng chứng E2E.

## 2. Các phần đã sửa

### Preview

- Bổ sung thông báo cho block rỗng để không còn tạo các phần tử không có nội dung nhìn thấy.
- Ảnh dùng `/api/media/{media_id}/file` khi có media ID.
- Renderer cục bộ tạo DOM/text, loại nội dung script khỏi phần text.
- Đây vẫn là preview đơn giản. Thông báo block rỗng không chứng minh renderer giao diện hoàn chỉnh hoặc preview backend đã hoạt động.

### Sidebar Hiển thị / SEO / Block

- Khi tạo sidebar, tạo sẵn cả ba panel.
- Chuyển tab chỉ đổi `hidden`, `aria-hidden`, trạng thái nút; không tạo lại panel khi bấm tab.
- Có test kiểm tra giữ nguyên tham chiếu DOM khi đổi tab.
- Giới hạn: các thao tác block vẫn gọi `render()` của editor, và hàm này còn thay toàn bộ sidebar. Chưa hoàn tất yêu cầu cập nhật cục bộ cho mọi tương tác editor.

### Mở bài và nội dung cũ

- Đọc metadata qua `GET /api/admin/posts/{id}?language=vi`.
- Đọc document qua `GET /api/admin/posts/{id}/content/vi`.
- Article và page dùng chung route `/api/admin/posts/{id}/content/vi`.
- Nếu chưa có blocks và có nội dung cũ, chuyển body thành paragraph block để đưa vào editor.
- Nếu GET content lỗi, có nhánh fallback từ dữ liệu detail.
- Giới hạn: chuyển HTML cũ thành một paragraph chưa tương đương chuyển đầy đủ HTML sang các block có cấu trúc. Không được coi đã bảo toàn mọi định dạng legacy khi lưu lại.

### Lưu metadata và blocks

Đã xác định lỗi frontend từ payload người dùng cung cấp:

```json
{"title":"Thử nghiệm SEO A","slug":"wp-post-4532","excerpt":null}
```

Payload trên gửi bằng PATCH metadata bị backend trả lỗi. Theo allowlist trong `docs/api-crud.md`, `excerpt` thuộc content và không được gửi trong PATCH metadata.

Đã sửa nút Lưu bài hiện có thành hai request tuần tự:

```http
PATCH /api/admin/posts/{id}
```

```json
{"title":"Thử nghiệm SEO A","slug":"wp-post-4532"}
```

Sau khi PATCH thành công:

```http
PUT /api/admin/posts/{id}/content/vi
```

```json
{
  "expected_version": 1,
  "excerpt": null,
  "change_note": "Cập nhật nội dung",
  "blocks": {
    "schema_version": 1,
    "blocks": [
      {
        "id": "p-1",
        "type": "paragraph",
        "version": 1,
        "props": {"text":"Nội dung bài viết"}
      }
    ]
  }
}
```

- Blocks lấy từ document hiện tại của editor, không gửi trong PATCH metadata.
- PATCH thất bại thì PUT content chưa chạy.
- PATCH và PUT là hai giao dịch riêng: PATCH có thể thành công nhưng PUT thất bại.
- Có test bấm Lưu trên cả article/page: PATCH không có excerpt, PUT có blocks, excerpt và expected_version.

### Danh sách và xóa bài

- Người dùng đã xác nhận xóa hoạt động.
- Response post 53 có `deleted_at`: đây là xóa mềm.
- Danh sách thông thường bỏ qua bản ghi có deleted_at; bộ lọc deleted hiển thị các bản ghi backend trả về.
- Thêm badge Tất cả / Bản nháp / Đã xuất bản / Đã xóa.
- Đếm qua `GET /api/admin/posts/status/counts`; trang page thêm `?content_type=page`.
- Bấm badge gửi status và đặt lại page=1, per_page=20; vẫn giữ lọc danh mục.
- Cụm toolbar hiện có thứ tự: trạng thái → danh mục → Thêm mới; phân trang bên phải.
- Đã thêm route counts vào allowlist UI proxy. Cần tiến trình Rust dùng bản cấu hình mới vì routes.json được nhúng bằng include_str!.

## 3. Những phần chưa hoàn tất hoặc chưa xác nhận

1. Chưa có response PUT content thành công từ backend thật sau lần sửa PATCH cuối cùng.
2. Chưa xác nhận reload giữ đủ blocks, thứ tự và nội dung sau lưu.
3. Save chưa cập nhật version của editor từ response thành công; lưu tiếp có nguy cơ dùng expected_version cũ và gặp 409.
4. Chuẩn hóa version còn cần xử lý trường hợp version nằm bên trong content/document.
5. Luồng tạo bài mới còn cần lấy version hiện tại sau POST, giữ ID đã tạo và tránh POST lại khi người dùng bấm Lưu lần tiếp theo.
6. Nút Save hiện chưa nối đầy đủ chuỗi validate backend → preview backend → save draft. Có adapter không có nghĩa luồng UI đã được tích hợp.
7. PATCH hiện tại chỉ lưu title/slug; category/tag, featured image, visibility và SEO chưa được xác nhận lưu đầy đủ từ màn hình editor.
8. Thông báo Save/load đang đặt trong phần tử sr-only: đã có role nhưng chưa phải thông báo lỗi nhìn thấy rõ trên UI.
9. Khi GET content lỗi, fallback cần cơ chế chặn ghi đè bằng dữ liệu thiếu. Chưa đủ bằng chứng để coi fallback an toàn cho việc lưu.
10. Preview cục bộ không thay thế preview backend; chưa xác nhận registry thật, publish, history, restore hoặc public render qua proxy.
11. Chưa kiểm thử hai tab browser lưu đồng thời, compare/reload khi 409 và bảo toàn bản local.

Các mục trên cần xử lý/kiểm chứng tiếp, không quy hết cho backend.

## 4. Kiểm chứng đã chạy

Lần kiểm tra gần nhất sau sửa excerpt:

```text
npm run check
Vite build: PASS
24 test files: PASS
100 tests: PASS
```

Trong đó resource-page có 10 test, gồm luồng Save article/page với fetch giả lập. Các test này xác nhận request frontend, không chứng minh backend ghi database thành công.

Chưa chạy E2E đăng nhập và lưu bài thật trong lần sửa cuối. Không có bằng chứng đã publish hoặc restore thành công.

Trong phiên có lúc ForgeRust trả search_unavailable; đã dùng đọc trực tiếp khi dịch vụ không khả dụng. Lần sửa PATCH cuối đã xác minh lại createPostEditPage bằng code_search và code_read với checksum mới.

## 5. Thứ tự xử lý tiếp

1. Kiểm tra PUT content thật qua UI proxy: URL, payload, HTTP status và JSON response; không cần cung cấp token/cookie.
2. Sửa chuẩn hóa version và cập nhật state sau Save; kiểm tra lưu hai lần liên tiếp.
3. Kiểm tra mở lại bài để đối chiếu blocks đã lưu; bảo toàn nội dung legacy và chặn ghi đè khi load lỗi.
4. Hoàn thiện luồng tạo mới không sinh trùng bài khi bấm Lưu nhiều lần.
5. Nối metadata/category/tag/SEO đúng contract và hiển thị lỗi tại UI, kèm route/thao tác bị lỗi.
6. Tích hợp validate → preview → draft, sau đó kiểm thử 401/403/409/422/5xx, publish/history/restore.

## 6. File liên quan

- `ui/src/modules/admin/components/resource-page.js`
- `ui/src/modules/admin/components/resource-page.test.js`
- `ui/src/modules/content-editor/content-api.js`
- `ui/src/modules/content-editor/content-api-integration.test.js`
- `ui/src/modules/content-editor/content-editor.js`
- `ui/src/modules/content-editor/editor-layout.js`
- `ui/src/modules/content-editor/content-renderer.js`
- `ui/src/modules/content-editor/editor-components.test.js`
- `server/src/modules/routes.json`
