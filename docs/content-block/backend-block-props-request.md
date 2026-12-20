# Hướng dẫn coder UI — Block props và Content Editor

Ngày cập nhật: 2026-12-19.

Tài liệu này là contract để coder UI dựng palette, Inspector, preview và payload Save. UI không tự bịa field; luôn đọc `GET /api/content/blocks/registry` hoặc contract fixture tương ứng.

## 1. Tải registry

```http
GET /api/content/blocks/registry
```

Mỗi block có các trường cần dùng:

- `type`: loại block.
- `version`: version props của block.
- `allowed_for`: content type được dùng.
- `supports_children`: có được chứa block con hay không.
- `props_schema`: kiểu và field hợp lệ.
- `editable_fields`: field được sửa trong Inspector.
- `required_fields`: field bắt buộc trước khi Save/Publish.
- `defaults`: giá trị mặc định khi chèn block mới.
- `permissions`: quyền bổ sung nếu có.

Không hardcode danh sách field khác với registry. Cache registry theo `contract_version`/schema version và refresh khi contract thay đổi.

## 2. Danh sách block hiện tại

Có 10 block và tất cả đều được phép dùng cho `article`, `page`, `landing_page`, `product`:

| Block | Props bắt buộc | Children |
|---|---|---|
| `paragraph` | `text: string` | Không |
| `heading` | `text: string`, `level: integer` từ 1 đến 6 | Không |
| `image` | `media_id: string`, `alt: string` | Không |
| `button` | `label: string`, `href: string` | Không |
| `section` | Không | Có |
| `columns` | `count: integer` | Có |
| `column` | Không | Có |
| `product_grid` | `mode: string`, `limit: integer` | Không |
| `post_grid` | `mode: string`, `limit: integer` | Không |
| `cta` | `label: string`, `href: string` | Không |

## 3. Inspector cho paragraph

Schema:

```json
{
  "type": "paragraph",
  "version": 1,
  "props_schema": {
    "type": "object",
    "properties": {
      "text": {"type": "string"}
    },
    "required": ["text"],
    "additionalProperties": false
  },
  "editable_fields": ["text"],
  "required_fields": ["text"]
}
```

UI phải:

1. Hiển thị textarea/rich text control cho `props.text`.
2. Giữ nguyên block `id` khi sửa.
3. Gửi text trong `props`, không gửi `body` thay cho props.
4. Báo lỗi nếu `text` thiếu hoặc không phải string.

Ví dụ block:

```json
{
  "id": "paragraph-1",
  "type": "paragraph",
  "version": 1,
  "props": {"text": "Nội dung đoạn văn"}
}
```

## 4. Inspector cho heading

Schema:

```json
{
  "type": "heading",
  "version": 1,
  "props_schema": {
    "type": "object",
    "properties": {
      "text": {"type": "string"},
      "level": {"type": "integer", "minimum": 1, "maximum": 6}
    },
    "required": ["text", "level"],
    "additionalProperties": false
  },
  "editable_fields": ["text", "level"],
  "required_fields": ["text", "level"]
}
```

UI phải:

1. Hiển thị input/textarea cho `props.text`.
2. Hiển thị select H1–H6 cho `props.level`.
3. Gửi `level` dạng số JSON, không gửi chuỗi `"2"`.
4. Từ chối level nhỏ hơn 1 hoặc lớn hơn 6 trước khi gửi.

Ví dụ block:

```json
{
  "id": "heading-1",
  "type": "heading",
  "version": 1,
  "props": {"text": "Tiêu đề bài viết", "level": 2}
}
```

## 5. Quy tắc block chung

- Chèn block mới: dùng `defaults` từ registry và cấp `id` mới.
- Sửa/move block: giữ nguyên `id`.
- Clone block: cấp ID mới cho block và toàn bộ cây con.
- Không xóa props chưa hiểu của unknown block.
- Không thêm CSS, JavaScript, event handler hoặc HTML raw vào props.
- Block có `supports_children=false` không được gửi `children`.
- Block có `supports_children=true` mới được gửi mảng `children`.
- Kiểm tra `allowed_for` theo content type hiện tại, nhưng backend vẫn là nơi quyết định cuối cùng.

## 6. Document gửi khi Save

```http
PUT /api/admin/posts/{id}/content/{language}
```

Payload:

```json
{
  "expected_version": 3,
  "excerpt": "Tóm tắt bài viết",
  "change_note": "Cập nhật nội dung block",
  "blocks": {
    "schema_version": 1,
    "blocks": [
      {
        "id": "heading-1",
        "type": "heading",
        "version": 1,
        "props": {"text": "Tiêu đề", "level": 2}
      },
      {
        "id": "paragraph-1",
        "type": "paragraph",
        "version": 1,
        "props": {"text": "Nội dung"}
      }
    ]
  }
}
```

Sau response `200`:

1. Lấy `content.version` mới.
2. Thay document local bằng `content.blocks` từ response.
3. Cập nhật history và đặt `dirty=false`.
4. Dùng version mới cho lần Save tiếp theo.

Không gửi đồng thời `body` và `blocks`.

## 7. Lỗi cần hiển thị

| HTTP/code | Xử lý UI |
|---|---|
| `400 missing_prop` | Đánh dấu field bắt buộc bị thiếu |
| `400 invalid_prop_type` | Báo kiểu dữ liệu sai |
| `400 invalid_prop_range` | Báo giá trị ngoài giới hạn, ví dụ heading level 7 |
| `400 unknown_prop` | Xóa field không thuộc schema hoặc giữ block unknown ở chế độ read-only |
| `409` | Giữ document local, tải current version và mở compare |
| `500` | Giữ draft local, hiển thị lỗi và request ID nếu có |

## 8. Checklist trước khi bàn giao

- [ ] Registry được tải qua `/api/content/blocks/registry`.
- [ ] Inspector dựng từ `props_schema`.
- [ ] Paragraph có control `text`.
- [ ] Heading có control `text` và select level 1–6.
- [ ] Save gửi đúng `schema_version`, `type`, `version`, `props`.
- [ ] Clone tạo ID mới.
- [ ] Unknown block không bị mất props.
- [ ] Save thành công cập nhật version ngay trên UI.
- [ ] Test thiếu text, heading level ngoài range và Save stale `409`.

## URL ảnh public

Block image giữ `media_id` để đối chiếu metadata và có thể giữ thêm `media_slug` để renderer tạo URL thân thiện:

```json
{
  "media_id": "492",
  "media_slug": "moccoty.png",
  "alt": "Moccoty"
}
```

Website dùng URL:

```text
/media/moccoty.png
```

Không dùng đường dẫn vật lý `UPLOADS_DIR` trong browser. Nếu block cũ chưa có `media_slug`, backend vẫn dùng URL tương thích `/api/media/{id}/file` cho tới khi UI tải metadata và bổ sung slug.

Renderer public/preview trả block ảnh theo cùng một contract:

```html
<figure><img src="/media/moccoty.png" data-media-id="492" alt="Moccoty" loading="lazy"></figure>
```

`media_slug` là tùy chọn để tương thích document cũ; khi thiếu, renderer dùng `/api/media/{media_id}/file`.
