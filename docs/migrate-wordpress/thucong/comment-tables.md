# Schema và kế hoạch migrate WordPress comments

Tài liệu này mô tả schema Webshop và kế hoạch chuyển dữ liệu từ:

```text
shop_comments
shop_commentmeta
```

Nguồn WordPress được xem là read-only. Comment có thể thuộc post, product hoặc entity khác đã được Webshop hỗ trợ. Guest comment không tạo user mới.

## 1. WordPress nguồn

### 1.1. `shop_comments`

| Trường nguồn | Ý nghĩa |
|---|---|
| `comment_ID` | ID comment nguồn |
| `comment_post_ID` | ID post/product/order WordPress được comment |
| `comment_author` | Tên người comment |
| `comment_author_email` | Email người comment |
| `comment_author_url` | Website người comment |
| `comment_author_IP` | IP nguồn |
| `comment_date` | Thời gian local của WordPress |
| `comment_date_gmt` | Thời gian UTC |
| `comment_content` | Nội dung comment |
| `comment_karma` | Điểm karma legacy, không phải trường nghiệp vụ Webshop |
| `comment_approved` | Trạng thái duyệt |
| `comment_agent` | User-Agent của client gửi comment |
| `comment_type` | Loại comment, thường là `comment` hoặc review liên quan WooCommerce |
| `comment_parent` | ID comment cha nguồn, `0` nếu là root |
| `user_id` | ID user WordPress, `0` nếu guest |

### 1.2. `shop_commentmeta`

| Trường nguồn | Ý nghĩa |
|---|---|
| `meta_id` | ID metadata nguồn |
| `comment_id` | Liên kết `shop_comments.comment_ID` |
| `meta_key` | Tên metadata |
| `meta_value` | Giá trị metadata |

## 2. Bảng Webshop `comments`

`comments` lưu comment, review hoặc phản hồi gắn với một entity. `author_id` luôn là ID user Webshop; guest dùng `NULL` và giữ snapshot tên/email.

| Tên trường | Kiểu | Bắt buộc | Ý nghĩa |
|---|---|---:|---|
| `id` | `BIGINT UNSIGNED` | Có | ID comment Webshop |
| `entity_type` | `VARCHAR(40)` | Có | `post`, `product`, ... |
| `relation_id` | `BIGINT UNSIGNED` | Có | ID entity Webshop tương ứng |
| `author_id` | `BIGINT UNSIGNED` | Không | Liên kết `users.id`; null cho guest |
| `author_name` | `VARCHAR(255)` | Có | Snapshot tên người comment |
| `author_email` | `VARCHAR(320)` | Không | Snapshot email |
| `author_url` | `VARCHAR(512)` | Không | Website người comment |
| `author_ip` | `VARBINARY(16)` | Không | IP đã chuẩn hóa; chỉ giữ nếu policy cho phép |
| `user_agent` | `VARCHAR(512)` | Không | User-Agent nguồn, có thể rút gọn hoặc bỏ |
| `parent_id` | `BIGINT UNSIGNED` | Không | Comment cha trong Webshop |
| `content` | `TEXT` | Có | Nội dung comment |
| `comment_type` | `VARCHAR(30)` | Có | `comment`, `review`, ... |
| `status` | `VARCHAR(30)` | Có | `pending`, `approved`, `spam`, `trash` |
| `created_at` | `DATETIME(3)` | Có | Thời gian UTC |
| `updated_at` | `DATETIME(3)` | Có | Thời gian cập nhật |
| `source_system` | `VARCHAR(100)` | Không | Ví dụ `wordpress` |
| `source_id` | `VARCHAR(191)` | Không | `shop_comments.comment_ID` |

`relation_id` là polymorphic reference:

```text
entity_type = 'post'    -> posts.id
entity_type = 'product' -> products.id
```

Application service phải xác minh entity trước khi insert vì MariaDB không thể tạo một foreign key tới nhiều bảng theo `entity_type`.

### Schema đề xuất

```sql
CREATE TABLE comments (
    id BIGINT UNSIGNED NOT NULL AUTO_INCREMENT,
    entity_type VARCHAR(40) NOT NULL,
    relation_id BIGINT UNSIGNED NOT NULL,
    author_id BIGINT UNSIGNED NULL,
    author_name VARCHAR(255) NOT NULL,
    author_email VARCHAR(320) NULL,
    author_url VARCHAR(512) NULL,
    author_ip VARBINARY(16) NULL,
    user_agent VARCHAR(512) NULL,
    parent_id BIGINT UNSIGNED NULL,
    content TEXT NOT NULL,
    comment_type VARCHAR(30) NOT NULL DEFAULT 'comment',
    status VARCHAR(30) NOT NULL DEFAULT 'pending',
    created_at DATETIME(3) NOT NULL,
    updated_at DATETIME(3) NOT NULL,
    source_system VARCHAR(100) NULL,
    source_id VARCHAR(191) NULL,
    PRIMARY KEY (id),
    UNIQUE KEY uq_comments_source (source_system, source_id),
    KEY idx_comments_entity_status (entity_type, relation_id, status),
    KEY idx_comments_author (author_id),
    KEY idx_comments_parent (parent_id),
    KEY idx_comments_created (created_at),
    CONSTRAINT fk_comments_author
        FOREIGN KEY (author_id) REFERENCES users(id) ON DELETE SET NULL,
    CONSTRAINT fk_comments_parent
        FOREIGN KEY (parent_id) REFERENCES comments(id) ON DELETE SET NULL
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_unicode_ci;
```

## 3. Bảng Webshop `comment_metadata`

Bảng này giữ metadata mở rộng của comment, đặc biệt là metadata plugin hoặc dữ liệu chưa có cột nghiệp vụ riêng.

| Tên trường | Kiểu | Bắt buộc | Ý nghĩa |
|---|---|---:|---|
| `id` | `BIGINT UNSIGNED` | Có | ID metadata |
| `comment_id` | `BIGINT UNSIGNED` | Có | Liên kết `comments.id` |
| `meta_key` | `VARCHAR(255)` | Có | Tên metadata |
| `meta_value` | `LONGTEXT` | Không | Giá trị metadata nguyên bản/đã chuẩn hóa |
| `value_type` | `VARCHAR(30)` | Có | `string`, `integer`, `decimal`, `boolean`, `json` |
| `created_at` | `TIMESTAMP(6)` | Có | Ngày tạo |
| `updated_at` | `TIMESTAMP(6)` | Có | Ngày cập nhật |

### Schema đề xuất

```sql
CREATE TABLE comment_metadata (
    id BIGINT UNSIGNED NOT NULL AUTO_INCREMENT,
    comment_id BIGINT UNSIGNED NOT NULL,
    meta_key VARCHAR(255) NOT NULL,
    meta_value LONGTEXT NULL,
    value_type VARCHAR(30) NOT NULL DEFAULT 'string',
    created_at TIMESTAMP(6) NOT NULL DEFAULT CURRENT_TIMESTAMP(6),
    updated_at TIMESTAMP(6) NOT NULL DEFAULT CURRENT_TIMESTAMP(6)
        ON UPDATE CURRENT_TIMESTAMP(6),
    PRIMARY KEY (id),
    UNIQUE KEY uq_comment_metadata_key (comment_id, meta_key),
    KEY idx_comment_metadata_comment (comment_id),
    CONSTRAINT fk_comment_metadata_comment
        FOREIGN KEY (comment_id) REFERENCES comments(id) ON DELETE CASCADE
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_unicode_ci;
```

Chỉ migrate metadata cần thiết hoặc đã được phân loại. Không thực thi PHP serialized value.

## 4. Mapping WordPress → Webshop

| WordPress | Webshop |
|---|---|
| `comment_ID` | `comments.source_id` và migration mapping |
| `comment_post_ID` | resolve thành `comments.relation_id` |
| loại object của `comment_post_ID` | `comments.entity_type` |
| `user_id` | resolve user mapping thành `comments.author_id` |
| `comment_author` | `comments.author_name` |
| `comment_author_email` | `comments.author_email` |
| `comment_author_url` | `comments.author_url` |
| `comment_author_IP` | `comments.author_ip` sau chuẩn hóa |
| `comment_agent` | `comments.user_agent` hoặc audit |
| `comment_parent` | resolve thành `comments.parent_id` |
| `comment_content` | `comments.content` |
| `comment_type` | `comments.comment_type` |
| `comment_approved` | `comments.status` |
| `comment_date_gmt` | `comments.created_at` |
| `commentmeta` | `comment_metadata` |

Mapping object:

```text
comment_post_ID -> posts.id    => entity_type='post'
comment_post_ID -> products.id => entity_type='product'
```

Không suy luận `entity_type` chỉ từ số ID. Phải đọc `shop_posts.post_type` hoặc mapping nguồn đã lưu.

## 5. Mapping trạng thái

```text
comment_approved = '1'      -> approved
comment_approved = '0'      -> pending
comment_approved = 'spam'   -> spam
comment_approved = 'trash'  -> trash
comment_approved = 'post-trashed' -> trash
```

Giá trị lạ phải đi vào error report, không tự chuyển thành `approved`.

`comment_karma` không đưa vào `comments`. Nếu cần audit legacy, lưu trong `comment_metadata` với key được duyệt hoặc migration audit.

## 6. Guest và registered user

Registered user:

```text
shop_comments.user_id > 0
    -> migration_entity_maps(users)
    -> comments.author_id
```

Guest:

```text
shop_comments.user_id = 0
    -> comments.author_id = NULL
    -> giữ author_name và author_email snapshot
```

Không tạo user Webshop cho guest comment.

Nếu user WordPress khác `0` nhưng mapping không tồn tại, migration phải báo lỗi mapping; không tự gán guest nếu chưa có policy được duyệt.

## 7. Comment parent

`comment_parent` là ID comment WordPress, không phải ID Webshop.

Quy trình:

```text
1. Import comment root và tạo source mapping.
2. Import comment child hoặc tạo toàn bộ comment trước.
3. Resolve comment_parent qua migration_entity_maps.
4. Cập nhật comments.parent_id.
```

Nếu parent không tồn tại, giữ `parent_id = NULL` chỉ khi policy orphan đã được ghi rõ; nếu không, rollback comment đó/module.

## 8. Kế hoạch code

### 8.1. Source extractor

Đọc read-only:

```text
shop_comments
shop_commentmeta
shop_posts
```

`shop_posts` chỉ dùng để xác định `entity_type` của `comment_post_ID` và resolve mapping post/product.

### 8.2. Transformer

Tạo input:

```text
CommentInput
    entity_type
    relation_source_id
    author_source_id
    author_name
    author_email
    author_url
    author_ip
    user_agent
    parent_source_id
    content
    comment_type
    status
    created_at
    updated_at
    source_system
    source_id

CommentMetadataInput
    comment_source_id
    meta_key
    meta_value
    value_type
```

Ngày ưu tiên `comment_date_gmt`. Nếu là zero date, dùng `comment_date` sau khi chuẩn hóa UTC; nếu cả hai không hợp lệ thì báo lỗi.

IP phải parse về IPv4/IPv6 trước khi lưu `VARBINARY(16)`. User-Agent có thể giới hạn độ dài và phải được redacted nếu chứa dữ liệu không cần thiết.

### 8.3. Importer

Thứ tự an toàn:

```text
1. users mapping
2. posts/products mapping
3. comments root
4. comments child
5. resolve parent_id
6. comment_metadata
7. source mappings và fingerprints
8. reconciliation
```

Mỗi comment và metadata phải được ghi trong transaction. Không tạo metadata nếu comment đích chưa có mapping.

### 8.4. Idempotency

Mapping comment:

```text
source_system = wordpress
source_entity_type = comments
source_entity_id = comment_ID
target_entity_type = comments
target_entity_id = comments.id
source_fingerprint
run_id
```

Mapping metadata có thể dùng `commentmeta.meta_id` làm source ID. Nếu fingerprint khác với lần trước, dừng bằng conflict.

## 9. Preflight

Preflight phải kiểm tra:

- comment source count;
- `comment_post_ID` có mapping post/product;
- `user_id` có mapping user hoặc bằng `0`;
- parent comment có tồn tại;
- status có thuộc danh sách cho phép;
- timestamp hợp lệ;
- content không rỗng nếu policy yêu cầu;
- email hợp lệ khi có email;
- duplicate source ID;
- metadata key/value có thể lưu an toàn;
- entity type không bị suy luận sai.

Preflight không ghi rows vào Webshop.

## 10. Reconciliation

```text
source comments
= comments inserted + existing + explicitly skipped
```

```text
source commentmeta
= comment_metadata inserted + existing + explicitly skipped
```

Kiểm tra thêm:

- mọi `comments.author_id` đều null hoặc tồn tại trong `users`;
- mọi `comments.parent_id` đều tồn tại trong `comments`;
- mọi `comments.relation_id` resolve đúng entity type;
- mọi `comment_metadata.comment_id` tồn tại;
- không có duplicate `(source_system, source_id)`;
- guest comment không tạo user mới.

## 11. CLI dự kiến

Preflight:

```bash
webshop wp \
  --module comments \
  --database=in_test \
  --user=tinsinhphucer \
  --prefix=shop_
```

Import sau khi preflight đạt:

```bash
webshop wp \
  --module comments \
  --database=in_test \
  --user=tinsinhphucer \
  --prefix=shop_ \
  --confirm
```

CLI phải báo riêng:

```text
comments_checked
comments_inserted
comments_existing
metadata_checked
metadata_inserted
skipped
errors
run_id
```

Không báo commit thành công nếu entity mapping, user mapping, parent mapping hoặc transaction metadata chưa hoàn tất.

## 12. Ngoài phạm vi

```text
comment voting
full-text moderation
spam classifier
notification workflow
product review aggregation
comment attachments
```

Các phần này là logic Webshop riêng, không phải bước chuyển đổi trực tiếp từ WordPress.
