# Contract frontend cho lưu article/page

Frontend phải tách dữ liệu thành hai nhóm. Metadata ghi vào `posts`; nội dung ghi vào `contents`. Không gửi chung hai nhóm trong một request.

## 1. Đọc dữ liệu trước khi mở editor

```http
GET /api/admin/posts/{id}?language=vi
GET /api/admin/posts/{id}/content/vi
```

Từ metadata lấy `title`, `slug`, `visibility`, `featured_image_id`, `category_ids`, `tag_ids`. Từ content lấy `excerpt`, `body`, `blocks`, `version`.

Nếu `blocks` khác `null`, editor dùng document đó. Nếu `blocks` là `null` và `body` có dữ liệu, UI chỉ dùng fallback legacy để hiển thị; không tự coi fallback là document đã chuyển đổi hoàn chỉnh.

## 2. PATCH metadata — bảng `posts`

```http
PATCH /api/admin/posts/{id}
Content-Type: application/json
```

Payload cho phép:

```json
{
  "title": "Tiêu đề bài viết",
  "slug": "tieu-de-bai-viet",
  "parent_id": null,
  "featured_image_id": "10",
  "visibility": "public",
  "category_ids": ["2", "5"],
  "tag_ids": ["8", "9"]
}
```

Quy tắc thu thập:

- `title`, `slug`: lấy từ form metadata.
- `parent_id`: ID bài cha dạng chuỗi hoặc `null`.
- `featured_image_id`: ID `media_files.id`, không dùng ID ảnh WordPress.
- `visibility`: chỉ `public` hoặc `private`.
- `category_ids`, `tag_ids`: mảng ID term dạng chuỗi; lấy từ API terms và giữ lại khi reload.
- Chỉ gửi field có thay đổi; payload không được rỗng.
- Không gửi `status`, `published_at`, `deleted_at`, `excerpt`, `body` hoặc `blocks` trong PATCH.

## 3. PUT content — bảng `contents`

```http
PUT /api/admin/posts/{id}/content/{language}
Content-Type: application/json
```

Payload khi editor dùng blocks:

```json
{
  "expected_version": 1,
  "excerpt": "Đoạn tóm tắt",
  "change_note": "Cập nhật nội dung",
  "blocks": {
    "schema_version": 1,
    "blocks": [
      {
        "id": "p-1",
        "type": "paragraph",
        "version": 1,
        "props": {"text": "Nội dung bài viết"}
      }
    ]
  }
}
```

Payload legacy HTML có thể dùng `body` thay cho `blocks`:

```json
{
  "expected_version": 1,
  "excerpt": "Tóm tắt",
  "body": "<p>Nội dung HTML cũ</p>",
  "change_note": "Cập nhật HTML"
}
```

Không gửi đồng thời `body` và `blocks` để tránh hai nguồn nội dung cạnh tranh. Khi có `blocks`, backend tự render thành `body`, đặt `body_format` là `blocks`, tính hash/số từ/thời gian đọc và tạo version mới.

## 4. Quy trình nút Save

1. Lấy `content.version` hiện tại.
2. Gửi PATCH metadata nếu metadata dirty.
3. Chờ PATCH thành công.
4. Gửi PUT content với `expected_version` hiện tại.
5. Từ response PUT lấy `content.version` mới và cập nhật state.
6. Chỉ hiển thị `saved` sau khi các request cần thiết đều thành công.

Nếu PATCH thành công nhưng PUT thất bại, hiển thị `partial_save`, giữ document local và không gửi lại PATCH nếu metadata không đổi.

## 5. Cập nhật UI ngay sau revision mutation

UI không chờ reload trang sau khi mutation thành công:

- **Save (`PUT`)**: thay document local bằng response `Content`, cập nhật `version`, `is_current`, `body`, `blocks`, xóa `dirty` và cập nhật history bằng cách chèn version mới.
- **Restore (`POST .../versions/{version}/restore`)**: response là content revision đã chọn. Thay document/editor state bằng response, cập nhật `version` và đánh dấu `dirty = false`; không thêm revision mới vào history.
- **Delete (`DELETE .../versions/{version}`)**: xóa version khỏi danh sách history local. Nếu version đang mở trong compare panel thì đóng panel hoặc yêu cầu chọn version khác. Không đổi current document nếu xóa thành công.
- **Publish**: cập nhật metadata `status` và publication indicator từ response hoặc reload detail nhẹ; không tự sửa document.

Sau restore, lần Save kế tiếp dùng `expected_version` bằng version vừa được restore và lúc đó mới tạo version mới.

## 6. Mã lỗi frontend phải xử lý

| HTTP | Ý nghĩa | UI xử lý |
|---|---|---|
| 400 | Payload sai schema, block/term/ID không hợp lệ | Hiển thị lỗi tại field/block, không retry tự động |
| 401 | Hết phiên | Refresh session hoặc đưa về login |
| 403 | Không có quyền article/page | Hiển thị quyền bị từ chối |
| 404 | Sai ID/language hoặc resource không tồn tại | Dừng Save, reload danh sách |
| 409 | `expected_version` cũ | Giữ bản local, compare/reload, không ghi đè |
| 500 | Lỗi backend/database/migration | Giữ draft local, báo lỗi và ghi request ID |

## 7. Publish

Sau khi Save draft thành công, publish bằng:

```http
POST /api/admin/posts/{id}/publish
```

Publish chọn current content version và ghi con trỏ vào `content_publications`. Save draft không tự publish.

## Xóa revision lịch sử

```http
DELETE /api/admin/posts/{id}/content/{language}/versions/{version}
```

Chỉ xóa được revision không phải `is_current` và không được `content_publications` trỏ tới. Xóa revision current hoặc public trả `409`; revision không tồn tại trả `404`. UI không được tự chọn revision khác làm current khi xóa.
