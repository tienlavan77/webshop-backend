# Kiểm tra lỗi Save từ UI đến backend

## Contract bắt buộc

Request lưu blocks:

```http
PUT /api/admin/posts/{id}/content/vi
Content-Type: application/json
Authorization: Bearer <session-token>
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
        "props": {"text": "Nội dung"}
      }
    ]
  }
}
```

`expected_version` phải lấy từ `GET /api/admin/posts/{id}/content/vi` hoặc response PUT gần nhất. Sau PUT thành công, UI bắt buộc cập nhật version mới; lần lưu sau không được giữ version cũ.

## Phân loại lỗi

- `400`: payload sai schema, thiếu `expected_version`, `schema_version` khác `1`, block sai registry hoặc props không hợp lệ.
- `401/403`: session hoặc quyền CMS.
- `404`: sai ID, language hoặc entity.
- `409`: có phiên khác đã lưu; giữ bản local, tải lại và cho người dùng compare.
- `500`: kiểm tra log Rust và schema database. Migration `20261215004600_content_blocks_schema` phải tồn tại trên đúng database của site; migration tạo `contents.blocks`, `contents.blocks_schema_version`, `contents.rendered_at`.

## Kiểm tra bằng curl

```bash
curl -i -H "Authorization: Bearer $TOKEN" \
  http://127.0.0.1:3300/api/admin/posts/123/content/vi

curl -i -X PUT \
  -H "Authorization: Bearer $TOKEN" \
  -H 'Content-Type: application/json' \
  --data @save-content.json \
  http://127.0.0.1:3300/api/admin/posts/123/content/vi
```

Nếu response PUT là `200`, đọc `content.version` trong JSON và cập nhật state editor. Nếu response là `500`, không sửa SQLx history; kiểm tra `SHOW COLUMNS FROM contents` và log service, sau đó chạy `webshop migrate` đúng site.

## Chuỗi Save metadata + content

1. PATCH metadata chỉ gửi `title`, `slug`, `visibility`, `featured_image_id`, `category_ids`, `tag_ids` khi có thay đổi.
2. Chờ PATCH thành công.
3. PUT content với version hiện tại.
4. Chỉ hiển thị `saved` sau khi cả hai request thành công.
5. Nếu PATCH thành công nhưng PUT lỗi, giữ trạng thái `partial_save` và không gửi lại PATCH không cần thiết.
