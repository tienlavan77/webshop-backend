# Schema và kế hoạch chuyển đổi SEO WordPress

## 1. Mục tiêu

WordPress không có bảng content_seo chuẩn. SEO thường nằm trong bảng shop_postmeta dưới dạng nhiều dòng post_id, meta_key, meta_value.

Webshop gom các key SEO đã hỗ trợ thành một dòng content_seo cho mỗi entity và ngôn ngữ.

Entity được hỗ trợ:

- post: posts.id
- product: products.id
- term: terms.id

Redirect, sitemap và schema template là module riêng, không đưa vào content_seo.

## 2. Schema content_seo

Một entity và một ngôn ngữ chỉ có một dòng SEO.

| Trường | Kiểu | Ý nghĩa |
|---|---|---|
| id | BIGINT UNSIGNED | ID bản ghi |
| entity_type | VARCHAR(40) | post, product hoặc term |
| relation_id | BIGINT UNSIGNED | ID entity Webshop |
| language_code | VARCHAR(10) | Mặc định vi |
| meta_title | TEXT NULL | Tiêu đề SEO |
| meta_description | TEXT NULL | Mô tả SEO |
| focus_keywords | JSON NULL | Danh sách từ khóa |
| canonical_url | TEXT NULL | URL canonical |
| robots | JSON NULL | Directive index/follow/noindex/nofollow |
| advanced_robots | JSON NULL | Quy tắc snippet/image/video |
| og_title | TEXT NULL | Open Graph title |
| og_description | TEXT NULL | Open Graph description |
| og_image_id | BIGINT UNSIGNED NULL | FK media_files.id |
| og_image_url | TEXT NULL | URL ảnh ngoài |
| twitter_card | VARCHAR(30) NULL | Loại Twitter card |
| twitter_title | TEXT NULL | Twitter title |
| twitter_description | TEXT NULL | Twitter description |
| twitter_image_id | BIGINT UNSIGNED NULL | FK media_files.id |
| twitter_image_url | TEXT NULL | URL ảnh ngoài |
| schema_data | JSON NULL | Cấu hình schema theo key nguồn đã parse, chưa render template |
| source_metadata | JSON NULL | Toàn bộ key/value SEO nguồn của entity để đối soát/plugin chưa hỗ trợ |
| source_system | VARCHAR(100) NULL | Identity nguồn của pipeline, không dùng chung chuỗi wordpress |
| source_entity_id | VARCHAR(191) NULL | ID nguồn |
| created_at, updated_at | TIMESTAMP(6) | Thời gian |

Schema SQL:

    CREATE TABLE content_seo (
        id BIGINT UNSIGNED NOT NULL AUTO_INCREMENT,
        entity_type VARCHAR(40) NOT NULL,
        relation_id BIGINT UNSIGNED NOT NULL,
        language_code VARCHAR(10) NOT NULL DEFAULT 'vi',
        meta_title TEXT NULL,
        meta_description TEXT NULL,
        focus_keywords JSON NULL,
        canonical_url TEXT NULL,
        robots JSON NULL,
        advanced_robots JSON NULL,
        og_title TEXT NULL,
        og_description TEXT NULL,
        og_image_id BIGINT UNSIGNED NULL,
        og_image_url TEXT NULL,
        twitter_card VARCHAR(30) NULL,
        twitter_title TEXT NULL,
        twitter_description TEXT NULL,
        twitter_image_id BIGINT UNSIGNED NULL,
        twitter_image_url TEXT NULL,
        schema_data JSON NULL,
        source_metadata JSON NULL,
        source_system VARCHAR(100) NULL,
        source_entity_id VARCHAR(191) NULL,
        created_at TIMESTAMP(6) NOT NULL DEFAULT CURRENT_TIMESTAMP(6),
        updated_at TIMESTAMP(6) NOT NULL DEFAULT CURRENT_TIMESTAMP(6)
            ON UPDATE CURRENT_TIMESTAMP(6),
        PRIMARY KEY (id),
        UNIQUE KEY uq_content_seo_entity_language
            (entity_type, relation_id, language_code),
        UNIQUE KEY uq_content_seo_source
            (source_system, entity_type, source_entity_id),
        KEY idx_content_seo_entity (entity_type, relation_id),
        KEY idx_content_seo_og_image (og_image_id),
        KEY idx_content_seo_twitter_image (twitter_image_id),
        CONSTRAINT fk_content_seo_og_image
            FOREIGN KEY (og_image_id) REFERENCES media_files(id) ON DELETE SET NULL,
        CONSTRAINT fk_content_seo_twitter_image
            FOREIGN KEY (twitter_image_id) REFERENCES media_files(id) ON DELETE SET NULL,
        CONSTRAINT chk_content_seo_entity_type
            CHECK (entity_type IN ('post', 'product', 'term'))
    ) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_unicode_ci;

relation_id là quan hệ đa hình. Service và importer phải xác minh entity tồn tại theo entity_type.

## 3. Mapping từ postmeta

| WordPress key | content_seo |
|---|---|
| rank_math_title | meta_title |
| rank_math_description | meta_description |
| rank_math_focus_keyword | focus_keywords |
| rank_math_canonical_url | canonical_url |
| rank_math_robots | robots |
| rank_math_advanced_robots | advanced_robots |
| rank_math_facebook_title | og_title |
| rank_math_facebook_description | og_description |
| rank_math_facebook_image_id | attachment mapping → og_image_id |
| rank_math_facebook_image | og_image_url |
| rank_math_twitter_card_type | twitter_card |
| rank_math_twitter_title | twitter_title |
| rank_math_twitter_description | twitter_description |
| rank_math_twitter_image_id | attachment mapping → twitter_image_id |
| rank_math_twitter_image | twitter_image_url |
| rank_math_schema_* | JSON đã validate → schema_data |

Plugin khác phải có registry mapping riêng. Key chưa hỗ trợ phải ghi audit, không tự bỏ.

## 4. Chuẩn hóa

- focus_keyword: tách dấu phẩy/newline, trim, bỏ rỗng và duplicate, ghi JSON array.
- robots và advanced_robots: chỉ ghi JSON sau khi parse và validate.
- URL: kiểm tra scheme và độ dài; URL lỗi phải báo lỗi hoặc skipped.
- Image ID: resolve attachment WordPress sang media_files.id; không ghi ID nguồn vào FK.
- schema_data: JSON decode và giới hạn kích thước.
- Template như %title% giữ nguyên hoặc xử lý theo policy đã duyệt.
- NULL nghĩa là chưa cấu hình; không tự gán index/follow.

## 5. Code chuyển đổi

Tích hợp vào src/modules/migration:

- source: đọc postmeta ở chế độ read-only theo batch.
- extractor: gom các dòng theo post_id.
- transformer: chuẩn hóa SEO title, URL, keyword, robots và JSON-LD.
- mapping: resolve post/product/term và media attachment.
- importer: ghi một dòng content_seo cho entity/ngôn ngữ.
- validator: kiểm tra plugin, entity, JSON, URL, duplicate và conflict.
- report: ghi inserted, existing, skipped, conflicts, errors và audit.

Không insert từng meta_key thành nhiều dòng. Mỗi entity phải được gom thành một ContentSeoInput trước khi ghi.

## 6. Trình tự an toàn

1. Phát hiện plugin SEO và kiểm tra bảng postmeta.
2. Đọc toàn bộ key được hỗ trợ theo batch.
3. Preflight mapping entity và media.
4. Gom key thành một input duy nhất cho từng entity.
5. Validate JSON, URL, directive và duplicate key.
6. Mở transaction đích.
7. Resolve entity/media rồi insert content_seo.
8. Ghi migration mapping và audit key.
9. Reconcile rồi commit; lỗi thì rollback.

Nếu cùng post_id/meta_key có nhiều dòng, áp dụng rule đã duyệt hoặc báo conflict, không lấy ngẫu nhiên.

## 7. Idempotency và đối soát

- Fingerprint không đổi: existing.
- Fingerprint thay đổi: conflict, không tự ghi đè.
- Không tạo hai dòng cùng entity_type, relation_id, language_code.
- Ảnh thiếu mapping, JSON lỗi hoặc URL lỗi phải có source ID và lý do trong report.
- Đối soát: source SEO entities = inserted + existing + explicitly skipped.

## 8. Migration và CLI

Tạo riêng:

- timestamp_create_content_seo.up.sql
- timestamp_create_content_seo.down.sql

Migration chỉ tạo schema; importer chuyển dữ liệu.

Lệnh dự kiến:

    webshop wp --module seo --database=in_test --user=tinsinhphucer --prefix=shop_

Sau preflight đạt:

    webshop wp --module seo --database=in_test --user=tinsinhphucer --prefix=shop_ --confirm

Không ghi password hoặc nội dung nhạy cảm vào log.


## 9. Kết quả rà soát và triển khai hiện tại

Importer cũ ghi từng Rank Math key vào `seo_metadata` và resolve post sang
`contents` không còn phù hợp. Đã thay bằng importer `content_seo` một dòng mỗi
post/product/term/ngôn ngữ, cả preflight và confirm đi cùng luồng xử lý.

Schema mới: `20261215003800_create_content_seo.up.sql` và `.down.sql`.
Không thay checksum migration đã chạy, không tạo lại bảng `seo_metadata` cũ.
Down xóa bảng content_seo; cần xuất dữ liệu trước nếu rollback môi trường thật.

### 9.1. Phạm vi và đối soát nguồn

- Đọc `postmeta` cho post/page/product; attachment, revision, variation, đơn hàng
  và entity không tồn tại được đếm skipped riêng, không nhận mapping SEO sai loại.
- Đọc `termmeta` cho category, post_tag, product_cat, product_tag; resolve theo
  `term_taxonomy_id` và namespace nguồn, không dùng term_id làm FK trực tiếp.
- Snapshot repeatable-read giữ nhất quán loại entity, metadata và attachment.
- Metadata duplicate cùng key khác value phải fail có entity ID và tên key.
- Giữ toàn bộ SEO metadata của entity hợp lệ vào `source_metadata`, kể cả key
  phân tích nội bộ/plugin chưa normalize. Những key này có audit disposition=review;
  không báo đã triển khai chức năng plugin chỉ vì đã giữ raw metadata.
- Entity ngoài phạm vi có audit source ID/type/fingerprint khi confirm; raw dữ
  liệu vẫn ở WP nguồn. Không chép raw metadata ngoài phạm vi sang entity khác.
- Report không in hàng trăm exclusions: `excluded_by_reason`, tối đa 10 examples;
  confirm lưu danh sách đầy đủ vào migration_error_logs, không tạo audit trùng
  khi chạy lại. Counter checked tính entity SEO, metadata_checked tính dòng meta.

### 9.2. Rank Math và Yoast cùng tồn tại

Dump hiện chứa cả hai plugin. Mỗi field ưu tiên Rank Math **khi key có mặt**;
khi không có key mới fallback Yoast. Rank Math rỗng/NULL không bị dữ liệu Yoast
cũ ghi đè. Raw của cả hai giữ trong source_metadata để review khác biệt.
Không tự gộp hai giá trị xung đột thành một chuỗi và không tự nhận plugin runtime
đang active từ sự tồn tại một key metadata.

| Field | Key Yoast fallback |
|---|---|
| meta_title | _yoast_wpseo_title |
| meta_description | _yoast_wpseo_metadesc |
| focus_keywords | _yoast_wpseo_focuskw |
| canonical_url | _yoast_wpseo_canonical |
| og_title / og_description | _yoast_wpseo_opengraph-title / opengraph-description |
| og_image_url / og_image_id | _yoast_wpseo_opengraph-image / opengraph-image-id |
| twitter_title / twitter_description | _yoast_wpseo_twitter-title / twitter-description |
| twitter_image_url / twitter_image_id | _yoast_wpseo_twitter-image / twitter-image-id |
| robots | _yoast_wpseo_meta-robots-noindex, meta-robots-nofollow, meta-robots-adv |

Yoast robots theo quy ước: noindex 1→noindex, 2→index, 0→kế thừa (không tự gán);
nofollow 1→nofollow, 0→kế thừa. Advanced noarchive/noimageindex/nosnippet hỗ trợ.
Rank Math robots phải là array hợp lệ, không nhận index+noindex/follow+nofollow
mâu thuẫn. Advanced max-snippet/max-video-preview >= -1; max-image-preview chỉ
none/standard/large. Không tự chuyển thiếu robots thành index/follow.

Rank Math twitter_use_facebook=on/1/yes dùng các field Facebook đã resolve;
off/0/no giữ Twitter riêng. Twitter card kiểm tra loại, không tự chọn default.

### 9.3. URL, ảnh, schema và template

- URL giữ nguyên host/path/query nguồn; chỉ HTTP(S) tuyệt đối, không credentials,
  giới hạn 8192 byte. Không đổi plugins.local sang domain Webshop tự động.
- Title/description chứa %template% hoặc %%template%% giữ nguyên; importer chưa
  render template Rank Math/Yoast. Backend hiển thị phải có policy template riêng.
- Ảnh nguồn còn attachment nhưng thiếu mapping media thì chặn. Mapping trỏ media
  đích mất cũng chặn. Ảnh nguồn đã xóa chỉ để FK NULL khi còn URL nguồn hợp lệ,
  có warning/audit; không giả ID ảnh và không tải/copy file trong module SEO.
- schema_data gom `rank_math_schema_*` theo key nguồn, parse JSON hoặc PHP array
  bằng parser không thực thi, giới hạn 1 MiB, từ chối object/reference PHP.
  Đây là bảo toàn cấu hình schema, chưa đảm bảo đã render JSON-LD hoàn chỉnh.
- JSON ở MariaDB đọc lại qua CAST AS CHAR rồi parse để không mắc lỗi SQLx
  LONGTEXT/JSON binary decoding; so sánh JSON theo cấu trúc, text theo giá trị gốc.
- Không chạy shortcode, HTML, PHP, JavaScript hoặc gọi dịch vụ SEO ngoài.

### 9.4. Idempotency, transaction và dependency

- Resolve post→posts, product→products, term_taxonomy→terms; kiểm tra entity
  đích còn tồn tại trước khi ghi relation_id polymorphic.
- Namespace mapping seo_post/seo_product/seo_term, key nguồn riêng từng website.
- Fingerprint gồm type, source entity ID và toàn bộ metadata, không bỏ key lạ.
- Đã map nhưng source khác, target field/media/JSON khác hoặc dòng bị mất thì
  conflict, không tự overwrite. Đích có entity/source identity trùng nhưng không
  có mapping tương ứng cũng fail, không tự adopt theo slug hoặc tên.
- Một transaction cho toàn module: content_seo, mapping, key audit và warnings.
  Preflight chỉ SELECT/rollback; khi có lỗi nó gom lỗi theo entity để review.
- Reconciliation: checked = inserted + existing + pending + skipped.
  Confirm pending=0; preflight inserted=0.

### 9.5. Kiểm thử snapshot và CLI

Snapshot dump hiện có 13.659 dòng SEO metadata; đủ phạm vi tạo 366 SEO entity:
25 post/page, 334 product, 7 term. 975 entity metadata nằm ngoài phạm vi hoặc
không còn entity nguồn. Số liệu là mốc dump, không hard-code cho database live.

Kiểm thử trên MariaDB tạm với migration thật và dependency fixtures: preflight
không thay đổi content_seo/mapping/audit, confirm đủ entity, retry không trùng,
đích bị sửa thì conflict và lỗi cuối transaction rollback phần đã insert trước.
Đây không phải bằng chứng mapping hoặc cấu hình live đã đúng; cần preflight live.

```bash
# Chạy ở root, WP_* đọc từ .env; không truyền password trên command line:
webshop migrate
webshop wp --module seo
# Chỉ sau khi preflight đạt:
webshop wp --module seo --confirm
```

Không cần chạy lại modules orders/payment/shipping để chuyển SEO. Redirect,
sitemap, schema template toàn site và Yoast taxonomy trong options không nằm
trong importer này; không báo đã chuyển các cấu hình đó.
