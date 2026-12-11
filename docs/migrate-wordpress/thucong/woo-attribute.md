# Schema và kế hoạch chuyển đổi thuộc tính WooCommerce

Tài liệu thiết kế thuộc tính cha–con, liên kết sản phẩm/biến thể và importer `attributes`. Repo đã có 5 bảng cơ bản; phần mở rộng và lệnh attributes bên dưới là kế hoạch, chưa triển khai hoặc chạy import.

## 1. Phạm vi và mô hình

```text
shop_woocommerce_attribute_taxonomies → product_attributes (cha)
shop_terms + shop_term_taxonomy pa_*  → product_attribute_values (con)

product_attributes.id
    └── product_attribute_values.attribute_id
```

Một thuộc tính có nhiều giá trị. Mỗi giá trị thuộc đúng một thuộc tính. Đây là quan hệ định nghĩa thuộc tính–giá trị; không phải cây term dùng `parent_id`.

Ví dụ:

```text
Số lượng (code = so-luong)
├── 20  (slug = hai-muoi-hop)
├── 40  (slug = bon-muoi-hop)
└── 100 (slug = mot-tram-hop)
```

Không đưa các giá trị `pa_*` vào `terms`/`term_assignments` dùng chung. Tên taxonomy nguồn được tạo bằng `pa_` + `attribute_name`; WordPress không có khóa ngoại trực tiếp từ term tới `attribute_id`.

## 2. Dữ liệu nguồn đã kiểm tra

Nguồn: `.forgerust/tmp/wp-schema.sql` và `.forgerust/tmp/wp-in_test-has-has-data.sql`, prefix `shop_`.

- 18 định nghĩa trong `shop_woocommerce_attribute_taxonomies`.
- 408 bản ghi `shop_term_taxonomy` thuộc các taxonomy `pa_*`.
- Tất cả định nghĩa hiện có `attribute_type=select`, `attribute_orderby=menu_order`, `attribute_public=0`.
- Có cả thuộc tính dùng chung và thuộc tính riêng lưu trong `shop_postmeta`.
- Bảng `shop_wc_product_attributes_lookup` có 2.733 dòng; chỉ dùng đối soát/hỗ trợ lọc, không phải nguồn định nghĩa duy nhất.

| Code nguồn | Tên nguồn | Số giá trị taxonomy |
|---|---|---:|
| so-luong | Số lượng | 52 |
| so-mat | Số mặt | 3 |
| kich-thuoc | Kích thước | 201 |
| so-trang | Số trang | 17 |
| dinh-luong | Đinh lượng | 7 |
| nha-cung-cap | Nhà cung cấp | 4 |
| so-mat-in | Số mặt in | 2 |
| loai-giay | Loại giấy | 36 |
| so-lien | Số liên | 7 |
| can-mang | Cán màng | 3 |
| don-vi-gia | Đơn vị giá | 1 |
| don-vi-tinh | Đơn vị tính | 8 |
| hinh-thuc-in | Hình thức in | 13 |
| thanh-pham | Thành phẩm | 20 |
| dong-hoi | Đóng gói | 3 |
| dong-so-nhay | Đóng số nhảy | 1 |
| chat-lieu | Chất liệu | 27 |
| can-gap | Cấn thành phẩm | 3 |

Giữ nguyên tên và code nguồn, kể cả lỗi chính tả; không tự đổi mã vì biến thể tham chiếu các mã này. Số lượng trên là mốc của dump, không hard-code trong importer.

## 3. Schema `product_attributes` — thuộc tính cha

| Trường | Kiểu | Ý nghĩa |
|---|---|---|
| id | BIGINT UNSIGNED | ID thuộc tính Webshop |
| code | VARCHAR(200) | Mã duy nhất, ví dụ `so-luong`; không có tiền tố `pa_` |
| name | VARCHAR(200) | Tên hiển thị |
| input_type | VARCHAR(20) | Kiểu hiển thị lựa chọn; nguồn hiện tại là `select` |
| sort_by | VARCHAR(20) | `menu_order`, `name`, `name_num`, `id` |
| is_public | BOOLEAN | Bật trang lưu trữ công khai của thuộc tính; không phải cờ hiển thị trên từng sản phẩm |
| status | VARCHAR(30) | `active`, `inactive` |
| created_at / updated_at | TIMESTAMP(6) | Thời gian tạo/cập nhật trong Webshop |

```sql
CREATE TABLE product_attributes (
    id BIGINT UNSIGNED NOT NULL AUTO_INCREMENT,
    code VARCHAR(200) NOT NULL,
    name VARCHAR(200) NOT NULL,
    input_type VARCHAR(20) NOT NULL DEFAULT 'select',
    sort_by VARCHAR(20) NOT NULL DEFAULT 'menu_order',
    is_public BOOLEAN NOT NULL DEFAULT FALSE,
    status VARCHAR(30) NOT NULL DEFAULT 'active',
    created_at TIMESTAMP(6) NOT NULL DEFAULT CURRENT_TIMESTAMP(6),
    updated_at TIMESTAMP(6) NOT NULL DEFAULT CURRENT_TIMESTAMP(6)
        ON UPDATE CURRENT_TIMESTAMP(6),
    PRIMARY KEY (id),
    UNIQUE KEY uq_product_attributes_code (code),
    CONSTRAINT chk_product_attributes_sort
        CHECK (sort_by IN ('menu_order', 'name', 'name_num', 'id')),
    CONSTRAINT chk_product_attributes_status
        CHECK (status IN ('active', 'inactive'))
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_unicode_ci;
```

## 4. Schema `product_attribute_values` — giá trị con

| Trường | Kiểu | Ý nghĩa |
|---|---|---|
| id | BIGINT UNSIGNED | ID giá trị Webshop |
| attribute_id | BIGINT UNSIGNED | Khóa ngoại tới thuộc tính cha |
| name | VARCHAR(200) | Giá trị hiển thị, ví dụ `40` |
| slug | VARCHAR(200) | Mã giá trị, ví dụ `bon-muoi-hop` |
| description | LONGTEXT NULL | Mô tả trong `shop_term_taxonomy.description`, nếu có |
| sort_order | INT | Thứ tự tùy chỉnh của giá trị |
| status | VARCHAR(30) | `active`, `inactive` |
| created_at / updated_at | TIMESTAMP(6) | Thời gian tạo/cập nhật trong Webshop |

```sql
CREATE TABLE product_attribute_values (
    id BIGINT UNSIGNED NOT NULL AUTO_INCREMENT,
    attribute_id BIGINT UNSIGNED NOT NULL,
    name VARCHAR(200) NOT NULL,
    slug VARCHAR(200) NOT NULL,
    description LONGTEXT NULL,
    sort_order INT NOT NULL DEFAULT 0,
    status VARCHAR(30) NOT NULL DEFAULT 'active',
    created_at TIMESTAMP(6) NOT NULL DEFAULT CURRENT_TIMESTAMP(6),
    updated_at TIMESTAMP(6) NOT NULL DEFAULT CURRENT_TIMESTAMP(6)
        ON UPDATE CURRENT_TIMESTAMP(6),
    PRIMARY KEY (id),
    UNIQUE KEY uq_product_attribute_value_slug (attribute_id, slug),
    KEY idx_product_attribute_values_order (attribute_id, sort_order),
    CONSTRAINT fk_product_attribute_values_attribute
        FOREIGN KEY (attribute_id) REFERENCES product_attributes(id)
        ON DELETE RESTRICT,
    CONSTRAINT chk_product_attribute_values_status
        CHECK (status IN ('active', 'inactive'))
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_unicode_ci;
```

Không dùng `meta_key`, `meta_value`, `entity_type`, `entity_id` thay cho quan hệ cha–con. Slug chỉ duy nhất trong một thuộc tính; hai thuộc tính khác nhau có thể có cùng slug giá trị. Khi thuộc tính đã có giá trị, không được xóa cha; service dùng trạng thái inactive hoặc quy trình xóa có kiểm tra tham chiếu.

ID, fingerprint, run ID và nguồn website được lưu trong hạ tầng mapping/audit của module migration, không trộn vào cột nghiệp vụ. Khóa nguồn phải phân biệt từng website/database nguồn, không chỉ dùng chuỗi `wordpress` cho mọi website.

## 5. Quy tắc ánh xạ

### 5.1. Thuộc tính cha

| WooCommerce | Webshop |
|---|---|
| attribute_id | Mapping nguồn → `product_attributes.id` |
| attribute_name | code |
| attribute_label | name; nếu NULL/rỗng dùng attribute_name và ghi cảnh báo |
| attribute_type | input_type; kiểu plugin chưa hỗ trợ phải báo lỗi rõ ràng |
| attribute_orderby | sort_by |
| attribute_public | is_public, chỉ chấp nhận 0/1 |

### 5.2. Giá trị con

Truy vấn nguồn cơ bản:

```sql
SELECT
    a.attribute_id AS source_attribute_id,
    a.attribute_name,
    tt.term_taxonomy_id,
    t.term_id,
    t.name,
    t.slug,
    tt.description,
    tt.parent
FROM shop_woocommerce_attribute_taxonomies AS a
JOIN shop_term_taxonomy AS tt
    ON tt.taxonomy = CONCAT('pa_', a.attribute_name)
JOIN shop_terms AS t ON t.term_id = tt.term_id
ORDER BY a.attribute_id, tt.term_taxonomy_id;
```

Code phải thay prefix theo cấu hình đã kiểm tra identifier; không nội suy prefix tùy ý vào SQL.

| Nguồn | Đích |
|---|---|
| source_attribute_id | Resolve mapping cha → attribute_id |
| terms.name | name |
| terms.slug | slug; giữ nguyên để resolve biến thể |
| term_taxonomy.description | description |
| termmeta key `order` | sort_order nếu tồn tại và là số nguyên hợp lệ; thiếu thì 0 |
| term_taxonomy.count | Không chép; là dữ liệu tổng hợp |
| term_taxonomy.parent | Kỳ vọng 0 với thuộc tính; khác 0 phải báo để review, không bỏ âm thầm |

Đọc metadata bằng bước riêng để phát hiện key `order` trùng hoặc giá trị xung đột, tránh JOIN làm nhân bản giá trị. Các metadata plugin khác phải thống kê vào báo cáo để review.

Lưu mapping giá trị theo `(source_site, entity_kind, term_taxonomy_id)` và lưu cả `term_id`, taxonomy trong audit. Resolver biến thể dùng `(source_site, taxonomy, slug)` để tìm mapping; không dùng slug hoặc term_id đơn lẻ cho mọi thuộc tính.

## 6. Kế hoạch code chuyển đổi

Tích hợp vào `src/modules/migration/` hiện có, không tạo hệ importer độc lập:

| Phần | Công việc dự kiến |
|---|---|
| source / extractor | Đọc định nghĩa, taxonomy `pa_*`, terms và termmeta theo lô; kiểm tra định nghĩa/taxonomy mồ côi |
| transformer | Tạo `AttributeInput`, `AttributeValueInput`; kiểm tra kiểu dữ liệu và giữ slug nguồn |
| mapping | Resolve ID cha; lưu mapping định nghĩa và giá trị theo nguồn website |
| importer | Ghi cha trước, con sau, mapping và audit trong cùng transaction đích |
| validator | Preflight, kiểm tra FK, duplicate và reconciliation |
| report | Đếm cha/con riêng, inserted/existing/conflict/skipped và lý do |

Trình tự:

```text
1. Đọc và kiểm tra schema nguồn, prefix, quyền đọc.
2. Extract định nghĩa cha và toàn bộ giá trị pa_*.
3. Preflight toàn bộ tập định nghĩa/giá trị, chưa ghi bảng nghiệp vụ.
4. Mở transaction trên database Webshop.
5. Import product_attributes và mapping cha.
6. Resolve attribute_id rồi import product_attribute_values và mapping con.
7. Reconcile tên, code, slug, FK, sort_order và số lượng.
8. Commit transaction khi mọi kiểm tra đều đạt; lỗi thì rollback.
```

Nguồn phải được đóng ghi trong cửa sổ chuyển đổi hoặc đọc từ snapshot nhất quán. Không giả định transaction đích có thể khóa thay đổi trên database nguồn.

### 6.1. Idempotency và xung đột

- Mapping đã tồn tại, fingerprint không đổi và đích khớp: tính `existing`.
- Cùng nguồn nhưng fingerprint thay đổi: báo conflict, không tự ghi đè.
- Code cha hoặc `(attribute_id, slug)` đã tồn tại nhưng không có mapping nguồn tương ứng: dừng để đối chiếu; không tự gộp bằng tên.
- Mapping trỏ bản ghi đích bị thiếu hoặc bị sửa: báo conflict.
- Chạy lại không sinh thêm cha/con trùng; mapping và dữ liệu rollback cùng nhau.
- Không tự xóa thuộc tính/giá trị đích khi nguồn không còn bản ghi.

### 6.2. Liên kết sản phẩm và biến thể — bước phụ thuộc

Hai bảng trong tài liệu chỉ lưu danh mục định nghĩa và giá trị. Chưa thể hiện sản phẩm được chọn những giá trị nào hoặc biến thể sử dụng tổ hợp nào.

Code bước sau phải đọc:

- `shop_term_relationships`: giá trị dùng chung được gắn vào sản phẩm.
- `_product_attributes`: thuộc tính được dùng, `position`, `is_visible`, `is_variation`, `is_taxonomy`.
- `_default_attributes`: lựa chọn mặc định.
- `attribute_pa_*`: giá trị dùng chung trên biến thể.
- `attribute_*` không có `pa_`: thuộc tính riêng của sản phẩm; không tự gộp vào định nghĩa toàn cục.

Phải thiết kế bảng liên kết sản phẩm–thuộc tính, danh sách giá trị được phép chọn và `product_variant_attribute_values` trước khi chuyển phần này. Giá trị biến thể rỗng có thể có nghĩa “bất kỳ giá trị nào”, không tự tạo một giá trị con rỗng. Thuộc tính riêng được báo cáo riêng và giữ trong nguồn/staging cho bước tiếp theo; không báo hoàn tất toàn bộ thuộc tính sản phẩm chỉ vì đã chuyển hai bảng danh mục.

## 7. Preflight và đối soát

Preflight cần kiểm tra:

- Định nghĩa code trùng/rỗng; type, orderby, public không hợp lệ.
- Taxonomy `pa_*` không có định nghĩa cha; term không tồn tại; parent khác 0.
- Giá trị trùng slug trong cùng cha theo collation database đích; tên/slug quá dài hoặc rỗng.
- Metadata thứ tự trùng/xung đột hoặc không phải số nguyên.
- Xung đột mapping và dữ liệu đích, kể cả khi chạy lại.
- Thống kê thuộc tính riêng và metadata chưa hỗ trợ.

Đối soát riêng từng tập:

```text
source attribute definitions = inserted parents + existing parents
source pa_* values          = inserted children + existing children
```

Mặc định không bỏ giá trị lỗi để vẫn commit. Nếu có ngoại lệ được duyệt, phải đếm skipped và lý do cụ thể trong báo cáo. Kiểm tra mọi con có cha đúng, mapping đầy đủ và fingerprint khớp; lỗi đối soát phải rollback.

## 8. Migration schema và kiểm thử dự kiến

- Mỗi bảng có cặp file migration up/down riêng; tạo cha trước con, rollback con trước cha.
- Repo đang có hai bảng tên này theo schema generic. Phải kiểm tra dữ liệu và các consumer trước khi thay schema; không chạy lại CREATE TABLE hoặc xóa bảng đang có dữ liệu.
- Nếu chưa áp dụng migration ở môi trường triển khai: điều chỉnh file gốc sau khi kiểm tra lịch sử. Nếu đã áp dụng: tạo migration nâng cấp mới, có backup và đối soát; không sửa checksum migration đã chạy.
- Rà soát service variants/pricing và importer hiện tại đang dùng các cột generic trước khi chuyển sang cột chuyên biệt.
- Kiểm thử meaningful: đúng 1 cha–nhiều con; cùng slug ở hai cha; taxonomy mồ côi; slug trùng trong một cha; chạy lại không trùng; conflict không ghi đè; rollback dữ liệu và mapping khi một con lỗi.

## 9. CLI dự kiến

Dự kiến bổ sung module `attributes` vào CLI `webshop wp`; đây là cú pháp cần triển khai và kiểm tra help, chưa khẳng định CLI hiện tại đã hỗ trợ.

Preflight:

```bash
webshop wp --module attributes --database=in_test --user=tinsinhphucer --prefix=shop_
```

Import sau khi preflight đạt:

```bash
webshop wp --module attributes --database=in_test --user=tinsinhphucer --prefix=shop_ --confirm
```

Sử dụng cơ chế password an toàn hiện có của CLI; không ghi password vào tài liệu, log hay mapping. Báo cáo phải ghi rõ phạm vi là định nghĩa thuộc tính và giá trị dùng chung; phần gắn sản phẩm/biến thể được báo trạng thái riêng.


## 10. Thiết kế module attributes hoàn chỉnh — cập nhật

Phần này thay thế phạm vi giới hạn hai bảng và bước liên kết còn để sau tại mục
6.2/9. Mục tiêu là một module chuyển đủ định nghĩa, giá trị, lựa chọn của sản phẩm,
lựa chọn mặc định và tổ hợp của biến thể. Không đổi dữ liệu WordPress nguồn.

### 10.1. CLI và thứ tự chạy

Lệnh dự kiến triển khai, **chưa dùng được trong CLI hiện tại**:

```bash
# Đọc WP_* từ .env ở root dự án; chỉ kiểm tra
webshop wp --module attributes

# Ghi sau khi preflight đạt
webshop wp --module attributes --confirm
```

Thứ tự: `users → media/taxonomy → products → variants → attributes`.
Module attributes không tự chạy products/variants, không tạo sản phẩm/biến thể giả.
Với các module đã import trước, attributes chỉ tạo các liên kết còn thiếu.
Preflight phải phát hiện toàn bộ dependency thiếu trước confirm.

### 10.2. Năm bảng đích và các cột bổ sung

Không thêm bảng nghiệp vụ thứ sáu. Giữ schema 5 bảng tại migrations hiện có:

| Bảng | Trách nhiệm |
|---|---|
| product_attributes | Định nghĩa thuộc tính toàn cục hoặc riêng của một product |
| product_attribute_values | Các giá trị thuộc đúng một định nghĩa cha |
| product_attribute_assignments | Product dùng thuộc tính nào, thứ tự và cờ hiển thị/biến thể |
| product_attribute_value_assignments | Các giá trị được phép chọn và giá trị mặc định trên product |
| product_variant_attribute_values | Mỗi variant chọn một giá trị cụ thể hoặc bất kỳ giá trị nào của một thuộc tính |

Cần migration nâng cấp riêng từng bảng đã chạy, không sửa checksum file cũ:

| Bảng | Thay đổi đề xuất | Quy tắc |
|---|---|---|
| product_attributes | `scope_product_id BIGINT UNSIGNED NULL` FK products.id ON DELETE RESTRICT | NULL: toàn cục; có ID: thuộc tính riêng chỉ product đó được dùng |
| product_attribute_value_assignments | `is_default BOOLEAN NOT NULL DEFAULT FALSE` | Tối đa một default cho mỗi product_attribute_assignment_id |
| product_attribute_value_assignments | `default_marker TINYINT` generated từ is_default; unique `(product_attribute_assignment_id, default_marker)` | TRUE → 1, FALSE → NULL; chỉ tối đa một default, không bắt buộc có default |
| product_variant_attribute_values | `attribute_value_id` cho phép NULL | NULL có nghĩa “any”, không có nghĩa dữ liệu bị thiếu |
| product_variant_attribute_values | `selection_mode VARCHAR(10) NOT NULL DEFAULT 'exact'` | CHECK: exact cần value khác NULL; any cần value NULL |

`product_attributes.code` tiếp tục unique toàn hệ thống. Giữ nguyên code toàn cục.
Code riêng tạo ổn định từ source identity + source product ID + SHA-256 của key
thuộc tính nguồn; giới hạn <=200 ký tự. Tên hiển thị giữ nguyên, không gộp theo tên
với thuộc tính toàn cục hoặc product khác. Mapping lưu key nguồn đầy đủ.
Nếu code toàn cục trùng code kỹ thuật đã có, báo conflict, không đổi code âm thầm.

Giá trị riêng giữ nguyên tên gốc; slug kỹ thuật ổn định từ hash giá trị UTF-8 khi
không có slug WordPress. Không tự bỏ dấu hoặc gộp theo tên. Trùng tên theo collation
nhưng khác giá trị nguồn phải báo conflict để xét, không chọn tùy ý.

FK đơn lẻ hiện chưa bảo đảm value thuộc đúng attribute. Migration phải kiểm tra
các dòng hiện có trước khi thêm unique `(attribute_id,id)` trên bảng values và FK
kép `(attribute_id,attribute_value_id)` ở bảng variant values. Product value
assignments cần importer/service kiểm tra chéo qua assignment.attribute_id.
Importer và service đều phải kiểm tra scope và các quan hệ sau:

- attribute riêng có scope_product_id bằng product đang gắn;
- value.attribute_id bằng assignment.attribute_id;
- variant.product_id bằng product của assignment;
- thuộc tính variant phải là assignment có is_variation=true;
- value cụ thể của variant nằm trong danh sách product cho phép;
- `any` chỉ hợp lệ khi thuộc tính được khai báo trên product, có tập giá trị hợp lệ;
- default phải thuộc danh sách cho phép, không tự chọn giá trị đầu tiên.

### 10.3. Nguồn và mapping đủ 5 bảng

| Nguồn WooCommerce | Đích / cách resolve |
|---|---|
| woocommerce_attribute_taxonomies | product_attributes toàn cục, scope_product_id=NULL |
| terms + term_taxonomy có taxonomy=pa_<code> | product_attribute_values qua mapping cha |
| termmeta.order | sort_order của giá trị dùng chung |
| product postmeta._product_attributes | assignments: position→sort_order, is_visible, is_variation |
| _product_attributes.is_taxonomy=1 và term_relationships | value_assignments qua term_taxonomy mapping; không lấy mọi giá trị toàn cục |
| _product_attributes.is_taxonomy=0 | định nghĩa riêng theo product; tách danh sách value theo dấu `|` của WooCommerce, giữ thứ tự |
| product postmeta._default_attributes | đặt is_default trên value_assignment tương ứng |
| variation postmeta.attribute_pa_* | resolve taxonomy + slug; ghi variant values selection_mode=exact |
| variation postmeta.attribute_* riêng | resolve theo key thuộc tính của product cha + giá trị riêng |
| variation attribute có value rỗng | một dòng selection_mode=any, value_id=NULL; không tạo value rỗng |
| thuộc tính biến thể không có key | any trong allowed values của thuộc tính cha đã khai báo; warning/audit riêng |

Không suy ra quan hệ từ wc_product_attributes_lookup vì đây là bảng tổng hợp.
Chỉ dùng bảng lookup để đối chiếu; khác biệt phải xuất báo cáo, không tự sửa nguồn.
Không dùng _default_attributes của variation thay cho mặc định ở product cha.
Không mở rộng wildcard thành nhiều variant và không tự quyết định variant mặc định.

Key riêng WooCommerce cần canonicalization tương thích sanitize_title để tra key
attribute_*; thử exact key trước, chỉ dùng chuẩn hóa đã kiểm chứng với dump. Nếu hai
key chuẩn hóa thành cùng mã hoặc một value khớp nhiều cách, báo ambiguity. Không
đoán theo label hoặc tự ghép vào pa_* cùng tên.

### 10.4. Số liệu dump phục vụ kiểm thử

Đọc lại `.forgerust/tmp/wp-in_test-has-has-data.sql`:

- 298 dòng metadata `_product_attributes`.
- 231 dòng `_default_attributes`, gồm cả metadata ở variation; không đồng nghĩa
  231 sản phẩm có mặc định.
- Các key riêng có thật: attribute_kich-thuoc (106), attribute_so-luong (374),
  attribute_so-mat (6), attribute_so-trang (2), attribute_nha-cung-cap (15),
  attribute_dinh-luong (12), attribute_so-mat-in (28), attribute_loai-giay (72),
  attribute_so-lien (82).

Đây là số dòng metadata trong dump, chưa phải số entity hợp lệ cần import.
Không hard-code số lượng; preflight phân loại đúng product/variation và orphan.

### 10.5. Cấu trúc code dự kiến

Tích hợp pipeline hiện có, không tạo CLI/importer độc lập:

| Vị trí | Công việc |
|---|---|
| importer/mod.rs | Thêm MigrationModule::Attributes, parser, dispatch preflight/confirm và thứ tự dependency |
| source / extractor | Snapshot repeatable-read read-only, đọc định nghĩa, pa_*, metadata product/variation và relationships theo batch |
| transformer/attributes.rs | Parse PHP serialized bằng parser giới hạn sẵn có; chuẩn hóa flags, order, key/value, exact/any/default |
| mapping | Key toàn cục theo source attribute ID; value toàn cục theo term_taxonomy_id; key riêng theo product source ID + raw key |
| importer/attributes.rs | Resolve product/variant, ghi đủ 5 bảng và mapping/audit trong transaction |
| validator | Chạy cùng transformation và lookup đích trong preflight, kiểm tra uniqueness/collation, scope/FK, conflict và reconciliation |
| report.rs | Counter riêng từng tập, warning và lý do ngoài phạm vi |
| CLI tests | Nhận `--module attributes`, không cần password trên command line, confirm là ranh giới ghi |

Mapping hiện nhận source_entity_id chuỗi; không ép ID ghép sang u64 hoặc chỉ lấy
hash ngắn. Cần helper mapping cho string key có namespace và fingerprint đầy đủ.
Source type phân biệt attribute, attribute_value, product_attribute_assignment,
product_attribute_value_assignment, variant_attribute_selection. Bảng liên kết có
PK ghép phải có helper mapping typed-key/verification phù hợp; không giả ID
AUTO_INCREMENT hoặc lưu một ID value làm bằng chứng đầy đủ của quan hệ.

### 10.6. Quy trình an toàn

1. Kiểm tra 5 bảng, cột mở rộng, mapping/audit và source schema.
2. Đọc snapshot nhất quán, phát hiện duplicate metadata; duplicate khác giá trị
   là conflict, không dùng LIMIT 1 để chọn ngẫu nhiên.
3. Parse serialized không thực thi PHP; giới hạn bytes/depth/elements và phát hiện
   key trùng trước khi đưa vào map. Không nuốt lỗi decode bằng default.
4. Tạo toàn bộ kế hoạch cha/con/assignments/default/variant, phân loại ngoài phạm vi.
5. Resolve mapping products và variants, xác minh row đích và ownership.
6. Preflight kiểm tra cùng dữ liệu với confirm; chỉ SELECT, không ghi audit/mapping.
7. Confirm mở một transaction đích cho module, kiểm tra lại conflict dưới khóa,
   ghi lần lượt cha → con → product assignments → allowed values/default → variant selections.
8. Ghi mapping và audit cùng transaction; đối soát từng tập trước commit.
9. Lỗi ở bất kỳ tập nào rollback toàn module. Report chỉ báo committed sau commit.

Không dùng nguồn trực tiếp thay đổi trong lúc import. Preflight trước đó không thay
thế kiểm tra lại snapshot và dependency khi confirm.

### 10.7. Ngoại lệ, xung đột và idempotency

- Fingerprint không đổi nhưng target thiếu/khác: conflict, không coi existing.
- Fingerprint nguồn đổi: conflict, không tự ghi đè.
- Target cùng code/slug/composite key nhưng chưa có mapping: dừng để review,
  không tự nhận ownership hoặc gộp theo tên.
- Variation có parent product hợp lệ nhưng thiếu mapping product/variant: chặn
  và chỉ rõ dependency cần chạy; không tự import dependency.
- Variation mồ côi đã bị module variants loại: ghi ngoài phạm vi kèm variation
  ID và parent ID, đếm riêng. Nếu đã có mapping đích mà nguồn trở thành mồ côi,
  báo conflict thay vì bỏ qua quan hệ cũ.
- Thuộc tính/value chưa khai báo trên product, thiếu taxonomy/definition hoặc
  default không thuộc tập cho phép: fail có source ID/key, không tự bổ sung.
- Không xóa liên kết do Webshop tạo; dữ liệu nhập trùng khớp thì existing.
- Custom attribute không được âm thầm bỏ qua; chưa hỗ trợ phải chặn confirm và
  report phần chưa hỗ trợ, không báo đã hoàn tất attributes.

### 10.8. Report và điều kiện hoàn tất

Counter riêng cho 5 tập: definitions, values, product_assignments,
allowed_values, variant_selections; mỗi tập gồm checked/inserted/existing/pending.
Báo thêm defaults_checked, any_selections, local_attributes,
orphan_variants_excluded, warnings, conflicts/errors và danh sách ID/lý do trong
artifact report không chứa password hoặc dữ liệu user.

Đối soát từng tập sau phân loại:

```text
eligible source rows = inserted + existing
checked source rows = eligible + explicitly excluded
```

Preflight: inserted=0, pending là số sẽ thêm, vẫn báo đủ mapping thiếu/conflict.
Không lấy số rows postmeta làm số thuộc tính đã chuyển.

Test bắt buộc: global/local cùng tên không gộp; value cùng slug khác cha;
exact selection đúng FK; missing key và empty value đều any nhưng missing có audit; default ngoài allowed bị chặn;
duplicate serialized/meta; parent/variant thiếu; target collision theo collation;
chạy hai lần không trùng; lỗi cuối transaction rollback cả cha/con/links/audit;
preflight không thay đổi bất kỳ bảng đích nào. Có integration test MariaDB tạm
đi qua orchestrator/CLI và schema thật, không dùng database vận hành.

Hoàn tất module chỉ khi đủ 5 tập, migration nâng cấp, CLI, test và reconciliation.
`variants` import thành công một mình không chứng minh thuộc tính đã được chuyển.


## 11. Trạng thái triển khai và vận hành

Đã triển khai importer cả 5 bảng trong `src/modules/migration/importer/attributes.rs`.
Module `attributes` được dispatch ở orchestrator cho cả preflight và confirm.
Schema bổ sung nằm ở migration 20261215003400–20261215003700, mỗi bảng một cặp
up/down; không sửa checksum migration cũ.

```bash
webshop migrate
webshop wp --module attributes
# Chỉ chạy khi preflight đầy đủ thành công:
webshop wp --module attributes --confirm
```

- Preflight chỉ đọc; report có ready_to_confirm=true khi kế hoạch đầy đủ và
  mapping/target không xung đột. incomplete_sections rỗng khi đã kiểm tra đủ.
- Counter mỗi tập: checked = inserted + existing + pending; preflight inserted=0.
  Tổng checked gồm đủ 5 tập và thuộc tính riêng, không còn cố định ở 426.
- Định nghĩa global giữ type, sort_by, public đúng nguồn; không hard-code defaults.
- Custom attribute có scope_product_id, code theo source identity/product/key;
  không gộp global/local dù cùng tên.
- Fingerprint dùng field đã chuẩn hóa và reference logic có namespace. Mapping
  string key là SHA-256 của source identity logic theo từng entity kind; source
  website được bind riêng trong mọi truy vấn mapping. Quan hệ PK kép được xác
  minh đầy đủ, không coi một ID thành bằng chứng đủ của cả quan hệ.
- Slug/code uniqueness kiểm tra theo utf8mb4_unicode_ci; dữ liệu đích đã map được
  so sánh text theo byte để không bỏ qua chỉnh sửa khác hoa/thường hoặc dấu.
- Confirm insert-only, không tự nhận target không có mapping và không overwrite.
  Mapping, dữ liệu, audit warnings và đối soát cùng một transaction.
- Orphan variation được report cả source ID/parent ID; confirm ghi audit với mã
  ATTRIBUTE_ORPHAN_VARIANT, chống trùng audit qua mapping riêng. Orphan đã có
  mapping variation đích thì conflict, không tự bỏ qua.

### Metadata legacy trong dump

WordPress có thể giữ key `attribute_so-luong` cũ sau khi đổi sang taxonomy
`pa_so-luong`. Importer ưu tiên key khớp khai báo hiện tại trên product:
`attribute_pa_so-luong`. Chỉ fallback key không có `pa_` khi product không khai
báo một local attribute cùng key đó. Key cũ không được dùng có warning và audit
ATTRIBUTE_COMPATIBILITY, không xóa hoặc sửa dữ liệu WordPress.

Trong phạm vi đúng một assignment, resolve value bằng slug chính xác trước;
nếu thiếu thì thử label hoặc alias slug đã chuẩn hóa, chỉ nhận duy nhất một
allowed value. Không tìm label ngoài product allowed values. Nhiều candidate là
conflict. Default có thể dùng label legacy theo cùng quy tắc, không chọn ngẫu nhiên.

Key có value rỗng hoặc thiếu dòng metadata cho thuộc tính variation đã khai báo
trên product cha đều tạo selection_mode=any theo semantics WooCommerce. Thiếu key
có cảnh báo/audit riêng để phân biệt với lựa chọn rỗng tường minh. Khi có canonical key, legacy value không thay thế canonical. Khi chỉ có
nhiều legacy key thì phải cùng resolve về một selection.

### Kiểm thử

- Unit: serialized invalid flags, resolve label có/không mơ hồ, mapping pending
  không dùng ID 0 và reconciliation counter.
- MariaDB tích hợp qua orchestrator: global + local, allowed/default, exact/any,
  scope và FK, preflight không ghi, confirm đủ 5 bảng, retry không trùng,
  target edits/collision bị chặn, lỗi cuối write transaction rollback row mới
  và mapping, audit orphan không ghi trùng.
- Snapshot dump thật trong MariaDB tạm kiểm tra variation 1020 thiếu key
  pa_kich-thuoc: tạo wildcard trong allowed values của cha, có warning/audit.
  Kiểm thử plan nguồn không thay thế preflight mapping và conflict trên database đích.

```bash
cargo test --lib modules::migration::importer::attributes::tests
ATTRIBUTES_TEST_PORT=<port-test> cargo test --test attributes_import -- --ignored
# wp_snapshot cần chứa bản dump riêng biệt, không trỏ database vận hành:
ATTRIBUTE_DUMP_TEST_PORT=<port-test> cargo test --lib dump_plan_validation -- --ignored
```

Semantics missing-row được đối chiếu mã WooCommerce: một variation không có
metadata row cho thuộc tính đã khai báo ở cha chấp nhận any value. Importer không
sửa WP, không tạo value giả, không mở rộng tổ hợp variants; ghi selection_mode=any,
attribute_value_id=NULL. Vẫn chặn thiếu parent/assignment, allowed values rỗng,
selection không hợp lệ, duplicate khác giá trị và conflict mapping.

Nguồn tham khảo: WooCommerce `read_variation_attributes` và
`wc_get_product_variation_attributes`, tại
https://github.com/woocommerce/woocommerce/blob/trunk/plugins/woocommerce/includes/data-stores/class-wc-product-variable-data-store-cpt.php .


Kiểm thử dump hiện vượt qua variation 1020 (missing-row wildcard) và 1058
(bổ sung allowed value từ canonical selection đúng taxonomy, xem bên dưới).
Test unit/integration xác nhận audit cùng transaction, preflight không ghi
và retry không trùng.


### Bổ sung quan hệ nguồn thiếu từ lựa chọn biến thể cụ thể

Importer dùng hợp các term_relationships của product và giá trị cụ thể trong
canonical attribute_pa_* của các variation con. Chỉ bổ sung khi product đã khai
báo taxonomy đó là is_variation=true, variation thuộc chính product, và giá trị
resolve duy nhất trong định nghĩa cùng taxonomy. Không lấy mọi giá trị toàn cục,
không tạo value mới, không đổi selection cụ thể thành any, không gộp local/global.
Ví dụ variation 1058 thuộc product 1019 chọn 6cm-x-24cm có thật trong
pa_kich-thuoc nhưng thiếu term_relationships của cha; bổ sung allowed-value đích
và ghi warning/audit ATTRIBUTE_COMPATIBILITY trong cùng transaction.

Metadata attribute_* không còn khai báo là variation attribute trên cha không
được áp dụng; report/audit ghi key, source IDs và fingerprint value gốc. Đây là
metadata legacy mà WooCommerce bỏ qua, không dùng để tự tạo quan hệ mới.
Key của thuộc tính hiện khai báo nhưng có giá trị không tồn tại/mơ hồ trong
source taxonomy hoặc local allowed-values vẫn chặn; không sửa WordPress nguồn.

Kiểm thử dump thật đã tạo được plan gồm 5.620 records sau hai quy tắc này.
Con số chỉ áp dụng snapshot dump, không hard-code hoặc đồng nghĩa đã import
vào database vận hành. Phải chạy preflight đích để kiểm tra mapping/collision.
Quy tắc trong mục này thay thế các đoạn cũ chặn mọi quan hệ parent bị thiếu.
