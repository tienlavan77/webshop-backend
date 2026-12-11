# Schema media của Webshop

## CLI và cấu hình hiện tại

CLI đọc cấu hình từ môi trường và file .env trước khi kết nối:
WP_HOST (mặc định 127.0.0.1), WP_PORT (3306), WP_DATABASE,
WP_USER, WP_PASSWORD, WP_TABLE_PREFIX (hoặc WP_PREFIX). Tham số CLI
nếu có sẽ ưu tiên hơn môi trường. Password là giá trị gốc, không URL-encode;
đặt trong dấu nháy đơn khi khai báo trong shell.

Preflight cả media_files và media_metadata:

```bash
webshop wp --module media
```

Người vận hành chủ động ghi dữ liệu sau khi preflight đạt:

```bash
webshop wp --module media --confirm
```

Importer giữ source mapping cũ, bổ sung metadata còn thiếu mà không tạo
trùng attachment. Metadata lặp xung đột, payload PHP không hỗ trợ, đường
dẫn traversal hoặc target đã bị sửa sẽ làm transaction thất bại.
Report có media_metadata_checked/inserted/existing/pending; pending trong
preflight không có nghĩa đã ghi dữ liệu.

WP_UPLOADS_ROOT tùy chọn chỉ định root file WordPress. Khi đặt biến này,
importer kiểm tra path confinement, stream SHA-256 và kích thước file thực;
file thiếu hoặc thay đổi lúc hash sẽ làm preflight fail. Khi không đặt,
chỉ đọc thông tin database, không tự tính checksum. storage_disk là
wordpress_source: importer hiện chưa copy file sang storage Webshop.
width/height lấy từ metadata nguồn; không tuyên bố đã decode ảnh thực.

Mỗi media_file có tối đa một media_metadata. Checksum dùng index thường
vì các attachment riêng biệt có thể chứa nội dung file giống nhau.

Các mục dưới mô tả thêm kế hoạch copy file và đối soát cần hoàn thiện;
không xem commit metadata là đã hoàn tất copy/checksum mọi file.


## `media_files`

| Tên trường | Ý nghĩa |
|---|---|
| `id` | ID nội bộ của file |
| `file_name` | Tên file chuẩn hóa |
| `source_url` | URL file từ WordPress |
| `mime_type` | Kiểu MIME, ví dụ `image/jpeg` |
| `alt` | Văn bản thay thế của ảnh |
| `title` | Tiêu đề media |
| `status` | Trạng thái file, ví dụ `active`, `deleted` |
| `uploaded_by` | User Webshop đã upload |
| `created_at` | Thời gian tạo |
| `updated_at` | Thời gian cập nhật |
| `deleted_at` | Thời gian xóa mềm |
| `source_system` | Hệ thống nguồn, ví dụ `wordpress` |
| `source_id` | ID attachment tại WordPress |

## `media_metadata`

Bảng này lưu các thuộc tính kỹ thuật cố định của file. Metadata không còn dùng cặp động `meta_key`/`meta_value`.

| Tên trường | Ý nghĩa |
|---|---|
| `id` | ID metadata |
| `media_file_id` | Liên kết tới `media_files.id` |
| `value_type` | Kiểu dữ liệu metadata, ví dụ `string`, `json`, `integer` |
| `created_at` | Thời gian tạo |
| `updated_at` | Thời gian cập nhật |
| `original_name` | Tên file gốc |
| `storage_disk` | Loại storage, mặc định `local` |
| `storage_path` | Đường dẫn file trong storage |
| `file_extension` | Phần mở rộng, ví dụ `jpg`, `png` |
| `file_size` | Kích thước file theo byte |
| `width` | Chiều rộng ảnh |
| `height` | Chiều cao ảnh |
| `checksum_sha256` | SHA-256 để kiểm tra file trùng hoặc lỗi |

Quan hệ:

```text
media_files.id
    └── media_metadata.media_file_id
```

Mapping WordPress:

```text
_wp_attachment_image_alt -> media_files.alt
post_title               -> media_files.title
_wp_attached_file        -> media_metadata.storage_path
_wp_attachment_metadata  -> media_metadata.width/height và thông tin kỹ thuật liên quan
```

## Kế hoạch code module media migration

### 1. Source reader

Đọc dữ liệu chỉ từ các bảng WordPress:

```text
shop_posts
shop_postmeta
```

Chọn attachment:

```sql
SELECT ID, post_author, post_date_gmt, post_modified_gmt,
       post_title, post_name, guid, post_mime_type
FROM shop_posts
WHERE post_type = 'attachment'
ORDER BY ID;
```

Đọc metadata cần thiết:

```sql
SELECT post_id, meta_key, meta_value
FROM shop_postmeta
WHERE meta_key IN (
    '_wp_attached_file',
    '_wp_attachment_metadata',
    '_wp_attachment_image_alt'
)
ORDER BY post_id, meta_id;
```

Source database phải được mở ở chế độ read-only trong toàn bộ quá trình.

### 2. Transformer

Mỗi attachment WordPress được chuẩn hóa thành:

```text
MediaFileInput
    file_name
    source_url
    mime_type
    alt
    title
    uploaded_by
    created_at
    updated_at
    source_system
    source_id

MediaMetadataInput
    media_file_id
    value_type
    original_name
    storage_disk
    storage_path
    file_extension
    file_size
    width
    height
    checksum_sha256
```

Quy tắc mapping:

| WordPress source | Webshop target |
|---|---|
| `shop_posts.ID` | `media_files.source_id` |
| `shop_posts.post_name` | `media_files.file_name` |
| `shop_posts.guid` | `media_files.source_url` |
| `shop_posts.post_mime_type` | `media_files.mime_type` |
| `shop_posts.post_title` | `media_files.title` |
| `_wp_attachment_image_alt` | `media_files.alt` |
| `shop_posts.post_author` | `media_files.uploaded_by` qua user mapping |
| `shop_posts.post_date_gmt` | `media_files.created_at` |
| `shop_posts.post_modified_gmt` | `media_files.updated_at` |
| `_wp_attached_file` | `media_metadata.storage_path` |
| `_wp_attachment_metadata` | `original_name`, extension, size, width, height |
| file đọc thực tế | `media_metadata.checksum_sha256` |

Nếu `_wp_attachment_image_alt` không tồn tại, `alt` để `NULL`. Nếu `post_title` rỗng, `title` để `NULL` hoặc dùng tên file đã chuẩn hóa theo policy được duyệt.

### 3. File resolver và checksum

Module phải có một resolver riêng để:

1. Xác định file nguồn từ `_wp_attached_file`.
2. Chặn path traversal và path tuyệt đối ngoài storage root.
3. Kiểm tra file tồn tại và đọc được.
4. Xác định MIME thực tế nếu có thể.
5. Tính SHA-256 theo stream, không nạp toàn bộ file vào memory.
6. Copy file vào storage Webshop bằng đường dẫn tạm.
7. Đổi tên atomically sau khi checksum hoàn tất.

Không ghi `checksum_sha256` trước khi file đích được copy và kiểm tra thành công.

### 4. Importer transaction

Mỗi attachment phải được xử lý theo thứ tự:

```text
preflight source row
    -> resolve source file
    -> copy file tạm
    -> checksum
    -> insert/update media_files
    -> insert/update media_metadata
    -> save migration_entity_maps
    -> commit
```

Mapping bắt buộc:

```text
source_entity_type = attachment
source_entity_id   = shop_posts.ID
 target_entity_type = media_files
```

Fingerprint phải bao gồm ít nhất:

```text
source ID
source URL
mime type
title
alt
storage path
file size
checksum
```

Nếu fingerprint đã tồn tại và không thay đổi, báo `existing`. Nếu source thay đổi, dừng với conflict để review; không ghi đè im lặng.

### 5. Preflight media

Preflight không ghi vào Webshop và phải kiểm tra:

- tổng số attachment;
- attachment thiếu `_wp_attached_file`;
- file nguồn không tồn tại;
- file không đọc được;
- MIME không hợp lệ;
- kích thước hoặc metadata ảnh không nhất quán;
- duplicate source ID;
- duplicate checksum;
- user upload không có mapping;
- path nằm ngoài storage root;
- tên file hoặc extension không hợp lệ.

Báo cáo cần có:

```text
attachments_checked
files_found
files_missing
files_invalid
metadata_checked
duplicates
errors
run_id
```

### 6. Import order

```text
1. users
2. media preflight
3. media file copy và checksum
4. insert media_files
5. insert media_metadata
6. save source mapping
7. reconcile
```

CMS `posts` chỉ được gán `featured_image_id` sau khi attachment mapping đã tồn tại. Không dùng trực tiếp WordPress attachment ID làm Webshop `media_files.id`.

### 7. Reconciliation

Sau khi import:

```text
source attachments
= inserted + existing + explicitly skipped
```

Kiểm tra thêm:

- mỗi `media_metadata.media_file_id` tồn tại trong `media_files`;
- mỗi mapping attachment chỉ trỏ tới một media file;
- checksum trong database khớp file đích;
- `source_id` không bị trùng trong cùng `source_system`;
- file đích nằm trong storage root;
- không có file tạm chưa xử lý;
- lỗi copy/checksum không tạo mapping thành công giả.

### 8. CLI dự kiến

Preflight:

```bash
webshop wp \
  --module media \
  --database=in_test \
  --user=tinsinhphucer \
  --prefix=shop_
```

Import sau khi preflight đạt:

```bash
webshop wp \
  --module media \
  --database=in_test \
  --user=tinsinhphucer \
  --prefix=shop_ \
  --confirm
```

CLI phải hiển thị rõ đây là module `media`, số attachment kiểm tra, số file đã copy, số bản ghi mới, số bản ghi đã tồn tại và lỗi. Không báo commit thành công nếu copy file, checksum, metadata hoặc mapping chưa hoàn tất.

### 9. Phạm vi chưa triển khai

Kế hoạch này chưa tự động xử lý:

```text
media variants/thumbnail generation
remote object storage upload
product_images relationship
content featured_image relationship
CDN invalidation
```

Các phần này chạy sau khi `media_files` và `media_metadata` đã được import và reconcile thành công.
