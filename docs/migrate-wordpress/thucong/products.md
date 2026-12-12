# Kế hoạch schema và chuyển đổi sản phẩm WooCommerce

Tài liệu này mô tả ba bảng đích chính:

```text
products          = thực thể sản phẩm
product_variants  = biến thể và giá cơ bản
product_meta      = cấu hình phụ, kích thước và ảnh của sản phẩm hoặc biến thể
```

Tài liệu ghi thiết kế đích. Xem mục cập nhật triển khai cuối file để phân biệt phần đã có code và phần còn lại.

## 1. Nguồn WooCommerce

Nguồn dùng prefix cấu hình, ví dụ `shop_`:

| Bảng/key | Dữ liệu |
|---|---|
| `shop_posts` với `post_type=product` | Sản phẩm |
| `shop_posts` với `post_type=product_variation` | Biến thể, liên kết bằng `post_parent` |
| `shop_postmeta` | SKU, giá, kho, kích thước, ảnh, thuộc tính và cấu hình |
| `shop_terms` + `shop_term_taxonomy` | Loại sản phẩm và giá trị thuộc tính `pa_*` |
| `shop_term_relationships` | Gắn sản phẩm với danh mục/giá trị thuộc tính |
| `shop_wc_product_meta_lookup` | Dữ liệu tổng hợp để đối soát, không dùng làm nguồn duy nhất |

Không giả định ID WordPress và Webshop giống nhau. Mọi liên kết phải qua mapping theo website/database nguồn.

## 2. Bảng `products`

`products` chỉ lưu danh tính và trạng thái của sản phẩm. Nội dung WordPress chuyển sang `contents` với `entity_type='product'` và `relation_id=products.id`: `post_excerpt` → `excerpt`, `post_content` → `body`. Không dùng `products.description` làm nguồn chính; cột này chỉ giữ tương thích tạm thời và phải để NULL hoặc được đồng bộ theo policy rõ ràng.

| Trường | Kiểu | Ánh xạ/ý nghĩa |
|---|---|---|
| `id` | `BIGINT UNSIGNED` | ID Webshop |
| `product_code` | `VARCHAR(100)` | SKU chính; nếu sản phẩm cha không có SKU thì tạo mã ổn định từ source ID theo chính sách đã duyệt |
| `name` | `VARCHAR(255)` | `shop_posts.post_title` |
| `slug` | `VARCHAR(255)` | `post_name`, chuẩn hóa và kiểm tra trùng |
| `product_type` | `VARCHAR(30)` | Term `product_type`: `simple`, `variable`, `grouped`, `external` |
| `description` | `LONGTEXT` | Không dùng làm nguồn chính; giữ tương thích tạm thời, ưu tiên NULL |
| `brand_id` | `BIGINT UNSIGNED NULL` | Mapping thương hiệu nếu nguồn có dữ liệu |
| `status` | `VARCHAR(30)` | Ánh xạ `publish`, `draft`, `pending`, `private`, `trash` |
| `visibility` | `VARCHAR(30)` | Ánh xạ từ `product_visibility` và policy Webshop |
| `is_featured` | `BOOLEAN` | Theo cấu hình featured đã xác định; không suy đoán từ ảnh đại diện |
| `published_at` | `DATETIME(3)` | Thời gian xuất bản hợp lệ |
| `created_at`, `updated_at` | `TIMESTAMP(6)` | `post_date_gmt`, `post_modified_gmt` sau chuẩn hóa UTC |
| `deleted_at` | `DATETIME(3) NULL` | Chỉ dùng theo policy xóa mềm đích |

Schema hiện có trong `20261210000300_create_products.up.sql` đã có các cột chính trên. Khi nâng cấp cần tạo migration mới nếu migration cũ đã chạy; không sửa checksum migration đã áp dụng.

## 3. Bảng `product_variants`

Mỗi `product_variation` trở thành một dòng và luôn phải liên kết được với sản phẩm cha. Sản phẩm không có `product_variation` phải được tạo **một biến thể mặc định** để giữ SKU và giá. Tồn kho sản phẩm đơn được quản lý ở sản phẩm cha, không ở biến thể mặc định.

| Trường | Kiểu | Ánh xạ/ý nghĩa |
|---|---|---|
| `id` | `BIGINT UNSIGNED` | ID biến thể Webshop |
| `product_id` | `BIGINT UNSIGNED` | Resolve `post_parent` sang `products.id` |
| `sku` | `VARCHAR(100)` | `_sku`; phải duy nhất, xử lý SKU rỗng theo policy rõ ràng |
| `variant_name` | `VARCHAR(255)` | `post_title` hoặc tên tổng hợp ổn định |
| `price` | `DECIMAL(19,4)` | `_price`, fallback có kiểm soát từ regular/sale price |
| `compare_at_price` | `DECIMAL(19,4) NULL` | `_regular_price` khi giá hiện hành là giá giảm |
| `cost_price` | `DECIMAL(19,4) NULL` | Chỉ nhập nếu nguồn/plugin có giá vốn |
| `status` | `VARCHAR(30)` | Trạng thái biến thể hợp lệ |
| `created_at`, `updated_at` | `TIMESTAMP(6)` | Thời gian UTC từ post variation |

Schema hiện có trong `20261210000400_create_product_variants.up.sql` có khóa ngoại `product_id` và unique SKU. Giá, tồn kho, ảnh và thuộc tính chi tiết của biến thể phải được xử lý ở các bảng/module tương ứng, không nhồi vào `product_meta` của sản phẩm cha.

### 3.0. Quy tắc biến thể mặc định cho sản phẩm đơn

Áp dụng khi sản phẩm `product` không có variation con hợp lệ:

| Trường | Quy tắc |
|---|---|
| `product_id` | ID sản phẩm cha |
| `sku` | Dùng `_sku` của sản phẩm; nếu rỗng, tạo mã ổn định theo policy đã duyệt và ghi cảnh báo |
| `variant_name` | Tên sản phẩm hoặc tên cố định `Default` theo convention Webshop |
| `price` | Giá hiện hành của sản phẩm, ưu tiên `_price` đã kiểm tra |
| `compare_at_price` | `_regular_price` nếu giá giảm đang hiệu lực, ngược lại NULL |
| `status` | Kế thừa trạng thái bán hợp lệ của sản phẩm |
| `product_meta` | Có thể có một dòng riêng với `product_variant_id` nếu sản phẩm có kích thước/ảnh riêng; nếu không thì kế thừa meta sản phẩm cha |
| `inventory_stocks` | Liên kết `product_id` của sản phẩm cha; không ghi kho vào biến thể mặc định |

Không tạo biến thể mặc định nếu sản phẩm đã có variation hợp lệ. Nếu nguồn có variation nhưng tất cả đều lỗi mapping hoặc thiếu parent, preflight phải thất bại thay vì tự chuyển thành sản phẩm đơn.

Biến thể mặc định phải có mapping nguồn riêng (ví dụ `source_entity_type='product_default_variant'`, `source_entity_id=product.ID`) để chạy lại không tạo duplicate. Không dùng ID sản phẩm cha làm ID biến thể đích.

### 3.1. Thuộc tính được chọn của biến thể

Mỗi biến thể chọn một giá trị cho mỗi thuộc tính tạo biến thể. Lưu từng lựa chọn trong `product_variant_attribute_values`, không lưu JSON thuộc tính trong `product_variants` hoặc `product_meta`.

```text
Sản phẩm: Danh thiếp
├── Thuộc tính được phép: Số lượng = 100, 200
└── Thuộc tính được phép: Loại giấy = Couche, Bristol

Biến thể A → Số lượng = 100, Loại giấy = Couche
Biến thể B → Số lượng = 200, Loại giấy = Bristol
```

| Trường | Kiểu | Ý nghĩa |
|---|---|---|
| `product_variant_id` | `BIGINT UNSIGNED` | FK tới `product_variants.id` |
| `attribute_id` | `BIGINT UNSIGNED` | FK tới `product_attributes.id` |
| `attribute_value_id` | `BIGINT UNSIGNED` | Giá trị đã chọn thuộc đúng thuộc tính cha |
| `created_at` | `TIMESTAMP(6)` | Thời gian tạo liên kết |

Schema đề xuất thay cho bảng generic hiện tại:

```sql
-- Bổ sung vào schema product_attribute_values để FK kép kiểm tra đúng cha/con.
ALTER TABLE product_attribute_values
    ADD UNIQUE KEY uq_attribute_value_pair (attribute_id, id);

CREATE TABLE product_variant_attribute_values (
    product_variant_id BIGINT UNSIGNED NOT NULL,
    attribute_id BIGINT UNSIGNED NOT NULL,
    attribute_value_id BIGINT UNSIGNED NOT NULL,
    created_at TIMESTAMP(6) NOT NULL DEFAULT CURRENT_TIMESTAMP(6),
    PRIMARY KEY (product_variant_id, attribute_id),
    KEY idx_variant_attribute_value (attribute_id, attribute_value_id),
    CONSTRAINT fk_variant_attribute_variant
        FOREIGN KEY (product_variant_id) REFERENCES product_variants(id)
        ON DELETE CASCADE,
    CONSTRAINT fk_variant_attribute_parent
        FOREIGN KEY (attribute_id) REFERENCES product_attributes(id)
        ON DELETE RESTRICT,
    CONSTRAINT fk_variant_attribute_value
        FOREIGN KEY (attribute_id, attribute_value_id)
        REFERENCES product_attribute_values(attribute_id, id)
        ON DELETE RESTRICT
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_unicode_ci;
```

SQL trên là thiết kế đích, không chạy CREATE đè bảng đã tồn tại. Cần migration nâng cấp riêng cho bảng generic và kiểm tra dữ liệu trước khi thay đổi.

Khóa chính đảm bảo mỗi biến thể chỉ chọn một giá trị cho một thuộc tính. FK kép đảm bảo giá trị con thuộc đúng thuộc tính cha. Service/importer còn phải kiểm tra trong cùng transaction:

- Thuộc tính có trong `product_attribute_assignments` của sản phẩm cha và `is_variation=true`.
- Giá trị có trong `product_attribute_value_assignments` của assignment đó.
- Biến thể có đủ lựa chọn bắt buộc và không trùng tổ hợp lựa chọn của biến thể khác trong cùng sản phẩm.
- Khi sửa/xóa assignment phải kiểm tra các biến thể hiện có, không để lựa chọn trở thành không hợp lệ.

### 3.2. Chuyển thuộc tính biến thể từ WooCommerce

Ví dụ metadata trên variation:

```text
attribute_pa_so-luong = hai-muoi-hop
    → product_attributes.code = so-luong
    → product_attribute_values.slug = hai-muoi-hop, thuộc đúng attribute_id
    → product_variant_attribute_values
```

Trình tự code dự kiến:

1. Đọc các key `attribute_*` trong `shop_postmeta` theo ID variation.
2. Resolve variation mapping, sản phẩm cha, rồi mapping thuộc tính từ `woo-attribute.md`.
3. Với `attribute_pa_*`, resolve taxonomy và slug nguồn sang ID giá trị Webshop; không dùng ID nguồn trực tiếp.
4. Kiểm tra assignment cha và danh sách giá trị cho phép trên sản phẩm.
5. Ghi lựa chọn cùng transaction với biến thể và mapping; chạy lại không sinh dòng trùng.
6. Đối soát tập `(variant, attribute, value)` nguồn và đích trước commit.

Các trường hợp cần xử lý rõ ràng:

- `attribute_*` không có `pa_` là thuộc tính riêng: cần mapping theo sản phẩm nguồn, không tự gộp vào thuộc tính dùng chung có tên giống nhau. Khi chưa có thiết kế hỗ trợ, preflight phải báo lỗi nếu dữ liệu này nằm trong phạm vi import.
- Giá trị rỗng có thể là lựa chọn “bất kỳ”. Schema trên chỉ biểu diễn lựa chọn cụ thể; importer phải chặn và báo cần xử lý wildcard, không biến thành giá trị rỗng hoặc tự chọn một giá trị.
- Thiếu mapping, sai cha/con, metadata trùng/xung đột hoặc thuộc tính không được phép tạo biến thể: preflight fail; không bỏ lựa chọn để vẫn commit.
- `_default_attributes` là lựa chọn mặc định của sản phẩm, không phải lựa chọn của mọi biến thể; xử lý riêng trong cấu hình assignment.

## 4. Bảng `product_meta`

`product_meta` dùng chung cho sản phẩm cha và biến thể. Mỗi entity có tối đa một dòng; không tạo bảng `product_variant_meta` riêng và không sao chép toàn bộ metadata của sản phẩm cha sang biến thể.

| Trường | Kiểu | Nguồn WooCommerce |
|---|---|---|
| `id` | `BIGINT UNSIGNED` | ID metadata |
| `product_id` | `BIGINT UNSIGNED NULL` | `products.id`; dùng cho sản phẩm cha |
| `product_variant_id` | `BIGINT UNSIGNED NULL` | `product_variants.id`; dùng cho biến thể |
| `tax_status` | `VARCHAR(30)` | `_tax_status` |
| `tax_class` | `VARCHAR(100)` | `_tax_class` |
| `weight` | `DECIMAL(19,6) NULL` | `_weight` |
| `length` | `DECIMAL(19,6) NULL` | `_length` |
| `width` | `DECIMAL(19,6) NULL` | `_width` |
| `height` | `DECIMAL(19,6) NULL` | `_height` |
| `weight_unit` | `VARCHAR(20) NULL` | Cấu hình đơn vị khối lượng WooCommerce |
| `dimension_unit` | `VARCHAR(20) NULL` | Cấu hình đơn vị kích thước WooCommerce |
| `upsell_product_ids` | `JSON NULL` | `_upsell_ids`, sau khi resolve sang ID Webshop |
| `crosssell_product_ids` | `JSON NULL` | `_crosssell_ids`, sau khi resolve sang ID Webshop |
| `category_ids` | `JSON NULL` | Danh sách `terms.id` của các category sản phẩm |
| `tag_ids` | `JSON NULL` | Danh sách `terms.id` của các tag sản phẩm |
| `feature_image_id` | `BIGINT UNSIGNED NULL` | `_thumbnail_id` → `media_files.id` |
| `image_library` | `JSON NULL` | `_product_image_gallery` → danh sách `media_files.id` |
| `legacy_average_rating` | `DECIMAL(5,2) NULL` | `_wc_average_rating`, chỉ để đối soát/lịch sử |
| `legacy_review_count` | `INT UNSIGNED` | `_wc_review_count`, chỉ để đối soát/lịch sử |
| `extra_data` | `JSON NULL` | Chỉ chứa metadata đã duyệt, không dùng để né schema nghiệp vụ |
| `source_system` | `VARCHAR(100) NULL` | Ví dụ `wordpress` |
| `source_entity_type` | `VARCHAR(30) NULL` | `product` hoặc `product_variant` |
| `source_entity_id` | `BIGINT UNSIGNED NULL` | `shop_posts.ID` nguồn |
| `created_at`, `updated_at` | `TIMESTAMP(6)` | Thời gian ghi đích |

Schema đề xuất:

```sql
CREATE TABLE product_meta (
    id BIGINT UNSIGNED NOT NULL AUTO_INCREMENT,
    product_id BIGINT UNSIGNED NULL,
    product_variant_id BIGINT UNSIGNED NULL,
    tax_status VARCHAR(30) NULL,
    tax_class VARCHAR(100) NULL,
    weight DECIMAL(19,6) NULL,
    length DECIMAL(19,6) NULL,
    width DECIMAL(19,6) NULL,
    height DECIMAL(19,6) NULL,
    weight_unit VARCHAR(20) NULL,
    dimension_unit VARCHAR(20) NULL,
    upsell_product_ids JSON NULL,
    crosssell_product_ids JSON NULL,
    category_ids JSON NULL,
    tag_ids JSON NULL,
    feature_image_id BIGINT UNSIGNED NULL,
    image_library JSON NULL,
    legacy_average_rating DECIMAL(5,2) NULL,
    legacy_review_count INT UNSIGNED NOT NULL DEFAULT 0,
    extra_data JSON NULL,
    source_system VARCHAR(100) NULL,
    source_entity_type VARCHAR(30) NULL,
    source_entity_id BIGINT UNSIGNED NULL,
    created_at TIMESTAMP(6) NOT NULL DEFAULT CURRENT_TIMESTAMP(6),
    updated_at TIMESTAMP(6) NOT NULL DEFAULT CURRENT_TIMESTAMP(6)
        ON UPDATE CURRENT_TIMESTAMP(6),
    PRIMARY KEY (id),
    UNIQUE KEY uq_product_meta_product (product_id),
    UNIQUE KEY uq_product_meta_variant (product_variant_id),
    UNIQUE KEY uq_product_meta_source (source_system, source_entity_type, source_entity_id),
    KEY idx_product_meta_feature_image (feature_image_id),
    CONSTRAINT fk_product_meta_product
        FOREIGN KEY (product_id) REFERENCES products(id) ON DELETE CASCADE,
    CONSTRAINT fk_product_meta_variant
        FOREIGN KEY (product_variant_id) REFERENCES product_variants(id) ON DELETE CASCADE,
    CONSTRAINT chk_product_meta_owner
        CHECK ((product_id IS NOT NULL AND product_variant_id IS NULL)
            OR (product_id IS NULL AND product_variant_id IS NOT NULL)),
    CONSTRAINT fk_product_meta_feature_image
        FOREIGN KEY (feature_image_id) REFERENCES media_files(id) ON DELETE SET NULL
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_unicode_ci;
```

`image_library` là JSON gồm **ID `media_files` của Webshop**, không phải ID attachment WordPress. Quan hệ ảnh chuẩn vẫn nên được ghi vào `product_images`; `feature_image_id` và `image_library` là dữ liệu đọc nhanh/tổng hợp. `category_ids` và `tag_ids` chỉ lưu ở dòng sản phẩm cha. Nguồn chuẩn của category/tag là `terms` và `term_assignments`. Quan hệ thuộc tính sản phẩm không lưu trong `product_meta`; nguồn chuẩn là các bảng assignments và bảng thuộc tính.

### 4.1. Quy tắc kế thừa cho biến thể

Các trường `weight`, `length`, `width`, `height`, `weight_unit`, `dimension_unit`, `feature_image_id` và `image_library` có thể đặt trên dòng biến thể khi biến thể có giá trị riêng:

```text
Có giá trị trên dòng biến thể → dùng giá trị biến thể
Giá trị biến thể NULL         → dùng giá trị sản phẩm cha
Không có dòng meta biến thể   → dùng toàn bộ giá trị sản phẩm cha
```

Không sao chép dữ liệu cha sang biến thể. Giá trị `0` hợp lệ không được coi là NULL. `tax_status` và `tax_class` cũng kế thừa theo quy tắc này; category, tag, upsell và cross-sell chỉ thuộc sản phẩm cha.

Ví dụ:

```json
{
  "category_ids": [12, 19],
  "tag_ids": [31, 44]
}
```

Các giá trị trong hai danh sách phải là **ID `terms.id` của Webshop**, không phải `term_id` hoặc `term_taxonomy_id` của WordPress. Nếu một category/tag chưa có mapping, preflight phải báo lỗi hoặc skipped có lý do rõ ràng; không ghi ID nguồn vào JSON. Danh sách không được chứa phần tử trùng lặp và nên được sắp xếp ổn định để fingerprint/idempotency không thay đổi do thứ tự truy vấn.

Không chuyển các key sau vào `product_meta`:

```text
_sku, _regular_price, _sale_price, _price  -> product_variants/product_prices
_stock, _stock_status, _manage_stock        -> inventory_stocks
_product_attributes                         -> attribute assignments
attribute_pa_*, attribute_*                 -> variant attribute values
_thumbnail_id, _product_image_gallery       -> product_images + media mapping
_edit_last, _edit_lock                      -> bỏ khỏi metadata nghiệp vụ
```

## 5. Kế hoạch code chuyển đổi

Tích hợp vào module `src/modules/migration/`, theo các lớp hiện có:

```text
source       đọc shop_posts và shop_postmeta theo batch
extractor    lấy product, variation, metadata, taxonomy và attachment refs
transformer  chuẩn hóa kiểu, tiền, boolean, số đo, JSON/serialized
mapping      source post ID/attachment ID → target product/media ID
importer     ghi products → variants → product_meta trong transaction
validator    preflight, FK, duplicate, timestamp, giá và mapping
report       inserted/existing/skipped/conflicts/errors/reconciliation
```

### 5.1. Extract và transform sản phẩm

1. Đọc `shop_posts` với `post_type='product'`.
2. Chuẩn hóa title, slug, status và UTC timestamps.
3. Xác định `product_type` từ taxonomy `product_type`; nếu thiếu dùng `simple` theo policy và ghi cảnh báo.
4. Xác định brand/category/terms qua mapping riêng; không tự suy diễn từ tên.
5. Tạo bản ghi `contents` cho sản phẩm: `post_excerpt` → `excerpt`, `post_content` → `body`.
6. Tạo fingerprint từ các trường nguồn đã chọn.

### 5.2. Extract và transform biến thể

1. Đọc `shop_posts` với `post_type='product_variation'`.
2. Kiểm tra `post_parent` tồn tại và đã có mapping sản phẩm.
3. Đọc `_sku`, `_price`, `_regular_price`, `_sale_price`, `_cost`, trạng thái và title.
4. Parse tiền bằng decimal; giá rỗng, âm hoặc mâu thuẫn phải vào lỗi preflight, không âm thầm thành `0`.
5. Ghi mapping biến thể nguồn → `product_variants.id`.
6. Đọc `attribute_pa_*` và `attribute_*` ở bước liên kết biến thể sau khi `woo-attribute.md` đã được triển khai.

### 5.3. Extract và transform `product_meta`

Đọc các key đã định nghĩa từ `shop_postmeta` của sản phẩm cha và từng variation. Với mỗi entity gom thành một struct duy nhất, tối đa một dòng `product_meta`; không tạo nhiều dòng theo từng `meta_key`:

```text
ProductMetaInput {
  tax_status, tax_class,
  weight, length, width, height, weight_unit, dimension_unit,
  upsell_source_ids, crosssell_source_ids,
  category_source_ids, tag_source_ids,
  thumbnail_source_id, gallery_source_ids,
  legacy_average_rating, legacy_review_count, extra_data
}
```

Quy tắc:

- `yes/no`, `1/0`, `true/false` phải parse theo whitelist.
- Số đo và rating parse decimal; giá trị không hợp lệ báo lỗi.
- `_upsell_ids`, `_crosssell_ids` phải deserialize an toàn, resolve từng source ID sang product ID đích; ID thiếu mapping làm preflight fail hoặc skipped có lý do được duyệt.
- `_product_attributes` phải deserialize PHP an toàn, chuyển thành `product_attribute_assignments` và `product_attribute_value_assignments` sau khi resolve thuộc tính/giá trị; không ghi serialized text vào `product_meta`.
- `shop_term_relationships` với taxonomy `product_cat` phải resolve thành `category_ids`; taxonomy `product_tag` phải resolve thành `tag_ids`. Không lấy `product_type`, `product_visibility` hoặc `pa_*` đưa vào hai danh sách này.
- `_thumbnail_id` và gallery phải resolve attachment → `media_files.id`; thiếu mapping không được ghi ID nguồn vào đích.
- Đơn vị cân nặng/kích thước lấy từ cấu hình nguồn; nếu không xác định thì để NULL và ghi cảnh báo, không tự đổi đơn vị.
- `_edit_last`, `_edit_lock` không migrate.

### 5.4. Trình tự import và transaction

```text
1. Kiểm tra snapshot/read consistency và quyền đọc nguồn.
2. Preflight toàn bộ products, variants, metadata và mapping phụ thuộc.
3. Import products cha.
4. Import product_variants sau khi product mapping đầy đủ.
5. Import product_meta một dòng/sản phẩm.
6. Ghi product_images, attribute assignments, prices và inventory ở module phụ thuộc.
7. Reconcile và commit atomically; lỗi thì rollback toàn bộ run.
```

Chạy lại với fingerprint không đổi trả `existing`; fingerprint thay đổi thành conflict, không tự ghi đè dữ liệu đã có. Không xóa dữ liệu đích chỉ vì nguồn không còn record.

## 6. Preflight và đối soát

### Quy tắc quản lý kho đã thống nhất

- Sản phẩm có biến thể: quản lý tồn kho riêng từng `product_variant_id`; không ghi thêm tồn kho sản phẩm cha cho cùng lượng hàng.
- Sản phẩm đơn: quản lý tồn kho bằng `product_id` sản phẩm cha; biến thể mặc định chỉ dùng SKU/giá.
- Schema kho đích cần hỗ trợ hai chủ thể bằng FK `product_id` hoặc `product_variant_id`, CHECK bắt buộc chỉ một cột có giá trị; unique theo kho và từng chủ thể.
- Schema `inventory_stocks` hiện tại chỉ hỗ trợ `product_variant_id`, vì vậy cần migration nâng cấp và sửa inventory service/locking/reservations/movements/checkout theo cùng quy tắc trước khi import; không chỉ sửa importer.
- Nếu nguồn variable product quản lý kho chung ở cha, preflight phải báo cần xử lý riêng; không tự phân bổ hoặc nhân số lượng cha cho mọi biến thể.
- Chính sách cho đặt khi hết hàng (`_backorders`) chưa được chốt; giữ dữ liệu nguồn trong báo cáo/staging và chặn chuyển đổi nghiệp vụ này nếu chưa có ánh xạ được duyệt.
- Reconcile riêng kho sản phẩm đơn và kho biến thể, bảo đảm không đếm hoặc trừ kho hai lần.

Preflight phải kiểm tra:

- sản phẩm/biến thể có slug, title và status hợp lệ;
- mọi variation có parent tồn tại;
- SKU trùng hoặc rỗng theo policy;
- decimal, boolean, timestamp và serialized metadata giải mã được;
- product type/visibility có mapping;
- attachment, attribute, upsell/cross-sell có mapping;
- không có duplicate `product_meta` cho một product;
- `feature_image_id` và mọi ID trong `image_library` tồn tại trong `media_files`;
- các khóa ngoại và unique key không xung đột dữ liệu đích.

Đối soát tối thiểu:

```text
source products       = inserted + existing + explicitly skipped
source variations     = inserted + existing + explicitly skipped
source product meta   = inserted + existing + explicitly skipped
```

Đối soát thêm số sản phẩm có thumbnail, gallery, thuộc tính, upsell/cross-sell và số biến thể có SKU/giá. Chỉ báo `Migration committed atomically` khi mọi lỗi bắt buộc bằng 0 và các mapping phụ thuộc đã resolve.

## 7. CLI dự kiến

Cú pháp cần được triển khai/kiểm tra trong CLI hiện tại:

```bash
webshop wp --module products \
  --database=in_test --user=tinsinhphucer --prefix=shop_
```

Sau khi preflight đạt:

```bash
webshop wp --module products \
  --database=in_test --user=tinsinhphucer --prefix=shop_ --confirm
```

CLI phải báo riêng kết quả của `products`, `variants` và `product_meta`, cùng lỗi mapping ảnh/thuộc tính/giá/tồn kho. Không ghi password vào command log, report hoặc mapping.

## 8. Phụ thuộc và giới hạn

Phần này phụ thuộc vào các kế hoạch:

- `woo-attribute.md` cho thuộc tính cha–con và giá trị biến thể;
- `media-files-tables.md` cho attachment và checksum;
- `posts-contents-tables.md` cho nội dung sản phẩm;
- schema pricing/inventory để chuyển giá và tồn kho chuyên biệt.

Chuyển ba bảng trên không tự động hoàn tất category, attribute assignment, product images, pricing, inventory hoặc order relation nếu các module đó chưa chạy thành công.


### Variation mồ côi

Nếu `product_variation.post_parent` không trỏ tới một `shop_posts` có
`post_type='product'`, importer không tạo product giả và không cố resolve mapping.
Variation đó được `skipped`, report `variants_orphaned` tăng, và không ghi target
hoặc mapping. Variation có parent product hợp lệ nhưng parent chưa được migrate
thì vẫn dừng với lỗi thiếu mapping; cần chạy `products` thành công trước `variants`.


## Cập nhật triển khai importer product_meta và body/excerpt

`webshop wp --module products` và `webshop migrate all` dùng cùng importer products.

- Bổ sung `post_excerpt` → `contents.excerpt`, `post_content` → `contents.body`, `entity_type=product`, relation_id lấy từ mapping sản phẩm. Giữ nguyên HTML/Unicode, không import revision, tạo hash/số từ/thời gian đọc theo cùng công thức CMS.
- Gom metadata được duyệt vào một dòng `product_meta` cho sản phẩm cha: thuế, số đo/đơn vị từ options, rating/review count, upsell/cross-sell, category/tag, ảnh đại diện/gallery.
- Tất cả ID liên kết đều resolve mapping theo source identity và kiểm tra target tồn tại; ghi thêm term_assignments/product_images. Không dùng ID nguồn trực tiếp.
- Hai lượt: core products trước, supplemental sau để upsell/cross-sell trỏ tới sản phẩm có ID nguồn lớn hơn vẫn resolve được trong cùng transaction.
- Giữ fingerprint core cũ để chạy lại các sản phẩm đã import. Mapping supplemental riêng `product_details_v1` bảo vệ body/metadata nguồn. Không sửa checksum migration đã áp dụng.
- Chỉ bổ sung dữ liệu thiếu hoặc chấp nhận dữ liệu đã khớp và có provenance đúng. Target content/metadata khác nguồn hoặc source thay đổi sau lần bổ sung đầu tiên thì conflict, không overwrite. Lỗi cuối run rollback cả core và supplemental.
- Preflight không INSERT/UPDATE: đếm products_pending, product_meta_pending, product_contents_pending và product_dependencies_pending. Sản phẩm mới phụ thuộc nhau chưa có ID đích được báo pending; confirm resolve lại sau lượt core.
- `--confirm` báo product_meta_inserted/product_contents_written. Sản phẩm cũ có thể báo existing nhưng các bộ đếm supplemental vẫn tăng vì được bổ sung metadata/content.

Phạm vi đợt này là metadata/nội dung **sản phẩm cha**. Metadata override riêng variation, toàn bộ chính sách product_type/visibility, lịch giảm giá/giá chuyên biệt và inventory không được coi đã hoàn tất bởi thay đổi này.

```bash
./target/debug/webshop wp --module products
./target/debug/webshop wp --module products --confirm
```

Không cần xóa sản phẩm đã import. Cần chạy media và taxonomy trước nếu sản phẩm tham chiếu ảnh/category/tag.
