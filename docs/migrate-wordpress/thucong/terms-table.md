# Schema và kế hoạch migrate WordPress terms

Mô hình Webshop gom dữ liệu định nghĩa term và taxonomy của WordPress vào một bảng `terms`. Quan hệ gắn term với post/product được lưu riêng trong `term_assignments`.

## 1. Phạm vi nguồn WordPress

Nguồn gồm:

```text
shop_terms
shop_term_taxonomy
shop_term_relationships
shop_termmeta
```

Chỉ migrate các taxonomy dùng chung:

```text
category    -> term_type = category
post_tag    -> term_type = tag
product_cat -> term_type = product_category
product_tag -> term_type = product_tag
```

Không đưa các taxonomy sau vào `terms`:

```text
pa_*
product_type
product_visibility
yst_prominent_words
```

Xử lý riêng:

```text
pa_*               -> product_attributes và product_attribute_values
product_type       -> products.product_type
product_visibility -> products.visibility/status
yst_prominent_words -> SEO hoặc plugin metadata sau khi review
```

## 2. Bảng `terms`

`terms` lưu tên, slug, loại taxonomy, quan hệ cha/con và ảnh đại diện của term.

| Tên trường | Kiểu | Bắt buộc | Ý nghĩa |
|---|---|---:|---|
| `id` | `BIGINT UNSIGNED` | Có | ID term Webshop |
| `term_type` | `VARCHAR(40)` | Có | `category`, `tag`, `product_category`, `product_tag` |
| `name` | `VARCHAR(200)` | Có | Tên hiển thị |
| `slug` | `VARCHAR(200)` | Có | Slug của term |
| `parent_id` | `BIGINT UNSIGNED` | Không | Term cha cùng `term_type` |
| `featured_image_id` | `BIGINT UNSIGNED` | Không | Liên kết `media_files.id`; dùng cho thumbnail hoặc ảnh lớn tùy ngữ cảnh |
| `status` | `VARCHAR(30)` | Có | `active`, `inactive` |
| `source_system` | `VARCHAR(100)` | Không | Ví dụ `wordpress` |
| `source_id` | `VARCHAR(191)` | Không | `shop_terms.term_id` nguồn |
| `source_taxonomy` | `VARCHAR(100)` | Không | Taxonomy gốc, ví dụ `product_cat` |
| `created_at` | `TIMESTAMP(6)` | Có | Ngày tạo |
| `updated_at` | `TIMESTAMP(6)` | Có | Ngày cập nhật |

Schema đề xuất:

```sql
CREATE TABLE terms (
    id BIGINT UNSIGNED NOT NULL AUTO_INCREMENT,
    term_type VARCHAR(40) NOT NULL,
    name VARCHAR(200) NOT NULL,
    slug VARCHAR(200) NOT NULL,
    parent_id BIGINT UNSIGNED NULL,
    featured_image_id BIGINT UNSIGNED NULL,
    status VARCHAR(30) NOT NULL DEFAULT 'active',
    source_system VARCHAR(100) NULL,
    source_id VARCHAR(191) NULL,
    source_taxonomy VARCHAR(100) NULL,
    created_at TIMESTAMP(6) NOT NULL DEFAULT CURRENT_TIMESTAMP(6),
    updated_at TIMESTAMP(6) NOT NULL DEFAULT CURRENT_TIMESTAMP(6)
        ON UPDATE CURRENT_TIMESTAMP(6),
    PRIMARY KEY (id),
    UNIQUE KEY uq_terms_source (source_system, source_id, source_taxonomy),
    UNIQUE KEY uq_terms_type_slug (term_type, slug),
    KEY idx_terms_parent (parent_id),
    KEY idx_terms_featured_image (featured_image_id),
    KEY idx_terms_type_status (term_type, status),
    CONSTRAINT fk_terms_parent
        FOREIGN KEY (parent_id) REFERENCES terms(id) ON DELETE SET NULL,
    CONSTRAINT fk_terms_featured_image
        FOREIGN KEY (featured_image_id) REFERENCES media_files(id) ON DELETE SET NULL
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_unicode_ci;
```

`description` không nằm trong `terms`. Nếu cần nội dung mô tả dài, tạo `contents` với:

```text
entity_type = 'term'
relation_id = terms.id
```

## 3. Bảng `term_assignments`

Bảng này thay thế `shop_term_relationships` và lưu quan hệ nhiều-nhiều giữa term với post/product.

| Tên trường | Kiểu | Bắt buộc | Ý nghĩa |
|---|---|---:|---|
| `id` | `BIGINT UNSIGNED` | Có | ID quan hệ |
| `term_id` | `BIGINT UNSIGNED` | Có | Liên kết `terms.id` |
| `entity_type` | `VARCHAR(40)` | Có | `post` hoặc `product` |
| `entity_id` | `BIGINT UNSIGNED` | Có | ID entity Webshop |
| `sort_order` | `INT` | Có | Thứ tự term trên entity |
| `source_system` | `VARCHAR(100)` | Không | Ví dụ `wordpress` |
| `source_object_id` | `VARCHAR(191)` | Không | `shop_term_relationships.object_id` |
| `source_taxonomy_id` | `VARCHAR(191)` | Không | `term_taxonomy_id` nguồn |
| `created_at` | `TIMESTAMP(6)` | Có | Ngày tạo |

Schema đề xuất:

```sql
CREATE TABLE term_assignments (
    id BIGINT UNSIGNED NOT NULL AUTO_INCREMENT,
    term_id BIGINT UNSIGNED NOT NULL,
    entity_type VARCHAR(40) NOT NULL,
    entity_id BIGINT UNSIGNED NOT NULL,
    sort_order INT NOT NULL DEFAULT 0,
    source_system VARCHAR(100) NULL,
    source_object_id VARCHAR(191) NULL,
    source_taxonomy_id VARCHAR(191) NULL,
    created_at TIMESTAMP(6) NOT NULL DEFAULT CURRENT_TIMESTAMP(6),
    PRIMARY KEY (id),
    UNIQUE KEY uq_term_assignment (term_id, entity_type, entity_id),
    KEY idx_term_assignments_entity (entity_type, entity_id),
    KEY idx_term_assignments_term (term_id),
    CONSTRAINT fk_term_assignments_term
        FOREIGN KEY (term_id) REFERENCES terms(id) ON DELETE CASCADE
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_unicode_ci;
```

`entity_id` là polymorphic reference. Service phải kiểm tra theo `entity_type`:

```text
entity_type = post    -> posts.id tồn tại
entity_type = product -> products.id tồn tại
```

## 4. Mapping nguồn WordPress

### 4.1. `shop_terms` và `shop_term_taxonomy` → `terms`

```text
shop_terms.term_id
    -> terms.source_id

shop_terms.name
    -> terms.name

shop_terms.slug
    -> terms.slug

shop_term_taxonomy.taxonomy
    -> terms.source_taxonomy
    -> terms.term_type

shop_term_taxonomy.parent
    -> parent taxonomy source
    -> resolve thành terms.parent_id
```

Không dùng trực tiếp `term_taxonomy_id` làm `terms.id`. `term_taxonomy_id` chỉ là ID của quan hệ term-taxonomy trong WordPress và phải được lưu ở mapping/import audit nếu cần.

### 4.2. `shop_term_relationships` → `term_assignments`

```text
shop_term_relationships.object_id
    -> mapping của post/product
    -> term_assignments.entity_id

shop_term_relationships.term_taxonomy_id
    -> shop_term_taxonomy.term_id
    -> terms.id

shop_term_relationships.term_order
    -> term_assignments.sort_order
```

Đối với `object_id`, xác định `entity_type` bằng `shop_posts.post_type`:

```text
post/page       -> entity_type = post
product         -> entity_type = product
product_variation -> không migrate vào term CMS; xử lý attribute riêng
```

### 4.3. `shop_termmeta` → trường nghiệp vụ

| WordPress `meta_key` | Xử lý Webshop |
|---|---|
| `thumbnail_id` | Resolve attachment → `media_files.id` → `terms.featured_image_id` |
| `order` | Bỏ mặc định; chỉ map vào `sort_order` nếu UI cần thứ tự riêng của term |
| `product_count_product_cat` | Không migrate; tính lại từ product assignments |
| `display_type` | Bỏ nếu Webshop không có policy hiển thị tương ứng |

Không thêm `meta_key`/`meta_value` vào `terms`. Nếu phát sinh metadata plugin chưa được chuẩn hóa, ghi vào staging/audit riêng sau khi review.

## 5. Kế hoạch code

### Product tags

`product_tag` được import vào `terms` với `term_type='product_tag'`, tách biệt với `post_tag` (`term_type='tag'`). Giữ tên/slug nguồn và mapping theo website, taxonomy và source ID. Tag sản phẩm không phân cấp: `parent_id=NULL`; nếu nguồn có parent khác 0 phải báo để review.

Quan hệ `shop_term_relationships` của taxonomy `product_tag` được resolve qua mapping sản phẩm và term, ghi `term_assignments` với `entity_type='product'`. Không gắn tag bài viết vào sản phẩm chỉ vì slug giống nhau.

Sau khi ghi assignments, sinh `product_meta.tag_ids` từ các `terms.id` có `term_type='product_tag'` đã được gắn vào sản phẩm. Danh sách không trùng và có thứ tự ổn định; khi sửa assignments phải đồng bộ lại danh sách trong cùng transaction. Preflight kiểm tra đầy đủ mapping; reconciliation đối soát riêng số tag, số liên kết và sự khớp giữa assignments với `tag_ids`.

### 5.1. Source extractor

Tạo extractor đọc theo thứ tự:

```text
terms
term_taxonomy
termmeta
term_relationships
```

Extractor phải lọc taxonomy được phép và bỏ `pa_*`, `product_type`, `product_visibility`, `yst_prominent_words`.

### 5.2. Transformer

Chuẩn hóa thành:

```text
TermInput
    term_type
    name
    slug
    parent_source_id
    featured_image_source_id
    source_system
    source_id
    source_taxonomy

TermAssignmentInput
    term_source_id
    entity_type
    entity_source_id
    sort_order
    source_taxonomy_id
```

### 5.3. Import order

```text
1. users/media/products/posts mappings phải sẵn sàng
2. import terms không có parent hoặc featured image
3. resolve terms.parent_id
4. resolve featured_image_id từ media mapping
5. import term_assignments
6. reconcile
```

Term cha phải được import trước hoặc được resolve ở bước thứ hai. Không giả định source ID bằng target ID.

### 5.4. Idempotency

Mỗi term và assignment phải ghi mapping nguồn:

```text
source_system
source_entity_type
source_entity_id
source_taxonomy
source_fingerprint
run_id
```

Nếu fingerprint không đổi, trả về `existing`. Nếu source thay đổi, dừng bằng lỗi conflict. Không tạo duplicate term hoặc assignment.

### 5.5. Import parent đã triển khai

Module taxonomy đọc term_taxonomy.parent (term ID nguồn) và resolve theo
cặp taxonomy/term_id. Nó kiểm tra cây trước khi ghi, tạo hoặc nhận lại toàn bộ
term ID đích rồi mới cập nhật parent_id trong transaction chung.

- Định danh mapping mới: term_taxonomy + term_taxonomy_id.
- Mapping terms + term_id của importer cũ vẫn được nhận nếu đúng taxonomy,
  fingerprint core và identity đích. Không xóa hay tạo lại term đã import.
- Mapping term_parent + term_taxonomy_id lưu fingerprint parent nguồn riêng.
  Lần đầu cho phép bổ sung parent_id đang NULL; không ghi đè parent khác.
  Lần sau nguồn đổi parent hoặc đích bị sửa sẽ báo conflict.
- Preflight đọc cùng logic kiểm tra, không INSERT/UPDATE. Báo cáo có
  taxonomy_parent_links, taxonomy_parents_pending và taxonomy_parents_updated.
- Từ chối tự làm cha, vòng lặp, thiếu cha cùng taxonomy và tag có parent khác 0.
- Cả root và child đều được đối soát trước commit.

Chạy lại bằng CLI sau khi build/cài binary mới:

```bash
webshop wp --module taxonomy
# Người vận hành chủ động ghi parent còn thiếu sau khi xem preflight:
webshop wp --module taxonomy --confirm
```

Phạm vi sửa này là định nghĩa term và parent; thumbnail/featured_image,
nội dung mô tả và term_assignments vẫn cần importer riêng hoặc bước tiếp theo.
Không xem báo cáo parent thành công là đã hoàn tất mọi mục của kế hoạch terms.

## 6. Preflight

Preflight phải kiểm tra:

- taxonomy nguồn có thuộc danh sách được phép;
- term name/slug không rỗng;
- duplicate `(term_type, slug)`;
- parent source tồn tại;
- thumbnail attachment có mapping;
- object source có mapping post/product;
- relationship không trỏ tới taxonomy bị loại;
- không có vòng lặp parent;
- số lượng term và assignment dự kiến.

Preflight không ghi vào database Webshop.

## 7. Reconciliation

Kiểm tra sau import:

```text
allowed source terms
= terms inserted + existing + explicitly skipped
```

```text
allowed source relationships
= term_assignments inserted + existing + explicitly skipped
```

Kiểm tra thêm:

- mọi `terms.parent_id` đều tồn tại hoặc null;
- mọi `terms.featured_image_id` đều tồn tại trong `media_files`;
- mọi `term_assignments.term_id` đều tồn tại trong `terms`;
- mọi `post/product` assignment đều resolve đúng target mapping;
- `pa_*` không xuất hiện trong `terms`;
- product category count được tính lại từ assignments.

## 8. CLI dự kiến

Preflight:

```bash
webshop wp \
  --module taxonomy \
  --database=in_test \
  --user=tinsinhphucer \
  --prefix=shop_
```

Import:

```bash
webshop wp \
  --module taxonomy \
  --database=in_test \
  --user=tinsinhphucer \
  --prefix=shop_ \
  --confirm
```

CLI phải báo rõ số term, assignment, skipped, existing và lỗi. Không báo commit nếu parent, featured image hoặc entity mapping chưa được resolve an toàn.
