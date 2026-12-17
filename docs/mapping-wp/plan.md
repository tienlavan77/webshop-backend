# Kế hoạch mapping WordPress → Webshop cho toàn bộ bảng

Ngày đối chiếu: 12/12/2026. Đây là kế hoạch thiết kế, chưa phải cấu hình được CLI thực thi. Không thay schema, chạy import hoặc sửa dữ liệu theo tài liệu này ở bước lập kế hoạch.

## Cập nhật thiết kế attributes ngày 14/12/2026

Kế hoạch đích đã đổi: gộp `product_attribute_values` vào `product_attributes`, dùng `parent_id` phân biệt cha/con. Cha name/slug lấy attribute_label/attribute_name; con name/slug lấy terms.name/terms.slug. Các mục inventory 44 bảng và schema hai bảng phía dưới mô tả baseline hiện tại, không còn là thiết kế cuối cho attributes.

Ánh xạ mới: [attributes.md](attributes.md). Schema 13 cột, quy trình bốn bước, thứ tự root→child→assignments→allowed/default→variant selections và kế hoạch nâng cấp FK/mapping an toàn: [woo-attribute.md](../migrate-wordpress/thucong/woo-attribute.md).

Chưa đổi migrations, manifest runtime, code hoặc dữ liệu trong bước cập nhật kế hoạch này.

## 1. Phạm vi và căn cứ

- Schema chuẩn: toàn bộ `migrations/*.up.sql`, tính cả các ALTER đến `20261215004000`; có **44 bảng ứng dụng**. `_sqlx_migrations` là bảng SQLx tự quản, xử lý riêng ở cuối tài liệu.
- Nguồn mẫu: `.forgerust/tmp/tinsinhphat-2026-12-12-211838.sql`, 59 bảng prefix `tsp_`. Prefix phải lấy từ cấu hình, không hard-code `tsp_` hoặc `wp_`.
- Đối chiếu code hiện có tại `src/modules/migration/importer/` và điều phối tại `src/cli/commands/migration_all.rs`.
- Mọi bảng đích phải có một hợp đồng mapping, kể cả bảng không lấy dữ liệu WP. Mọi cột phải có disposition: lấy nguồn, chuyển đổi, resolve quan hệ, tự sinh, dùng default có chủ đích, NULL hoặc không import.
- Một bảng nguồn có thể cấp dữ liệu cho nhiều bảng đích; một bảng đích có thể cần JOIN, pivot meta và xử lý hai lượt. Không giả định ánh xạ 1–1 giữa hai database.
- Không tạo lại các bảng đã bỏ như customers, content_*, inventory_* chỉ để giống WP. Bảng chưa tồn tại là phần mở rộng cần kế hoạch schema riêng.

## 2. Cấu trúc bộ mapping sẽ triển khai

```text
mapping-wp/
  manifest.toml          # version bộ mapping, checksum, dependency, schema đích
  policies.toml          # kiểu, NULL, duplicate, timestamp, conflict
  tables/
    users.toml
    ...                 # một hợp đồng cho mỗi bảng đích trong 44 bảng
  source-dispositions.toml  # bảng/post_type/meta key được dùng hoặc loại và lý do
```

Đây là vị trí cấu hình dự kiến, chưa tạo engine hoặc các TOML trong bước này. Tài liệu duyệt nằm tại `docs/mapping-wp/`.

Mỗi hợp đồng bảng phải khai báo:

| Thành phần | Nội dung bắt buộc |
|---|---|
| Nhận diện | Bảng đích, module sở hữu, version, mode `import`/`seed`/`runtime`/`generated`/`excluded` |
| Nguồn | Bảng, điều kiện lọc, JOIN, khóa nguồn, phân loại meta, snapshot cần đọc |
| Cột | Cột nguồn hoặc biểu thức; kiểu đích, độ dài, precision/scale, NULL/default, transformer |
| Trùng | Khóa unique thực tế, so sánh theo collation đích, hành động cụ thể |
| Quan hệ | Loại mapping, ID nguồn, bảng đích, bắt buộc hay tùy chọn, xử lý mất nguồn |
| Ghi | Transaction group, fingerprint, trường được sở hữu, quy tắc chạy lại |
| Đối soát | Số entity/quan hệ, dữ liệu excluded/pending, kiểm tra sau commit |
| Trạng thái | Chưa có importer, có một phần, hoặc đã kiểm chứng với trường hợp cụ thể |

Mapping chỉ gọi transformer Rust đã đăng ký và kiểm tra kiểu; không chạy SQL/script tùy ý từ file cấu hình. Engine chịu trách nhiệm query có bind, transaction, resolve ID, validation và audit. Nghiệp vụ tiền, wildcard attribute, lịch sử đơn hàng vẫn cần transformer chuyên biệt.

## 3. Quy tắc dùng chung

### Nguyên tắc tiếp tục migration theo từng bản ghi

Một bản ghi lỗi không được làm dừng toàn bộ module nếu có cách chuyển đổi xác định và không chiếm nhầm dữ liệu khác:

| Tình huống | Cách xử lý chung |
|---|---|
| Khóa nghiệp vụ bị trùng nhưng có namespace fallback ổn định | Tạo bản sao đích bằng source ID/namespace đã khai báo, giữ giá trị nguồn trong warning và mapping; không gộp vào bản ghi khác |
| Trường tùy chọn thiếu/rỗng hoặc giá trị không hợp lệ nhưng schema có default nghiệp vụ | Dùng default đã ghi trong contract, phân biệt `NULL`, rỗng, `0`, `false`; ghi warning và giữ source bất biến |
| Không có giá trị bắt buộc và không có default hợp lệ | Deferred riêng bản ghi, ghi source ID/lý do, tiếp tục các bản ghi độc lập |
| Fallback cũng trùng, quá dài hoặc không hợp lệ | Deferred riêng bản ghi; không cắt, không sinh hậu tố ngẫu nhiên, không dừng cả batch |
| Quan hệ bắt buộc không resolve được | Deferred entity và các quan hệ phụ thuộc; chỉ dừng module nếu không thể cô lập transaction hoặc schema |
| Mapping/target đã tồn tại nhưng fingerprint hoặc ownership khác | Conflict của bản ghi; không ghi đè hay nhận ownership; các entity độc lập vẫn tiếp tục |
| Lỗi schema, transaction, connection hoặc constraint toàn module | Dừng module và rollback transaction; không báo module hoàn tất |

`deferred`, `warning` và `conflict` phải xuất hiện trong report với source ID. Confirm vẫn commit các bản ghi hợp lệ trong transaction module; preflight không ghi target. Quy tắc này không cho phép tự gộp user, order hoặc payment chỉ vì trùng email/mã.

| Tình huống | Cách xử lý |
|---|---|
| Trùng username | Lỗi cả khi preflight và confirm; không tự gộp vào admin đã cài |
| Trùng email | Cho phép; email là thông tin liên hệ. Giữ username duy nhất; migration 040 bỏ unique email |
| Cùng source identity + entity + ID, cùng fingerprint | Đối soát target còn tồn tại, đúng kiểu và trường được quản lý; `existing`, không thêm dòng |
| Cùng mapping nhưng fingerprint khác | `source_changed`; không tự ghi đè. Muốn đồng bộ thay đổi cần chế độ riêng được định nghĩa |
| Target trùng khóa nghiệp vụ nhưng chưa có mapping | `identity_conflict`; không tự nhận tài khoản/bản ghi có sẵn bằng tên/email/slug |
| Bản ghi con không có ID riêng | Khóa nguồn ghép ổn định, ví dụ `(order_id,address_type)`; không dùng vị trí mảng nếu không có cam kết ổn định |
| Meta scalar trùng key, cùng giá trị | Gộp logic một giá trị, đếm và audit số dòng nguồn |
| Meta scalar trùng key, khác giá trị | Báo conflict; không lấy dòng cuối ngầm. Trường đa trị phải khai báo rõ |
| Không có giá trị | Phân biệt không có key, SQL NULL, chuỗi rỗng, số 0, false và mảng rỗng. Chỉ đổi sang NULL theo từng trường |
| Cột bắt buộc thiếu | Lỗi trừ khi có fallback cụ thể bên dưới; không tự bịa email, giá, người dùng |
| Cột tùy chọn thiếu | NULL; chỉ dùng default nếu ý nghĩa nghiệp vụ đã khai báo |
| Quá chiều dài hoặc decimal overflow | Lỗi, không cắt chuỗi/làm tròn âm thầm. Kiểm tra byte cho TEXT và ký tự cho VARCHAR |
| Tiền/kích thước | Parse decimal chính xác; tiền theo đơn vị tiền tệ, kích thước có đơn vị; không đi qua float |
| Ngày giờ WP | Decode DATETIME đúng kiểu; ưu tiên GMT hợp lệ; fallback giờ local chỉ khi có timezone nguồn xác định. Ngày zero xử lý theo từng trường, không biến thành thời điểm chạy import |
| Quan hệ có nguồn và chưa import | `blocked_dependency`; chạy module tiên quyết. Không coi ID WP là ID Webshop |
| Quan hệ nguồn đã xóa | Chỉ cho NULL khi trường nullable và có policy cụ thể; audit source ID. Quan hệ bắt buộc thì lỗi |
| Chu trình parent | Phát hiện trước commit; lỗi thay vì ngắt cây tùy ý |
| Chuỗi HTML/shortcode | Giữ nội dung nguồn, không thực thi shortcode/PHP; hiển thị an toàn thuộc tầng API/UI |
| PHP serialized | Parse có giới hạn độ sâu/kích thước, không deserialize thành đối tượng thực thi |
| Mapping rule thay đổi | Version/checksum mới, báo khác biệt trước chạy; không thay fingerprint cũ ngầm |
| Log | Có source ID, bảng/cột, mã lỗi, rule; che mật khẩu, token và dữ liệu cá nhân không cần thiết |

Nguồn WP chỉ đọc. Mỗi transaction ghi bản ghi và identity mapping cùng nhau. Không ghi mapping cho entity chưa tồn tại. Không dùng `INSERT IGNORE` để che xung đột.

## 4. Phương án cho từng bảng

Các mục dưới đây là hợp đồng mục tiêu. Dòng “hiện trạng” phản ánh phạm vi code, không cam kết tất cả trường đã được triển khai hoặc đối soát đầy đủ. Mỗi nhóm cột ghi cùng dòng phải được tách thành entry riêng khi viết cấu hình chính thức.

### 4.1. `users`

| Trường đích | Nguồn/quy tắc |
|---|---|
| username, email, password_hash | users.user_login, user_email, user_pass; giữ hash WP, không thể đổi hash sang Argon2 khi không biết mật khẩu |
| is_active, account_status | Transformer user_status, không suy đoán từ role |
| created_at, updated_at | user_registered hợp lệ; updated_at dùng quy tắc nguồn đăng ký khi không có ngày sửa |
| id | Tự sinh; mapping `users:WP_ID → users.id` |

Trùng email cho phép; username rỗng/trùng theo collation là lỗi. Email rỗng giữ chuỗi rỗng nếu policy hiện tại chấp nhận, không ghi NULL vào cột NOT NULL. Mapping đã có phải đối soát; không nhận admin cài đặt theo email. Hiện có importer; cần chuyển quy tắc sang hợp đồng chung.

### 4.2. `user_profiles`

Nguồn users + usermeta, một hồ sơ mỗi mapped user_id.

| Trường đích | Nguồn/quy tắc |
|---|---|
| first_name, last_name | first_name/last_name; fallback billing_first_name/billing_last_name |
| full_name | display_name; fallback ghép first_name và last_name |
| phone | billing_phone; fallback shipping_phone |
| nickname, user_nicename | nickname; users.user_nicename |
| company_name, company_industry, tax_number, salutation | billing_company, billing_industry, billing_taxcode, billing_sex; salutation không suy ra gender |
| website, bio, locale | user_url, description, locale |
| customer_code, gender, date_of_birth, timezone | Chỉ map key có bằng chứng trong nguồn; không có thì NULL |
| avatar_media_id | Key avatar attachment được xác nhận → mapping media; URL Gravatar không phải attachment ID |

Khóa user_id; customer_code khác NULL trùng là lỗi. Trường thiếu NULL, không ghi rỗng đè dữ liệu hiện có. Hồ sơ có sẵn chưa được importer sở hữu phải báo khác biệt trước backfill. Hiện importer có phần lớn trường cơ bản, cần bổ sung kiểm tra toàn bộ cột/ownership.

### 4.3. `user_addresses`

Nguồn usermeta billing_* và shipping_*; key nhận diện `(WP user ID, address_type)`. user_id qua mapping users. first_name/last_name/company/email/phone/address_1/address_2/city/state/country/postcode và key địa phương đã xác nhận → các cột tương ứng; recipient_name ghép tên; fax giữ khi có. Không tự chuyển city thành province hoặc đoán ward/district.

Không có bất kỳ dữ liệu địa chỉ thì không tạo dòng. Địa chỉ có một phần vẫn được lưu với NULL theo schema migration 033; không tự điền VN. is_default chỉ áp dụng trong đúng loại địa chỉ theo policy. Chạy lại tra mapping địa chỉ, không tạo thêm vì bảng không có unique `(user_id,address_type)`. Hiện có importer.

### 4.4. `roles`

Mode `seed`. Giữ role Webshop admin/user/customer theo role_key; seed có sẵn không bị đổi tên/mô tả. WP options `${prefix}user_roles` chỉ dùng làm đầu vào lập bảng quy đổi role, không copy nguyên role/capability plugin. Role lạ báo `unmapped_role`; không cấp admin tự động. Không trùng role_key.

### 4.5. `user_roles`

Nguồn usermeta `${prefix}capabilities`, parse boolean capability; user_id resolve users, role_id theo role_key seed. Bảng quy đổi role phải có mục riêng cho administrator/editor/author/contributor/subscriber/customer/shop_manager nếu xuất hiện. Chỉ administrator được xét ánh xạ admin theo policy rõ ràng; role bán hàng không mặc định thành admin. Khóa `(user_id,role_id)`; quan hệ giống nhau là existing, giữ role target đã có, không tự revoke. Hiện users importer có gán role, cần đối chiếu đầy đủ bảng quy đổi trước engine mới.

### 4.6. `permissions`

Mode `seed`. Không migrate wp_capabilities trực tiếp thành permission. Giữ permission_key/name/description từ registry Webshop; thiếu permission cần thiết là lỗi cấu hình. Khóa permission_key, không ghi đè seed bằng dữ liệu WP.

### 4.7. `role_permissions`

Mode `seed`. Tạo theo policy RBAC Webshop, resolve role_key/permission_key. Khóa `(role_id,permission_id)`. Không biến quyền plugin WP thành quyền quản trị. Import user không tự mở rộng permission.

### 4.8. `refresh_tokens`

Mode `runtime`, không import. usermeta session_tokens/cookie WP không tương thích JWT Webshop. Không tạo token_hash/token_family_id/expires_at giả; người dùng đăng nhập lại. Token Webshop đang có không bị xóa khi rerun migration.

### 4.9. `media_files`

Nguồn posts `post_type='attachment'` + postmeta. file_name lấy basename `_wp_attached_file`; source_url từ URL attachment được kiểm tra; mime_type từ post_mime_type; alt từ `_wp_attachment_image_alt`; title từ post_title. uploaded_by resolve post_author; source user không tồn tại → NULL có warning, user có nguồn nhưng thiếu mapping → blocked. Timestamps theo quy tắc GMT/local; status/deleted_at theo trạng thái nguồn.

Khóa `(source_system,source_id)` và mapping `attachments`. Cùng tên file/URL không có nghĩa cùng attachment. Thiếu filename/path hợp lệ là lỗi; title/alt thiếu NULL. Hiện có importer; từng trường phải được kiểm kê khi chuyển sang mapping.

### 4.10. `media_metadata`

Một dòng/media_file_id; `_wp_attached_file`, `_wp_attachment_metadata` → storage_path, original_name, extension, size, width, height. storage_disk khai báo mode thực tế. checksum_sha256 chỉ có khi đọc bytes file và tính SHA-256; tuyệt đối không dùng hash đường dẫn hoặc metadata thay checksum file.

Database-only: giữ kích thước biết được từ nguồn, trường chưa biết NULL và báo file chưa kiểm chứng. Copy-file: kiểm tra đường dẫn không traversal, kích thước/checksum, hoàn tất staging trước khi công bố; không ghi đè file khác nội dung. Checksum trùng được phép; media_file_id trùng thì đối soát. Dữ liệu ảnh con trong `sizes` chưa có bảng đích tương ứng: audit, không tự thêm bảng variants. Hiện có importer metadata, batch chưa bảo đảm copy file.

### 4.11. `terms`

Nguồn terms JOIN term_taxonomy; nhận category/post_tag/product_cat/product_tag, loại pa_* sang attribute. term_type theo bảng quy đổi; name/slug từ terms; source_id giữ term_id, source_taxonomy giữ taxonomy. **Identity map dùng `term_taxonomy:term_taxonomy_id`**, không nhầm term_id với term_taxonomy_id.

Hai lượt: tạo tất cả term trước, rồi resolve parent theo `(taxonomy,parent term_id)` về taxonomy ID và ID đích. Root → NULL; parent mất nguồn/chu trình → lỗi. featured_image_id từ thumbnail_id đã xác nhận qua media mapping. Cột description không có trong terms: audit là chưa có đích, không đẩy description vào SEO tùy ý.

Khóa `(term_type,slug)` có thể xung đột giữa category và product_cat dù nguồn khác taxonomy: báo conflict, không tự gộp/đổi slug. Thumbnail thiếu → NULL. Hiện có importer; ảnh và trường không có đích cần kiểm kê riêng.

### 4.12. `term_assignments`

Nguồn term_relationships JOIN term_taxonomy. term_id đích resolve bằng term_taxonomy_id; entity_type/entity_id resolve post hoặc product; sort_order từ term_order; giữ source_object_id/source_taxonomy_id để đối soát. Chỉ import entity nằm trong phạm vi đã chọn.

Khóa `(term_id,entity_type,entity_id)`. Không có quan hệ thì không tạo. Entity hợp lệ chưa map → blocked; quan hệ tới object bị loại phải thống kê excluded có lý do. Duplicate cùng nội dung existing, khác provenance/sort order là conflict. Hiện CMS/products có ghi; phải thống nhất cùng rule.

### 4.13. `posts`

Nguồn posts có post_type post/page. content_type từ post_type, title/slug từ title/name; author_id resolve users; parent_id resolve posts hai lượt; featured_image_id từ `_thumbnail_id`; status/visibility theo transformer WordPress; published_at/created_at/updated_at/deleted_at theo ngày và trạng thái nguồn.

Không chuyển revisions. Title/slug trống chỉ dùng fallback ổn định khai báo theo source ID, có warning; trùng slug khác nguồn là lỗi. Post password khác rỗng phải giữ chính sách hạn chế truy cập; schema không có chỗ giữ password thì chặn hoặc đưa diện chưa hỗ trợ, không tự public. Thiếu author đã xóa → NULL audit; author tồn tại thiếu map → blocked. Hiện có importer.

### 4.14. `contents`

Nguồn posts post/page/product: post_excerpt → excerpt, post_content → body; entity_type là post hoặc product và relation_id là ID đích. Page dùng entity_type post theo entity chứa trong bảng posts. body_format html, language_code lấy cấu hình/ngôn ngữ có bằng chứng. content_hash, word_count, reading_time_seconds tính bằng transformer có version và quy tắc đếm rõ ràng.

Một bản hiện tại đầu tiên: version=1, is_current=true, created_by qua mapping nếu biết; current_marker do DB sinh, không ghi trực tiếp. Không import revision WP. Chạy lại không sinh thêm version nếu không đổi; nội dung khác là conflict theo policy, không tự thêm lịch sử rồi che thay đổi. Body/excerpt rỗng được giữ; không dùng products.description làm bản sao chính. Hiện CMS/products có ghi.

### 4.15. `product_brands`

Nguồn taxonomy thương hiệu được nhận diện và whitelist, ví dụ product_brand; không suy ra thương hiệu từ category hoặc từ mọi chuỗi có chữ brand. name/slug/description lấy terms/term_taxonomy, status active chỉ là default khai báo cho taxonomy không có trạng thái.

Không có nguồn thương hiệu → không tạo dòng, products.brand_id=NULL. Có nguồn thì cần importer riêng và mapping theo taxonomy ID; slug trùng là conflict, không gộp. Hiện chưa nằm trong batch; triển khai/kiểm chứng trước khi nhận là đã migrate brands.

### 4.16. `products`

Nguồn posts product, postmeta, taxonomy product_type/product_visibility, wc_product_meta_lookup chỉ là nguồn kiểm tra chéo với meta chính. title/name, post_name/slug, product_code theo policy ổn định; brand_id qua brands; trạng thái/visibility/is_featured theo taxonomy và trạng thái WP; timestamps theo nguồn.

Tên/slug rỗng fallback `WordPress product <ID>` / `wp-product-<ID>` có warning; không đổi dữ liệu WP. Không dùng SKU biến thể như product_code nếu chưa xác lập identity. product_type không hỗ trợ phải báo rõ, không mặc định mọi loại thành simple. description không ghi nội dung mới; excerpt/body vào contents. Trùng code/slug báo lỗi. Hiện có importer core/meta/body, cần audit thêm loại sản phẩm và cột chưa bao phủ.

#### Điều kiện xử lý collision sản phẩm

Hợp đồng chi tiết: [products-collisions.md](../../mapping-wp/tables/products-collisions.md).

| Trường hợp | Policy |
|---|---|
| Mapping đúng, fingerprint và target đã đối soát khớp | existing, không tạo lại |
| Chưa map nhưng code/slug/SKU mặc định trùng | Tạo bản sao với `wp-product-<WP_ID>` và `wp-product-<WP_ID>-default`; ghi warning và giữ source value |
| Trùng khóa có mapping nguồn khác | Không tự gộp hoặc nhận ownership |
| Code/slug trỏ nhiều target | ambiguous_identity; dừng |
| Mất mapping của lần import cũ | Recovery riêng chỉ khi có bằng chứng provenance và aggregate khớp |
| Đổi database nguồn | Không tự dùng lại identity cũ; cần xác minh continuity |
| Source hoặc target đã đổi | Conflict; không ghi đè |

Đây là nguyên tắc xử lý: lỗi khóa của một dòng được giải quyết bằng identity bản sao ổn định theo WP ID, không dừng toàn bộ batch; thiếu trường dùng default đã khai báo và ghi warning. Nếu fallback vẫn không hợp lệ/trùng, deferred riêng dòng và tiếp tục batch. Chỉ dừng module khi lỗi transaction/schema hoặc quan hệ bắt buộc không thể cô lập an toàn. Preflight chỉ báo kế hoạch, confirm mới ghi; không sửa WordPress để hợp code.

### 4.17. `product_variants`

Nguồn posts product_variation và meta; product_id resolve post_parent. Sản phẩm simple tạo đúng một variant mặc định với identity nguồn riêng, không dùng cùng namespace với variation thật. sku từ `_sku`; thiếu dùng fallback ổn định có namespace/source ID, audit và kiểm tra collision. variant_name theo title hoặc bộ thuộc tính có quy tắc.

Giá `_price`, `_regular_price`, `_sale_price`, ngày sale và currency từ option tiền tệ; không suy giá thiếu thành 0 trừ khi giá nguồn thật là 0. Currency thiếu/giá sai → lỗi; decimal chính xác. cost_price không có nguồn tin cậy → NULL. is_default theo default attributes có kiểm chứng, không lấy dòng đầu tùy ý. Variation mất parent → excluded có danh sách, không tạo product giả. Mapping hiện dùng namespace `product_variations`; giữ tương thích. Hiện có importer, toàn bộ quy tắc giá/default cần đối chiếu riêng.

### 4.18. `product_attributes`

Nguồn woocommerce_attribute_taxonomies cho global; `_product_attributes` cho local. Global code canonical từ attribute_name, name từ label, input_type/sort_by/is_public theo trường nguồn và whitelist. Local có scope_product_id là product đích, code ổn định có namespace product tránh unique code toàn cục.

Khóa nguồn global attribute_id; local `(product source ID,attribute key)`. Tên giống nhau không đủ gộp. Thiếu label có thể fallback code có warning; input type/sort lạ là lỗi/unsupported có audit. Hiện attributes importer có hỗ trợ, cần đưa contract vào mapping.

### 4.19. `product_attribute_values`

Global: terms JOIN term_taxonomy pa_*; attribute_id resolve global definition, name/slug từ term; description từ taxonomy, sort_order từ termmeta đã xác nhận. Local: tách giá trị theo định dạng WooCommerce, giới hạn trong scoped attribute.

Khóa `(attribute_id,slug)`; không gộp giá trị cùng tên khác attribute. Nếu normalized slug va chạm nhưng nhãn khác thì conflict. Không có giá trị không tạo value rỗng để biểu diễn any. Hiện có importer.

### 4.20. `product_attribute_assignments`

Nguồn `_product_attributes`: product_id, attribute_id qua mapping; position → sort_order, is_visible/is_variation parse boolean; một assignment/product/attribute. Không khai báo attribute thì không tự gán chỉ vì có stale key trên variation. Duplicate cùng nghĩa existing; định nghĩa khác flag/order là conflict. Hiện có importer.

### 4.21. `product_attribute_value_assignments`

Nguồn term_relationships cho global và value list cho local, giới hạn bởi `_product_attributes`. Resolve assignment và value đúng attribute. sort_order giữ thứ tự có bằng chứng; `_default_attributes` → is_default. default_marker do DB sinh.

Khóa `(assignment,value)`; tối đa một default/assignment. Default không thuộc allowed values là lỗi cần giải thích, không tự mở rộng allowed list. Nguồn rỗng không tạo value giả; exact/any xử lý ở variant selection. Hiện có importer.

### 4.22. `product_variant_attribute_values`

Nguồn postmeta attribute_pa_* và legacy attribute_*; resolve variant, attribute, value theo khai báo trên parent. selection_mode exact cần value thuộc đúng attribute/allowed list; any có value NULL. Key thiếu chỉ được hiểu theo policy any có warning và ngữ cảnh parent, không mặc định tùy ý.

Ưu tiên key canonical nếu legacy/canonical đồng nghĩa; khác nhau phải conflict. Stale key không được parent khai báo → excluded warning kèm fingerprint, không áp dụng. Legacy label chỉ map khi duy nhất trong phạm vi đúng; không đoán ngoài allowed values. Khóa `(variant,attribute)`, kiểm tra FK ownership. Hiện có importer.

### 4.23. `product_meta`

Một dòng/owner; **chỉ một trong product_id và product_variant_id khác NULL**. Không tạo bảng metadata biến thể mới.

| Trường đích | Nguồn/quy tắc |
|---|---|
| tax_status, tax_class | `_tax_status`, `_tax_class` |
| weight, length, width, height | Meta `_weight`, `_length`, `_width`, `_height`; số 0 khác thiếu |
| weight_unit, dimension_unit | Options WooCommerce, giữ đơn vị, không đổi ngầm |
| upsell_product_ids, crosssell_product_ids | Parse `_upsell_ids`, `_crosssell_ids` rồi resolve từng product ID |
| category_ids, tag_ids | Danh sách ID terms đích qua term_taxonomy mapping |
| feature_image_id, image_library | `_thumbnail_id`, `_product_image_gallery` qua media mapping |
| legacy_average_rating, legacy_review_count | `_wc_average_rating`, `_wc_review_count`; không tạo review giả |
| extra_data | Chỉ key được whitelist và có kiểu, không dump mọi postmeta/secret |
| source_* | Provenance owner nguồn, không dùng làm ID quan hệ đích |

Owner cha không có metadata vẫn có thể tạo dòng với NULL/default có định nghĩa. Variant có override riêng dùng cùng bảng; thiếu override kế thừa khi đọc, không nhân bản toàn bộ cha. Giá trị NULL kế thừa phải được định nghĩa theo từng trường; 0 không phải thiếu. JSON ID phải đối soát với các bảng quan hệ, không lệch category/tag/images. Hiện importer cha có, metadata variant chưa bao phủ đầy đủ; phải hoàn tất trước báo complete phạm vi này.

### 4.24. `product_images`

Nguồn ảnh đại diện/gallery của cha và ảnh override variant; resolve product/variant/media, sort_order theo vị trí có quy tắc. Không có ảnh không tạo dòng. Cùng media trên cùng owner giữ một liên kết; không dùng unique hiện tại để bảo đảm chống trùng khi product_variant_id=NULL vì SQL cho phép nhiều NULL. Engine phải kiểm tra owner bằng so sánh NULL-safe và mapping khóa ghép trong transaction. Đồng bộ ý nghĩa với product_meta.image_library. Hiện có ghi ảnh cha, cần kiểm chứng ảnh variant.

### 4.25. `comments`

Nguồn comments: comment_post_ID resolve post hoặc product; comment_author/email/url/IP/agent → cột tác giả; user_id → author_id nullable; comment_content → content; comment_type/status qua bảng quy đổi; timestamps từ comment_date_gmt/local. Guest giữ author snapshot, không tạo user.

order_note đi order_notes, không lặp sang comments. Review sản phẩm vào comments với type review. parent_id xử lý hai lượt, kiểm tra cùng entity và không chu trình. IP parse sang binary; lỗi có policy NULL + warning cho trường tùy chọn. Khóa `(source_system,source_id)`. Nội dung thiếu bắt buộc báo lỗi/loại có lý do, không tự bịa. **Chưa có importer comments chung trong batch**, cần triển khai.

### 4.26. `comment_metadata`

Nguồn commentmeta của comment/review đã map; comment_id resolve comments; meta_key/meta_value giữ theo whitelist, value_type phản ánh kiểu đã parse (rating, verified, v.v.). Không lấy metadata order note vào đây. Đa dòng cùng key khác giá trị xung đột với unique `(comment_id,meta_key)`: dừng để có policy array/schema phù hợp, không chọn dòng cuối. Không có meta thì không tạo. **Chưa có importer chung**, làm cùng comments.

### 4.27. `orders`

Nguồn legacy posts shop_order + postmeta; không suy dữ liệu HPOS từ legacy nếu HPOS đang là nguồn chính. order_number theo key số đơn được hỗ trợ, fallback ID có namespace; user_id từ `_customer_user`; guest hoặc user đã xóa giữ NULL và snapshot billing, không tạo customer guest.

currency_code/_order_currency, prices_include_tax/_prices_include_tax, total/_order_total, tax/shipping/discount và subtotal/fee/refunded theo transformer đối soát header–items. post_excerpt → customer_note; ngày đặt/thanh toán/hoàn tất từ các trường nguồn tương ứng. order_status có bảng quy đổi tường minh, payment_status chỉ theo bằng chứng, không suy paid từ mọi đơn completed.

Khóa source ID qua map và unique order_number. Thiếu currency/tổng bắt buộc, status chưa hỗ trợ, lệch tổng ngoài tolerance theo tiền tệ → lỗi. Không tự tạo products/users để hết lỗi mapping. Hiện có aggregate importer; mở rộng field contract và xác định HPOS riêng.

### 4.28. `order_items`

Nguồn woocommerce_order_items loại line_item + order_itemmeta. order_id qua mapping; `_product_id`/`_variation_id` resolve catalog. order_item_name là product_name snapshot; sku/selected_attributes giữ lịch sử có bằng chứng, không lấy catalog hiện tại ghi đè snapshot. `_qty`, `_line_subtotal`, `_line_total`, `_line_tax`, `_line_subtotal_tax`, `_line_tax_data` → lượng/tiền/tax JSON; unit_price chỉ suy từ phép chia được định nghĩa chính xác.

Khóa WP order_item_id. Product đã xóa có thể NULL kèm snapshot/audit; product còn nguồn thiếu mapping thì blocked. Quantity phải >0; line refund không đưa vào dòng bán hàng. Trường plugin đưa extra_data theo whitelist. Hiện có trong orders aggregate.

### 4.29. `order_addresses`

Nguồn postmeta `_billing_*`, `_shipping_*`, một snapshot/loại/order. Map đầy đủ các cột tên, công ty, email, phone, address1/2, ward/district/city/province/country/postal theo nguồn được chứng minh. Không lấy địa chỉ hiện tại của user để lấp lịch sử. Khóa `(WP order ID,type)` và `(target order_id,type)`; thiếu phần nào NULL, cả block trống thì không tạo; không default VN. Hiện có trong aggregate.

### 4.30. `order_adjustments`

Nguồn order_items fee và metadata line_total/line_tax/tax_data; adjustment_type=fee hoặc loại whitelist, name giữ tên nguồn. Không cộng tax/shipping hai lần vì có bảng/cột riêng. Khóa source order_item_id + namespace fee. amount=0 hợp lệ, thiếu dữ liệu tiền bắt buộc thì lỗi. Hiện có trong aggregate; loại adjustment khác chỉ nhận khi có transformer.

### 4.31. `order_coupons`

Nguồn order_items coupon: order_item_name → coupon_code; discount_amount/discount_amount_tax theo itemmeta. Đây là snapshot đã dùng, không cần tạo coupon definition. Khóa source order_item_id, không gộp chỉ theo coupon_code vì đơn có thể có nhiều dòng nguồn. Code thiếu là lỗi; giá trị discount theo nguồn, không tính lại theo rule coupon hiện tại. Hiện có trong aggregate.

### 4.32. `order_notes`

Nguồn comments loại order_note thuộc đơn; content/name/date từ comments, author_id từ user_id qua mapping, visibility từ commentmeta is_customer_note. Guest/system author giữ tên + author_id=NULL. Khóa comment_ID trong namespace order_notes; không nhân đôi vào comments. Thiếu order mapping blocked; ngày/nội dung bắt buộc lỗi; không default note công khai khi thiếu visibility. Hiện có trong aggregate.

### 4.33. `payments`

Nguồn `_payment_method`, `_payment_method_title`, `_transaction_id`, `_date_paid` và meta thanh toán được hỗ trợ của đơn. order_id resolve; currency lấy snapshot order; amount chỉ ghi khi có căn cứ, thiếu → NULL thay vì khẳng định đã thu đủ tổng đơn. status unknown nếu thiếu bằng chứng. Khóa payment event nguồn hoặc synthetic key có version `(order source ID,event kind)` cho legacy không có event table.

Transaction ID giống nhau ở hai bản ghi không đủ tự gộp vì index không unique và có thể rỗng. Không gọi gateway/thu tiền khi import. Không dựng nhiều giao dịch từ một `_transaction_id`. Hiện có trong aggregate, cần kiểm chứng mức chi tiết gateway riêng.

### 4.34. `shipments`

Nguồn order_items shipping: method_id/instance_id, tên dòng, cost/tax/data; order_id resolve. carrier/tracking/shipped_at/delivered_at chỉ đọc key plugin được xác nhận. Không có bằng chứng vận chuyển → status unknown, không biến phương thức giao hàng thành sự kiện đã giao.

Khóa order_item_id namespace shipping; một dòng phương thức không chứng minh nhiều kiện. Trống tracking → NULL. Có tracking plugin nhưng không hỗ trợ phải audit, không đánh complete vận đơn. Hiện có shipping snapshot trong aggregate.

### 4.35. `refunds`

Nguồn posts shop_order_refund + metadata `_refund_amount`, reason, refunded_by, transaction; post_parent resolve order. amount chuẩn hóa dấu theo quy tắc refund, lưu không âm; currency từ order, created_by nullable qua users. payment_id chỉ gắn nếu xác định đúng payment, không chọn payment đầu tiên. status recorded cho lịch sử, không gọi hoàn tiền gateway.

Khóa refund source ID. Thiếu parent/amount bắt buộc → lỗi. Không suy refund chỉ từ trạng thái refunded khi không có dữ liệu refund thực. Hiện có trong aggregate.

### 4.36. `refund_items`

Nguồn order_items của refund và metadata `_refunded_item_id`; resolve refund + dòng gốc theo item_type (order_item/shipment/adjustment). amount/tax/quantity chuẩn hóa dấu và lưu phân bổ, tax_breakdown theo nguồn; không ép quantity âm vào order_items.

Khóa refund order_item_id. Dòng gốc đã mất chỉ cho nullable khi vẫn bảo toàn item_name/amount và có warning; tồn tại nhưng thiếu mapping thì blocked. Đối soát tổng phân bổ và refund header, phần không phân bổ phải báo riêng, không tự tạo dòng giả. Hiện có trong aggregate.

### 4.37. `content_seo`

Nguồn postmeta, termmeta, options cho ngữ cảnh; Rank Math/Yoast theo namespace đã nhận diện. Resolve entity post/product/term; language_code có quy tắc. Map meta_title/description, keywords, canonical, robots/advanced_robots, OpenGraph, Twitter và schema_data bằng transformer riêng từng plugin; ảnh resolve media hoặc giữ URL khi chỉ có URL.

Giữ source_metadata đã whitelist để đối soát dữ liệu chưa chuyển, không copy bí mật. Template SEO chưa render phải được bảo toàn/đánh dấu, không xuất chuỗi template sai thành title cuối. Hai plugin cùng có dữ liệu khác nhau thì conflict hoặc precedence đã duyệt, không ưu tiên ngầm. Khóa entity/language và provenance; không có SEO thì không tạo dòng rỗng chỉ để đủ count. Hiện có importer, cần báo coverage từng key; redirects không có bảng đích trong schema này.

### 4.38. `settings`

Nguồn options theo allowlist; option_name → key Webshop đã đặt tên, option_value → JSON data có kiểu, một dòng/key. Danh mục dự kiến: blogname/blogdescription, locale/timezone/date/time format, trang chủ/trang bài viết qua posts mapping, WooCommerce currency/unit và địa chỉ cửa hàng. Không copy siteurl/home thành domain runtime nếu khác môi trường; chỉ ghi sau đối chiếu cấu hình đích.

Không import active_plugins, cron, rewrite_rules, transients, cache, session, API/SMTP keys, serialized plugin state. Chỉ parse PHP serialized với allowlist; không copy nguyên options. Key `site.type`, version/install marker và cấu hình triển khai do Webshop sở hữu, nguồn không được ghi đè. Key đã có khác giá trị → conflict/report để chọn policy; không lấy WP đè production. **Chưa có importer settings trong batch**, cần triển khai riêng.

### 4.39. `migration_sources`

Mode generated. source_system/database_name/table_prefix/source_identity lấy cấu hình nguồn đã kiểm tra, không từ row WP. Không chứa password/connection URL có secret. Khóa `(source_system,source_identity)`, dùng lại nguồn đã đăng ký. Giữ tương thích identity hiện tại; đổi host/database/prefix phải báo trước vì có thể là nguồn khác, không tự nối mapping cũ.

### 4.40. `migration_runs`

Mode generated. UUID run, source_id, module, dry_run, status, bộ đếm và thời gian thực thi do orchestrator tạo. Không lấy run từ WP. Mỗi lần thực thi có run riêng, đối soát số đã commit thay vì chỉ số đã thử.

Preflight mặc định không ghi target, nên báo cáo lưu file; không tạo run DB khi cam kết zero writes. Confirm có run bền vững để ghi failed sau rollback nghiệp vụ. Cần thống nhất code hiện có với cơ chế này, không suy run đã lưu chỉ vì report có run_id.

### 4.41. `migration_entity_maps`

Mode generated cùng transaction entity. source_system là identity nguồn; source_entity_type là namespace rõ ràng; source_entity_id dạng string; target_entity_type và target_entity_id trỏ row thật; source_fingerprint từ snapshot gốc và run_id liên kết báo cáo.

Giữ namespace hiện có: users, attachments, posts, products, product_variations, term_taxonomy và các namespace phụ đã dùng; kiểm kê registry trước refactor, không tự đổi khóa cũ. Khóa unique nguồn không có target type, nên hai đối tượng khác phải có namespace khác. Bảng liên kết không có id đơn dùng compound key/đối soát trực tiếp, không bịa target_entity_id. Dangling target hoặc fingerprint lệch → lỗi. Phiên bản rule/checksum chưa có cột riêng: đề xuất migration bổ sung provenance sau khi duyệt, không nhét tùy tiện vào hash nguồn.

### 4.42. `migration_checkpoints`

Mode generated. run_id/module/cursor_value/processed_count/committed_at phải phản ánh transaction đã commit. Module atomic cả khối thì chỉ checkpoint sau commit; không ghi cursor cho hàng mới validate. Resume kiểm tra source identity, snapshot và version mapping tương thích; không bỏ qua entity bằng cursor nếu dữ liệu nguồn thay đổi. Không có nguồn WP tương ứng.

### 4.43. `migration_error_logs`

Mode generated. Ghi run/module/source_entity_id/error_code/message/retryable từ validation/import. Không import log plugin WP vào đây. Confirm thất bại cần lưu lỗi ngoài transaction nghiệp vụ đã rollback; preflight chỉ log file theo zero-writes. Message có giới hạn 1000 ký tự, che secret; lỗi trùng không được biến thành success. Chưa đủ chỗ cho chi tiết thì lưu report file có run_id, không cắt mất mã lỗi.

### 4.44. `migration_meta_audits`

Mode generated. Đếm theo source_system/source_table/meta_key; mỗi key có disposition mapped/excluded/unsupported/preserved theo enum thực tế sẽ chuẩn hóa. Ghi target_table, transform_rule và lý do. Key dùng bởi nhiều bảng cần biểu diễn quan hệ trong report hoặc rule registry, không ghi một target tùy ý rồi quên các đích khác.

Khóa `(source_system,source_table,meta_key)`; rerun cập nhật kết quả thống kê theo snapshot và contract, không cộng dồn số đếm nguồn. Không lưu nguyên password/token hoặc nội dung meta nhạy cảm trong reason. Preflight chỉ xuất report, confirm mới lưu audit. Cần audit đủ postmeta/usermeta/termmeta/commentmeta, không chỉ key đã biết.

### Bảng hệ thống `_sqlx_migrations`

SQLx tự quản; không map từ WordPress, không sửa checksum/success để lách lỗi import. Trước import kiểm tra schema đã apply đủ migrations theo profile, không dirty và đúng ràng buộc mới (đặc biệt email non-unique). Schema mismatch dừng trước ghi dữ liệu.

## 5. Phạm vi WordPress chưa có đích hoặc chủ động loại

| Nguồn | Phương án |
|---|---|
| pa_* | Sang nhóm attribute, không đưa terms chung |
| shop_coupon | Chưa có bảng coupon definition trong schema 44 bảng; chỉ lịch sử sử dụng vào order_coupons |
| Stock/meta quản lý kho | Để giai đoạn inventory theo yêu cầu trước đó; không tự tạo inventory table |
| wc_orders và bảng HPOS nếu xuất hiện | Adapter nguồn riêng, xác định authoritative storage, không import song song với legacy gây trùng |
| woocommerce_sessions, persistent cart, session_tokens | Loại; xây session/cart mới ở runtime |
| actionscheduler_*, tm_*, cron, cache/transient | Loại tác vụ và trạng thái vận hành cũ, ghi số lượng/lý do |
| wc_* lookup/statistics | Chỉ kiểm tra chéo; không dùng cache lookup để thay lịch sử gốc khi bất nhất |
| rank_math_redirections và cache/log SEO | Chưa có bảng redirect đích; unsupported, không báo đã chuyển redirects |
| wc_tax_rate*/shipping_zone* | Chưa có bảng cấu hình tương ứng; lịch sử thuế/phí trong order vẫn giữ snapshot |
| payment_tokens/API keys/download permissions | Không copy secret/token; dữ liệu nghiệp vụ chưa hỗ trợ ghi rõ |
| blocks, ux_template, featured_item, nav_menu_item và post_type plugin | Kiểm kê từng loại; chưa có adapter/rendering thì excluded/unsupported, không chuyển thành bài public |
| revisions | Không import theo quyết định đã chốt |
| terms.description | Chưa có cột đích terms; bảo toàn nguồn, audit không map, không giả vờ đã chuyển |
| Bảng/plugin khác trong 59 bảng nguồn | Mỗi bảng có disposition và số dòng; bảng không trong registry là unsupported, không im lặng bỏ qua |

## 6. Điều phối và mapping phụ thuộc

Thứ tự nghiệp vụ dự kiến:

1. Kiểm tra schema/profile, inventory nguồn, registry mapping và ràng buộc.
2. Resolve seed roles/permissions; users → profiles/addresses/user_roles.
3. Media files → media metadata. Avatar profile có thể backfill sau media nếu có nguồn ảnh.
4. Terms hai lượt; brands nếu adapter được triển khai.
5. Posts hai lượt → contents post → term assignments post.
6. Products core trước, variants/default variants; backfill quan hệ sản phẩm sau khi có toàn bộ ID cần thiết.
7. Attributes → values → assignments → allowed/default values → variant selections.
8. Product meta/contents/images/term assignments; quan hệ upsell/cross-sell hai lượt, metadata variant dùng cùng product_meta.
9. Orders header → items/addresses/adjustments/coupons/notes/payments/shipments → refunds/refund_items trong transaction aggregate.
10. Comments hai lượt → comment_metadata; SEO; settings sau khi đã resolve page/media references.
11. Đối soát số dòng, quan hệ, tổng tiền và disposition; công bố kết quả cùng phiên bản mapping.

Đây là thứ tự mục tiêu khi tách engine, khác một số bước đang gộp trong importer hiện tại. Không đổi thứ tự code trước khi giải quyết transaction/fingerprint tương thích.

Preflight phải phân biệt `ready`, `pending_prerequisite`, `invalid`, `excluded`, `unsupported`. Có thể lập kế hoạch khóa nguồn trong bộ nhớ để kiểm tra quan hệ nội bộ, nhưng ID dự kiến không được lưu như ID thật. `pending_prerequisite` không phải validation passed và không phải lỗi dữ liệu nguồn. Confirm tạo row thật + mapping thật theo thứ tự; module sau resolve mapping đã commit. Không tạo mapping giả để làm preflight xanh.

## 7. Các giai đoạn triển khai sau khi duyệt

1. **Kiểm kê chính xác cột**: xuất schema hiện hành từ migration/DB; hợp đồng đầy đủ 44 bảng, kể cả generated columns và defaults. Mỗi source table/key/post_type có disposition. Chưa cần sửa schema để chứa file mapping.
2. **Registry và validator**: version/checksum, parser có kiểu, kiểm tra column coverage và dependency graph. Mọi cột chưa khai báo đều làm check fail; source key mới vào report unsupported.
3. **Engine nền**: typed decode, NULL/empty policy, collation-aware duplicate check, resolve IDs, transaction và report. Tái sử dụng transformer đúng nghiệp vụ, không viết lại tất cả bằng biểu thức TOML.
4. **Chuyển importer từng nhóm**: users/RBAC → media/terms → CMS → catalog/attributes → orders → SEO. Đối chiếu hành vi trước/sau và mapping cũ. Không chuyển cả hệ thống một lần mà thiếu parity test.
5. **Hoàn tất phần thiếu**: brands, comments/comment_metadata, settings, product_meta variant và field coverage chưa đủ; source chưa có đích giữ unsupported. Không bật module chưa hoàn tất trong all.
6. **CLI và log**: lệnh kiểm tra/hiển thị mapping dự kiến, report theo bảng/cột, lỗi nguồn và dependency riêng biệt; mọi lệnh mới ghi rõ chưa tồn tại cho đến khi code xong. Không đổi preflight thành ghi DB ngầm.
7. **Phát hành**: build CLI/server/bootstrap phù hợp, chạy test bản archive phát hành trong môi trường tạm, rồi mới phát hành update production. Gói release phải chứa đúng mapping hoặc nhúng mapping có checksum, tránh đọc config khác version binary.

## 8. Tiêu chí nghiệm thu

- Đủ **44/44 bảng ứng dụng** có contract và `_sqlx_migrations` có disposition hệ thống; không dùng vài module đại diện để kết luận hoàn tất.
- Mọi cột schema sau ALTER có xử lý rõ, không mặc định bỏ qua; phân biệt schema default với ý nghĩa nguồn.
- Test trùng email được phép; trùng username theo collation bị chặn; không nhận nhầm admin cài đặt.
- Test NULL/rỗng/0/false, zero date, GMT/local, decimal precision và dữ liệu serialized lỗi.
- Test term_id khác term_taxonomy_id, parent nhiều tầng, parent mất và chu trình; category/tag đúng taxonomy.
- Test attributes global/local, legacy/canonical key, exact/any/default và selection ngoài allowed values.
- Test simple variant, variant override metadata, ảnh và quan hệ sản phẩm hai lượt.
- Test guest order, deleted catalog/user references, tổng tiền/thuế/refund, không gọi gateway.
- Test rerun cùng nguồn không tăng row/link/version; source thay đổi báo conflict; không có dangling mapping sau rollback.
- Test preflight không đổi DB; confirm thất bại giữ module đã commit, rollback nguyên aggregate lỗi và có log rõ.
- Test nâng cấp database có mapping cũ: không đổi source identity/namespace/checksum lịch sử ngầm.
- Kiểm tra số liệu trên dump hiện có và database thử nghiệm riêng; không dùng production làm môi trường test engine.

## 9. Kết quả của bước lập kế hoạch

Tài liệu này bao phủ cách xử lý từng bảng hiện hành, gồm bảng nhập WP, seed, runtime và audit. Bước tiếp theo là viết hợp đồng cột chi tiết có thể kiểm tra bằng máy rồi mới triển khai engine/importer theo từng nhóm. **Chưa có engine khai báo mới được triển khai chỉ bởi việc tạo tài liệu này.**

## 10. Theo dõi triển khai

13/12/2026: đã thêm registry inventory 44 bảng/482 cột và chính sách nhúng trong CLI, kiểm tra target/mapping, phân loại pending prerequisite, chẩn đoán identity nguồn, cùng đối soát ownership profile/address của users. Chưa hoàn tất field engine hoặc hợp đồng source-to-column cho toàn bộ bảng. Xem phạm vi chính xác và lệnh kiểm tra tại [implementation.md](implementation.md).
