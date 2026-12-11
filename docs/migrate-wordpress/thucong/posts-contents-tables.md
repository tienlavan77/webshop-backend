# Schema và kế hoạch migrate WordPress posts/contents

Tài liệu này thống nhất với:

- `media-files-tables.md`
- `terms-table.md`

Mô hình tách entity bài viết/trang (`posts`) khỏi nội dung chi tiết (`contents`). Media dùng `media_files`/`media_metadata`; taxonomy dùng `terms`/`term_assignments`.

## 1. Phạm vi nguồn

Chỉ xử lý hai loại CMS trong `shop_posts`:

```sql
post_type IN ('post', 'page')
```

Mapping:

```text
shop_posts (post/page) -> posts
shop_posts (post/page) -> contents(entity_type='post')
shop_postmeta          -> featured image reference khi có _thumbnail_id
```

Không xử lý trong module này:

```text
attachment       -> media module
product          -> product module
product_variation -> variants/attributes module
shop_order       -> orders module
shop_coupon      -> coupons module
```

## 2. Bảng `posts`

`posts` lưu định danh, trạng thái và quan hệ của bài viết/trang.

| Tên trường | Kiểu | Bắt buộc | Ý nghĩa |
|---|---|---:|---|
| `id` | `BIGINT UNSIGNED` | Có | ID nội bộ Webshop |
| `content_type` | `VARCHAR(30)` | Có | `article` hoặc `page` |
| `author_id` | `BIGINT UNSIGNED` | Không | Liên kết `users.id` |
| `parent_id` | `BIGINT UNSIGNED` | Không | Bài viết/trang cha trong `posts` |
| `title` | `VARCHAR(255)` | Có | Tiêu đề |
| `slug` | `VARCHAR(255)` | Có | Slug URL |
| `featured_image_id` | `BIGINT UNSIGNED` | Không | Liên kết `media_files.id` |
| `status` | `VARCHAR(30)` | Có | `draft`, `pending_review`, `scheduled`, `published`, `archived` |
| `visibility` | `VARCHAR(30)` | Có | `public`, `private`, `password_protected` |
| `published_at` | `DATETIME(3)` | Không | Thời gian xuất bản UTC |
| `created_at` | `TIMESTAMP(6)` | Có | Ngày tạo |
| `updated_at` | `TIMESTAMP(6)` | Có | Ngày cập nhật |
| `deleted_at` | `DATETIME(3)` | Không | Xóa mềm |
| `source_system` | `VARCHAR(100)` | Không | Ví dụ `wordpress` |
| `source_id` | `VARCHAR(191)` | Không | `shop_posts.ID` nguồn |

`menu_order` không đưa vào Webshop vì không cần giữ thứ tự menu WordPress.

Schema đề xuất:

```sql
CREATE TABLE posts (
    id BIGINT UNSIGNED NOT NULL AUTO_INCREMENT,
    content_type VARCHAR(30) NOT NULL,
    author_id BIGINT UNSIGNED NULL,
    parent_id BIGINT UNSIGNED NULL,
    title VARCHAR(255) NOT NULL,
    slug VARCHAR(255) NOT NULL,
    featured_image_id BIGINT UNSIGNED NULL,
    status VARCHAR(30) NOT NULL DEFAULT 'draft',
    visibility VARCHAR(30) NOT NULL DEFAULT 'public',
    published_at DATETIME(3) NULL,
    created_at TIMESTAMP(6) NOT NULL DEFAULT CURRENT_TIMESTAMP(6),
    updated_at TIMESTAMP(6) NOT NULL DEFAULT CURRENT_TIMESTAMP(6)
        ON UPDATE CURRENT_TIMESTAMP(6),
    deleted_at DATETIME(3) NULL,
    source_system VARCHAR(100) NULL,
    source_id VARCHAR(191) NULL,
    PRIMARY KEY (id),
    UNIQUE KEY uq_posts_slug (slug),
    UNIQUE KEY uq_posts_source (source_system, source_id),
    KEY idx_posts_type_status (content_type, status),
    KEY idx_posts_author (author_id),
    KEY idx_posts_parent (parent_id),
    KEY idx_posts_featured_image (featured_image_id),
    CONSTRAINT fk_posts_author FOREIGN KEY (author_id) REFERENCES users(id) ON DELETE SET NULL,
    CONSTRAINT fk_posts_parent FOREIGN KEY (parent_id) REFERENCES posts(id) ON DELETE SET NULL,
    CONSTRAINT fk_posts_featured_image FOREIGN KEY (featured_image_id) REFERENCES media_files(id) ON DELETE SET NULL
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_unicode_ci;
```

## 3. Bảng `contents`

`contents` là bảng nội dung dùng chung cho post, product, category và entity khác. Không dùng `post_id` hoặc `parent_id` trong bảng này.

| Tên trường | Kiểu | Bắt buộc | Ý nghĩa |
|---|---|---:|---|
| `id` | `BIGINT UNSIGNED` | Có | ID nội bộ content |
| `entity_type` | `VARCHAR(40)` | Có | `post`, `product`, `term`, ... |
| `relation_id` | `BIGINT UNSIGNED` | Có | ID entity theo `entity_type` |
| `language_code` | `VARCHAR(10)` | Có | Mặc định `vi` |
| `version` | `BIGINT UNSIGNED` | Có | Phiên bản tăng dần, bắt đầu từ 1 |
| `is_current` | `BOOLEAN` | Có | Phiên bản hiện hành |
| `created_by` | `BIGINT UNSIGNED` | Không | User tạo phiên bản |
| `change_note` | `VARCHAR(500)` | Không | Ghi chú thay đổi |
| `excerpt` | `TEXT` | Không | Mô tả ngắn |
| `body` | `LONGTEXT` | Không | HTML/Gutenberg/nội dung dài |
| `body_format` | `VARCHAR(30)` | Có | `html`, `markdown`, `blocks` |
| `content_hash` | `CHAR(64)` | Không | Fingerprint nội dung |
| `word_count` | `INT UNSIGNED` | Không | Số từ |
| `reading_time_seconds` | `INT UNSIGNED` | Không | Thời gian đọc ước tính |
| `created_at` | `TIMESTAMP(6)` | Có | Ngày tạo |
| `updated_at` | `TIMESTAMP(6)` | Có | Ngày cập nhật |

Schema đề xuất:

```sql
CREATE TABLE contents (
    id BIGINT UNSIGNED NOT NULL AUTO_INCREMENT,
    entity_type VARCHAR(40) NOT NULL,
    relation_id BIGINT UNSIGNED NOT NULL,
    language_code VARCHAR(10) NOT NULL DEFAULT 'vi',
    version BIGINT UNSIGNED NOT NULL DEFAULT 1,
    is_current BOOLEAN NOT NULL DEFAULT TRUE,
    current_marker TINYINT GENERATED ALWAYS AS (CASE WHEN is_current = 1 THEN 1 ELSE NULL END) PERSISTENT,
    created_by BIGINT UNSIGNED NULL,
    change_note VARCHAR(500) NULL,
    excerpt TEXT NULL,
    body LONGTEXT NULL,
    body_format VARCHAR(30) NOT NULL DEFAULT 'html',
    content_hash CHAR(64) NULL,
    word_count INT UNSIGNED NULL,
    reading_time_seconds INT UNSIGNED NULL,
    created_at TIMESTAMP(6) NOT NULL DEFAULT CURRENT_TIMESTAMP(6),
    updated_at TIMESTAMP(6) NOT NULL DEFAULT CURRENT_TIMESTAMP(6)
        ON UPDATE CURRENT_TIMESTAMP(6),
    PRIMARY KEY (id),
    UNIQUE KEY uq_contents_version (entity_type, relation_id, language_code, version),
    UNIQUE KEY uq_contents_current (entity_type, relation_id, language_code, current_marker),
    CONSTRAINT chk_contents_version CHECK (version > 0),
    CONSTRAINT chk_contents_current CHECK (is_current IN (0, 1)),
    CONSTRAINT fk_contents_created_by FOREIGN KEY (created_by) REFERENCES users(id) ON DELETE SET NULL,
    KEY idx_contents_entity (entity_type, relation_id),
    KEY idx_contents_hash (content_hash)
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_unicode_ci;
```

`relation_id` là polymorphic reference. Service phải xác thực:

```text
entity_type='post' -> posts.id
entity_type='product' -> products.id
entity_type='term' -> terms.id
```

### 3.1. Lịch sử phiên bản trong cùng bảng

Không tạo bảng `content_revisions`. Mỗi dòng `contents` là một phiên bản bất biến của excerpt/body cho cùng `(entity_type, relation_id, language_code)`.

- `version` tăng dần, bắt đầu 1. `current_marker` là cột kỹ thuật generated, không ghi trực tiếp từ ứng dụng.
- Unique `uq_contents_current` bảo đảm tối đa một phiên bản hiện hành; các bản cũ có marker NULL nên vẫn được giữ nhiều dòng.
- Đọc nội dung hiện hành luôn lọc `is_current=1`. Lịch sử sắp theo `version`.
- Khi sửa: mở transaction, khóa dòng entity cha bằng `SELECT ... FOR UPDATE`, lấy MAX(version), chuyển bản hiện hành thành false, insert bản mới với version+1 và is_current=true rồi commit. Mọi writer phải khóa cùng entity để xử lý cả lần tạo đầu tiên. Lỗi thì rollback giữ bản cũ hiện hành.
- Nội dung bản cũ không bị UPDATE; chỉ đổi cờ hiện hành. Khôi phục bằng cách tạo phiên bản mới từ bản cũ, không ghi đè lịch sử.
- Service phải đảm bảo có đúng một bản hiện hành cho entity có nội dung; unique chỉ bảo đảm tối đa một.
- `created_by` resolve qua mapping user; `change_note` ghi nguồn chỉnh sửa/khôi phục.

Theo phạm vi đã chốt, **không chuyển WordPress revision hoặc autosave**. CMS chỉ
đọc `post_type IN ('post', 'page')` và tạo nội dung hiện hành. Schema version vẫn
phục vụ chỉnh sửa nội dung mới trong Webshop; không cần rollback hay xóa schema.

## 4. Mapping WordPress → Webshop

### 4.1. `shop_posts` → `posts`

| WordPress | Webshop |
|---|---|
| `ID` | `posts.source_id` và mapping registry |
| `post_type='post'` | `content_type='article'` |
| `post_type='page'` | `content_type='page'` |
| `post_author` | `author_id` qua user mapping |
| `post_parent` | `parent_id` qua posts mapping |
| `post_title` | `title` |
| `post_name` | `slug` |
| `post_status` | `status` |
| `post_password` | `visibility='password_protected'` nếu có policy |
| `post_date_gmt` | `published_at`/`created_at` |
| `post_modified_gmt` | `updated_at` |
| `guid` | source audit/URL registry, không dùng làm ID |

### 4.2. `shop_posts` → `contents`

Mỗi post/page tạo một content tiếng Việt:

```text
contents.entity_type  = 'post'
contents.relation_id  = posts.id
contents.language_code = 'vi'
contents.excerpt      = shop_posts.post_excerpt
contents.body         = shop_posts.post_content
contents.body_format  = 'html'
```

`content_hash`, `word_count` và `reading_time_seconds` được tính trong transformer.

### 4.3. Featured image

WordPress lưu featured image trong `shop_postmeta`:

```text
meta_key = '_thumbnail_id'
meta_value = attachment source ID
```

Resolve:

```text
postmeta._thumbnail_id
    -> attachment source ID
    -> migration mapping attachment
    -> media_files.id
    -> posts.featured_image_id
```

Không dùng trực tiếp attachment ID làm `media_files.id`.

## 5. Quan hệ với media và terms

```text
posts.author_id
    -> users.id

posts.parent_id
    -> posts.id

posts.featured_image_id
    -> media_files.id

contents(entity_type='post', relation_id=posts.id)

term_assignments(entity_type='post', entity_id=posts.id)
```

Taxonomy không tạo bảng `content_*`. Category/tag được migrate vào `terms`; quan hệ post-term được migrate vào `term_assignments` theo `terms-table.md`.

## 6. Kế hoạch code

### 6.1. Extractor

Đọc:

```text
shop_posts
shop_postmeta (_thumbnail_id)
```

Lọc chính xác:

```sql
WHERE post_type IN ('post', 'page')
```

### 6.2. Transformer

Tạo hai input:

```text
PostInput
    content_type
    author_source_id
    parent_source_id
    title
    slug
    status
    visibility
    published_at
    created_at
    updated_at
    featured_image_source_id
    source_system
    source_id

ContentInput
    entity_type = post
    relation_source_id
    language_code = vi
    excerpt
    body
    body_format
    content_hash
    word_count
    reading_time_seconds
```

Quy tắc ngày:

- ưu tiên `post_date_gmt`;
- nếu là ngày zero thì dùng `post_date` sau khi chuẩn hóa UTC;
- nếu cả hai không hợp lệ thì đưa vào error report và rollback row/module theo policy;
- không đọc DATETIME thành String rồi ghi trực tiếp nếu SQL type là `DATETIME`.

### 6.3. Importer

Thứ tự:

```text
1. users mapping
2. media preflight/import để có attachment mappings
3. posts không resolve parent/featured image trước
4. resolve parent_id
5. resolve featured_image_id
6. insert contents
7. term_assignments cho post nếu taxonomy module chạy cùng phase
8. reconcile
```

Mỗi posts và contents phải lưu mapping nguồn, fingerprint và run ID trong cùng transaction. Nếu source fingerprint thay đổi, dừng với conflict.

## 7. Preflight

Kiểm tra:

- số post/page;
- title/slug rỗng hoặc trùng;
- author mapping;
- parent mapping và vòng lặp parent;
- `_thumbnail_id` có attachment mapping;
- status/visibility hợp lệ;
- timestamp hợp lệ;
- content size và hash;
- slug conflict với target.

Preflight không ghi target rows.

## 8. Reconciliation

```text
source post/page count
= posts inserted + existing + explicitly skipped
```

```text
source post/page count
= contents inserted + existing + explicitly skipped
```

Kiểm tra thêm:

- mỗi `contents(entity_type='post')` trỏ tới một `posts.id` tồn tại;
- mọi `posts.author_id` tồn tại hoặc null theo policy;
- mọi `posts.parent_id` tồn tại hoặc null;
- mọi `posts.featured_image_id` tồn tại trong `media_files`;
- không có duplicate `(entity_type, relation_id, language_code)`;
- term assignment post resolve đúng `terms` và `posts`.

## 9. CLI dự kiến

Preflight:

```bash
webshop wp \
  --module cms \
  --database=in_test \
  --user=tinsinhphucer \
  --prefix=shop_
```

Import sau khi preflight đạt:

```bash
webshop wp \
  --module cms \
  --database=in_test \
  --user=tinsinhphucer \
  --prefix=shop_ \
  --confirm
```

CLI phải báo riêng số `posts`, `contents`, featured image links, existing, skipped và errors. Không báo commit thành công nếu mapping author, parent, media hoặc fingerprint chưa được kiểm tra.

## 10. Ngoài phạm vi

```text
attachment file copy       -> media-files-tables.md
category/tag definitions   -> terms-table.md
product assignments        -> product modules
product/product_variation  -> product modules
comments                   -> comments module
Rank Math SEO              -> SEO module
```

## 11. Hành vi importer CMS hiện tại

- Chỉ chuyển post/page; không chuyển revision/autosave.
- `_thumbnail_id` resolve mapping `attachments` → `media_files`; ghi
  `posts.featured_image_id`. Thiếu mapping hoặc ảnh đích thì báo lỗi có source ID.
- Category/tag đọc từ `term_relationships` + `term_taxonomy`, resolve mapping
  `term_taxonomy` → `terms`, ghi `term_assignments` với `entity_type='post'`,
  `entity_id=posts.id`, giữ `term_order` trong `sort_order`. Không xử lý `pa_*`.
- `post_content` → `contents.body`, `post_excerpt` → `contents.excerpt` giữ nguyên.
- `content_hash` là SHA-256 của JSON tuple `[excerpt, body, "html"]` UTF-8.
  Hash dùng nội dung gốc, không dùng HTML đã loại tag, để phát hiện thay đổi chính xác.
- `word_count` tính từ phần text của HTML đã decode entities, bỏ comment,
  script/style/template/noscript; tách theo khoảng trắng và chỉ đếm token có chữ/số.
  Các text node được ngăn bằng khoảng trắng; đây là số từ ước tính, không phân tích
  từ vựng tiếng Việt hoặc chạy shortcode WordPress.
- `reading_time_seconds = ceil(word_count * 60 / 200)`; nội dung rỗng là 0 giây.
- Preflight chạy cùng parser/validator/mapping với confirm, kiểm tra slug theo
  collation đích, parent cycle, author/media/term và dữ liệu đích; không insert/update.
- Confirm ghi posts, contents, ảnh, assignments và mapping trong một transaction.
  Bất kỳ lỗi nào cũng rollback toàn bộ module.
- Giữ fingerprint `posts` cũ; fingerprint bổ sung `cms_details` theo dõi thumbnail
  và taxonomy/order nguồn. Nguồn thay đổi sau import báo conflict.
- Chạy lại chỉ bổ sung ảnh/metrics/content/assignments còn thiếu khi core và nội dung
  đích khớp. Không ghi đè ảnh, body/excerpt, metrics hay assignment đang khác nguồn.
  Không xóa assignment do Webshop tạo hoặc sửa nội dung hiện hành để khớp nguồn.
- `pending` map thành `pending_review`; `future` map thành `scheduled` và giữ
  `published_at`. Ngày GMT NULL/rỗng/zero được fallback từ `post_date` hoặc
  `post_modified` local, ưu tiên IANA `options.timezone_string`, nếu rỗng thì dùng
  `options.gmt_offset`, rồi chuyển sang UTC. Ví dụ page 3606:
  `2021-09-14 10:36:10` tại UTC+7 → `2021-09-14 03:36:10` UTC.
  Không tự lấy ngày hiện tại, không coi local là UTC. Ngày sai khác zero, thiếu cả
  GMT/local, thiếu timezone khi cần fallback, hoặc giờ DST mơ hồ/không tồn tại
  đều bị chặn có source ID và tên trường. Slug rỗng (kể cả auto-draft) được tạo ổn định thành `wp-{post_type}-{source_id}`
  chỉ tại Webshop, giữ nguyên slug gốc trong fingerprint. Slug có sẵn giữ nguyên;
  trùng slug theo collation đích thì dừng thay vì ghi đè. `auto-draft` chuyển thành
  `draft`. Report `cms_generated_slugs` đếm bài dùng slug tạo tự động.
  Tiêu đề/slug quá giới hạn không bị cắt âm thầm; bài có mật khẩu vẫn bị chặn
  để tránh công khai nội dung khi chưa có cơ chế kiểm soát truy cập.
  Report `cms_timestamp_fallbacks` đếm số trường timestamp dùng fallback (tối đa
  hai trường cho một post/page); không làm thay đổi WordPress nguồn.
- Report bổ sung `cms_featured_images_pending/updated`,
  `cms_term_assignments_pending/inserted`, `cms_contents_pending/updated`.
  Counter contents tính số entity cần tạo content hoặc bổ sung metrics.

Khi đã cấu hình `.env`, chạy ở root dự án:

```bash
webshop wp --module cms
webshop wp --module cms --confirm
```

Kiểm thử MariaDB dùng instance tạm biệt lập, không dùng `.env` ứng dụng:

```bash
CMS_TEST_PORT=<port-test> cargo test --test cms_import -- --ignored
```

### Tác giả không còn trong WordPress

CMS kiểm tra `post_author` trong `users` nguồn bằng cùng snapshot. Nếu ID khác 0
nhưng user không còn tồn tại, ghi `posts.author_id=NULL`, không tự gán admin.
Report `cms_missing_authors` đếm bài bị ảnh hưởng, kể cả preflight. Confirm lưu
source post ID, source author ID, source identity và run ID trong
`migration_error_logs` với code `CMS_SOURCE_AUTHOR_MISSING` như cảnh báo audit,
không tính là lỗi làm hỏng import. Mapping `cms_missing_author` chống ghi audit
trùng khi chạy lại. Audit và post commit/rollback cùng transaction.
Nếu user còn trong nguồn nhưng thiếu mapping, hoặc mapping trỏ user đích bị mất,
importer vẫn dừng; không che lỗi dependency bằng NULL. Không sửa WordPress nguồn.
