# Kế hoạch hoàn thiện API Webshop theo audit

Ngày: 2026-12-12. Căn cứ: [api-crud-audit.md](api-crud-audit.md), source v1.1.8 và 44 bảng hiện có. Trạng thái: kế hoạch để xem xét; chưa triển khai API hoặc thay đổi database.

## 1. Mục tiêu và giới hạn

Hoàn thiện API vận hành đúng schema đã cài, dùng được cho quản trị và website public. Không coi việc có tên route, service nội bộ hoặc importer WordPress là hoàn thành API.

- Blog và shop dùng chung auth/user/profile/address, CMS, media, terms, comments, SEO và settings.
- Shop bổ sung catalog/attributes/variants và order/payment/shipment/refund.
- Tài nguyên thông thường có tạo/list/detail/sửa/xóa phù hợp. Token, chứng từ bán hàng và lịch sử migration dùng command nghiệp vụ/read-only thay vì CRUD tùy tiện.
- Không thêm lại các bảng đã bỏ chỉ để chạy route cũ. Không sửa migration đã phát hành, checksum hay dữ liệu WordPress. Không reset database production.
- Cart, inventory, marketing và các miền chưa có schema là giai đoạn mở rộng riêng; chưa được tính hoàn tất chỉ vì có route cũ.
- Hoàn thành phạm vi hiện tại nghĩa là mọi bảng trong audit có API hợp lý hoặc được ghi rõ là hạ tầng nội bộ không expose; tất cả route mount phải khớp schema và được kiểm thử.

## 2. Quy ước API chung

### Đường dẫn và response

Giữ `/api` hiện có; tách public, tài khoản cá nhân `/api/me` và quản trị `/api/admin`. Không đổi đồng loạt sang `/api/v1` trong đợt này.

| Thao tác | Quy ước |
|---|---|
| List/detail | GET collection; GET collection/{id} |
| Tạo | POST collection, trả 201 và DTO đầy đủ hoặc Location + ID theo contract thống nhất |
| Sửa một phần | PATCH collection/{id}; phân biệt không gửi field và gửi null để xóa giá trị |
| Thay toàn bộ quan hệ | PUT collection/{id}/relation; validate toàn bộ rồi thay trong transaction |
| Xóa | DELETE collection/{id}, trả 204; soft-delete/archive khi nghiệp vụ yêu cầu |
| List | `page=1`, `per_page=20` (tối đa 100), `sort` theo allow-list, filter và search có giới hạn |
| List response | `{items, pagination:{page,per_page,total}}`; không trả riêng ID thay cho dữ liệu |
| Lỗi | Dùng AppError/error code/request ID chung; 400 validation, 401 chưa xác thực, 403 thiếu quyền, 404 không thấy tài nguyên được phép xem, 409 xung đột |

- Không serialize trực tiếp model database có password/token hash. DTO request/response riêng từng miền; bỏ MetadataRequest generic cho nghiệp vụ.
- ID BIGINT dùng chuỗi số trong JSON DTO mới để tránh mất chính xác trên JavaScript; endpoint cũ có contract chuyển đổi riêng, không đổi ngầm.
- Giá/tiền/khối lượng/kích thước DECIMAL dùng decimal chính xác, JSON dạng chuỗi; bổ sung dependency/SQLx feature phù hợp, không dùng f64 cho tiền. Nullable trong DB phải đúng Option trong Rust.
- Datetime response theo ISO 8601 UTC; chuẩn hóa rõ TIMESTAMP và DATETIME, DATE giữ ngày; không ép DATETIME thành String bằng decoder sai kiểu.
- Nội dung HTML có chính sách sanitize khi ghi/hiển thị; không trả nội dung private/password-protected qua public list/search.
- optimistic concurrency qua revision/ETag và If-Match cho tài nguyên cần chống ghi đè. Tài nguyên chưa có version dùng migration mới nếu cần, không giả timestamp luôn đủ an toàn.
- Trạng thái/status enum có allow-list, không nhận tên bảng/cột/ORDER BY tùy ý từ client.

### Xác thực và phân quyền

- Access JWT + refresh rotation hiện có tiếp tục dùng. Protected routes kiểm tra user còn active và quyền hiện hành; đổi quyền/khóa user không chờ token cũ hết hạn mới có hiệu lực.
- Bổ sung `require_permission(key)` trên nền roles/user_roles/permissions/role_permissions; Admin dùng quyền đã cấp, không chỉ dựa vào tên role viết hoa.
- Nhóm quyền: users.*, roles.*, media.*, terms.*, cms.posts.*, comments.*, seo.*, settings.*, products.*, orders.*, payments.*, shipments.*, refunds.*, migration.reports.view. Seed quyền bổ sung bằng migration mới và test quyền thực tế.
- Ownership bắt buộc cho `/me`, địa chỉ, đơn của khách và session. Client không tự truyền user_id để giả chủ tài nguyên.
- User thường không tự sửa account_status, is_active, customer_code, role hoặc quyền. Không được tự nâng quyền qua payload lồng nhau.
- Không gỡ/khóa/xóa admin hoạt động cuối cùng; khóa tài nguyên/quyền liên quan trong transaction để ngăn hai request đồng thời vượt kiểm tra.
- Endpoint debug lỗi chỉ mount ở development/test; production không mount admin-example/debug.

## 3. Tách module và mount route

Tách `platform.rs` thành module chịu trách nhiệm rõ: cms, media, taxonomy, comments, seo, settings, payments, shipping, refunds. Giữ users/roles/catalog/variants/commerce; attributes tách riêng hoặc submodule catalog. Mỗi miền có dto/model/handler/service/repository/routes và AppError chung.

| Nhóm route | Blog | Shop |
|---|---|---|
| Auth, me, user/admin, RBAC | Có | Có |
| CMS, media, terms, comments, SEO, public settings | Có | Có |
| Catalog, attributes, variants | Không | Có |
| Orders, payments, shipments, refunds | Không | Có |
| Health/live/ready | Có | Có |
| Migration reports | Chỉ admin có quyền | Chỉ admin có quyền |

Catalog public không yêu cầu Admin; quản trị catalog dùng `/api/admin/products`. Xác định status/visibility trong query SQL trước phân trang. Với module chưa đủ schema, gỡ mount route lỗi khỏi production; tài liệu ghi chưa hỗ trợ, không trả thành công giả.

## 4. Users, profile, địa chỉ, RBAC và phiên

| Nhóm endpoint | Phạm vi |
|---|---|
| POST /api/auth/register, login, refresh, logout, logout-all | Giữ và kiểm thử hồi quy |
| GET /api/me; PATCH /api/me | Thông tin tài khoản được phép sửa; đổi email theo quy trình xác minh riêng |
| GET /api/me/profile; PUT/PATCH /api/me/profile | Toàn bộ trường profile phù hợp schema, gồm first/last/full name, nickname, nicename, salutation, avatar, phone, company, tax, bio, locale/timezone |
| POST /api/me/password/change | Kiểm tra password hiện tại; hash Argon2id, thu hồi phiên theo chính sách |
| GET/POST /api/me/addresses; GET/PATCH/DELETE /api/me/addresses/{id} | Billing/shipping; chỉ địa chỉ của chính user |
| POST /api/me/addresses/{id}/make-default | Một mặc định theo user/address_type; lock user trong transaction, không dựa vào check ngoài transaction |
| GET /api/me/sessions; DELETE /api/me/sessions/{id} | Chỉ thông tin phiên an toàn; schema hiện tại chưa đủ tracking thiết bị/session ID ổn định: thêm migration trước, không lộ token hash/family bí mật |
| GET/POST /api/admin/users; GET/PATCH/DELETE /api/admin/users/{id} | DTO quản trị; DELETE mặc định account_status=deleted + is_active=false và revoke refresh; không xóa order snapshot |
| GET/PUT/PATCH /api/admin/users/{id}/profile | Hồ sơ đầy đủ; customer tích hợp users, không tạo customers mới |
| GET/POST /api/admin/users/{id}/addresses; GET/PATCH/DELETE .../addresses/{address_id} | Validate address thuộc đúng user |
| GET/POST /api/admin/roles; GET/PATCH/DELETE /api/admin/roles/{id} | Bảo vệ role hệ thống; role đang dùng phải gỡ/gán lại rõ ràng |
| GET/PUT /api/admin/users/{id}/roles | List/thay danh sách role; chống tự nâng quyền và mất admin cuối |
| GET /api/admin/permissions | Permission catalog từ code/migration, không cho tự tạo key không có tác dụng |
| GET/PUT /api/admin/roles/{id}/permissions | Gán quyền có thực; chỉ key đã biết và quyền operator được phép cấp |

Đổi email, forgot/reset password, xác minh email và MFA cần token dùng một lần/thời hạn/rate limit cùng kênh thông báo thực. Không dựng endpoint báo thành công nếu chưa có cơ chế gửi; triển khai là nhánh phụ thuộc schema + mail adapter, công bố rõ khi chưa bật. Trường customer_code quản trị cấp, không nằm trong DTO tự sửa profile.

## 5. Media và metadata

Bảng: media_files, media_metadata. Một aggregate; không yêu cầu client tạo metadata qua CRUD riêng.

- Public: GET `/api/media/{id}` trả phần công khai hợp lệ; file download/serve theo storage policy.
- Admin: GET/POST `/api/admin/media`; GET/PATCH/DELETE `/api/admin/media/{id}`; POST `/{id}/restore`.
- POST dùng upload thật; server tự xác định tên file an toàn, MIME, size, extension, dimensions, SHA-256 và storage_path. Không nhận đường dẫn tùy ý hoặc checksum do client khai làm kết quả tin cậy.
- PATCH alt/title/status; thay file là thao tác explicit, cập nhật metadata nhất quán. File không có trong filesystem của bản import báo trạng thái nguồn/missing rõ, không giả đã upload.
- Giới hạn kích thước, MIME, path traversal, symlink, decompression/pixel bomb. Upload file tạm, DB transaction + move/compensation; có job dọn file mồ côi và kiểm tra lại sau crash.
- Soft-delete trước; không xóa vật lý file đang được posts/products/profile/SEO tham chiếu. Không cascade xóa nội dung. featured_image/variant image resolve đúng media ID.

## 6. Terms và quan hệ gắn term

Bảng: terms, term_assignments.

- Public: GET `/api/terms`, `/api/terms/{id}`, `/api/terms/{id}/children`; chỉ term public theo loại entity hỗ trợ.
- Admin: GET/POST `/api/admin/terms`; GET/PATCH/DELETE `/api/admin/terms/{id}`.
- Gán term qua GET/PUT `/api/admin/posts/{id}/terms` và `/api/admin/products/{id}/terms`.
- Kiểm tra taxonomy/type, slug, featured_image_id, parent cùng miền; chặn tự làm cha và chu kỳ kể cả cập nhật đồng thời.
- Term đang có children/assignments không xóa âm thầm: 409 kèm số quan hệ, hoặc command chuyển quan hệ đã được operator chọn và thực hiện trong transaction.
- pa_* thuộc attributes; không trộn vào terms CMS. Product category/tag cần nguồn chuẩn thống nhất với product_meta.

## 7. CMS posts + contents và comments

### Posts/content aggregate

- Public: GET `/api/posts`, `/api/posts/{id}`; GET `/api/pages`, `/api/pages/{id}` và slug lookup theo contract không đụng route collection.
- Admin: GET/POST `/api/admin/posts`; GET/PATCH/DELETE `/api/admin/posts/{id}`; POST `/{id}/restore`, `/{id}/publish`, `/{id}/unpublish`.
- Tạo/sửa post nhận metadata posts và body/excerpt trong contents cùng transaction; entity_type='post' cho cả post/page, relation_id=posts.id; content_type phân biệt post/page.
- Contents dùng chung entity_type/relation_id/language_code. Body/excerpt của product do product content endpoint quản lý, không ghi chồng products.description.
- GET/PUT `/api/admin/posts/{id}/content/{language}`; GET `.../versions`; GET `.../versions/{version}`; POST `.../versions/{version}/restore`.
- Cập nhật nội dung tạo version mới, cập nhật is_current/current_marker nguyên tử; restore tạo version mới từ bản cũ, không sửa lịch sử bất biến. Hash, word_count, reading_time tính server.
- parent phải đúng quy tắc post/page và không chu kỳ; author/media hợp lệ; unique slug conflict trả 409; lịch publish phải có scheduler thực trước khi hỗ trợ future publication.
- Soft-delete posts; public loại deleted/draft/private; không expose protected content khi schema chưa có cơ chế password an toàn. SEO/terms gắn đúng posts.id.

### Comments

- GET `/api/posts/{id}/comments` chỉ trả approved/public; POST `/api/posts/{id}/comments` theo setting cho phép, rate limit/anti-spam, xác định tác giả server khi đăng nhập.
- GET/PATCH/DELETE `/api/me/comments/{id}` theo ownership và chính sách sửa.
- Admin GET `/api/admin/comments`, GET/PATCH/DELETE `/{id}`, POST `/{id}/moderate`.
- Reply parent cùng entity; chặn chu kỳ. Guest không được tự khai user_id, không công khai email/IP người bình luận.
- comment_metadata nằm trong aggregate có allow-list; không cho ghi key nội bộ/tùy ý gây tăng quyền. Entity product phục vụ review chỉ khi chốt thêm rating/verified purchase schema, không coi comments tự có review đầy đủ.

## 8. SEO và settings

| Nhóm | Endpoint và hành vi |
|---|---|
| content_seo | GET/PUT/DELETE `/api/admin/seo/{entity_type}/{relation_id}/{language}`; GET list `/api/admin/seo` có filter; upsert đúng unique key |
| Public SEO | GET `/api/seo/{entity_type}/{relation_id}/{language}` chỉ cho entity public; trả resolved metadata phù hợp hiển thị |
| Settings admin | GET `/api/admin/settings`; GET/PATCH `/api/admin/settings/{key}`; PATCH batch transaction nếu cần |
| Public settings | GET `/api/settings/public` chỉ allow-list site title/description/logo/language/timezone và thiết lập hiển thị được phép |

- SEO dùng content_seo, không seo_metadata. Entity phải tồn tại, cùng profile; validate URL/protocol, media FK, language, robots/schema JSON và giới hạn kích thước.
- source_metadata/source identifiers của import chỉ đọc trong API admin, không cho client ghi đè mapping nguồn.
- Không đưa secret, DB URL, JWT key, installation.id hoặc key nội bộ vào API. Settings key chưa có contract trả lỗi, không tự thêm/xóa cấu hình hệ thống.
- Redirect registry/sitemap configuration không có bảng tương ứng hiện tại. Metadata SEO CRUD là phạm vi hiện có; sitemap sinh từ entity public có thể bổ sung read-only `/sitemap.xml`, còn redirect management phải có schema được review riêng.

## 9. Catalog, biến thể, thuộc tính, giá và ảnh

| Nhóm | Endpoint |
|---|---|
| Catalog public | GET `/api/products`, `/api/products/{id}`; filter/search/sort/pagination; chỉ published/visible |
| Product admin | GET/POST `/api/admin/products`; GET/PATCH/DELETE `/{id}`; POST `/{id}/restore` |
| Product brands | GET public; GET/POST admin `/api/admin/product-brands`; GET/PATCH/DELETE `/{id}` |
| Product meta | GET/PUT/PATCH `/api/admin/products/{id}/meta`; whitelist theo product_meta |
| Product content | GET/PUT `/api/admin/products/{id}/content/{language}`; version endpoints dùng content service chung |
| Product images | GET/PUT `/api/admin/products/{id}/images`; validate media, variant scope và sort order |
| Variants | GET/POST `/api/admin/products/{id}/variants`; GET/PATCH/DELETE `.../variants/{variant_id}` |
| Variant meta | GET/PUT/PATCH `.../variants/{variant_id}/meta`; dùng product_meta, không thêm bảng variant_meta |
| Attributes | GET/POST `/api/admin/attributes`; GET/PATCH/DELETE `/{id}`; filter global/local scope |
| Values | GET/POST `/api/admin/attributes/{id}/values`; GET/PATCH/DELETE `.../values/{value_id}` |
| Product assignments | GET/PUT `/api/admin/products/{id}/attributes` gồm assignment, visibility/variation flag, allowed values và defaults |
| Variant selections | GET/PUT `.../variants/{variant_id}/attributes` gồm exact/any |

- API canonical dùng namespace admin; endpoint cũ GET products chuyển thành public có công bố thay đổi contract. POST /api/products và POST /api/product-variants chỉ giữ adapter deprecated nếu cần tương thích, không giữ hai SQL implementation.
- Bỏ compare_at_price sai schema; dùng price/regular_price/sale_price/sale_starts_at/sale_ends_at/currency đúng contract và decimal chính xác. Quy định rõ price là effective price hay persisted base trước khi code; resolver duy nhất cho storefront/checkout.
- Simple product tạo một default variant lưu SKU/giá; đổi simple/variable phải kiểm tra variant/order references, không xóa variant đã bán.
- Meta chính xác một owner: product_id hoặc product_variant_id. Variant không có meta dùng fallback product; null biểu thị kế thừa cho từng field đã định nghĩa, không tự sao chép toàn bộ gây lệch.
- category_ids/tag_ids trong product_meta là projection đồng bộ từ term_assignments; không cho hai nguồn ghi độc lập. feature_image_id/image_library là nguồn ảnh nghiệp vụ; product_images là projection có thứ tự/variant scope, cập nhật cùng transaction. Code đọc và importer phải dùng cùng quy tắc; dữ liệu nhập cũ đối soát trước khi ghi.
- attribute_list không trở lại product_meta. Assignment cha-con/allowed/defaults dùng các bảng quan hệ; value phải thuộc attribute, local attribute đúng product, default thuộc allowed values, selection exact/any đúng variant-parent.
- upsell/crosssell validate product IDs, không tự trỏ chính mình, không lộ deleted products. Xóa hard các entity đang được order/import/relations tham chiếu bị chặn; dùng archive/inactive phù hợp.

## 10. Orders, payments, shipping, refunds

Đây là aggregate/snapshot nghiệp vụ, không tạo CRUD tự do cho từng bảng tiền.

| Nhóm | Endpoint |
|---|---|
| Khách | GET `/api/me/orders`, `/api/me/orders/{id}`; POST `/{id}/cancel` khi trạng thái cho phép |
| Order admin | GET/POST `/api/admin/orders`; GET/PATCH `/{id}`; POST `/{id}/transition`, `/{id}/cancel` |
| Order draft items | GET/POST `/{id}/items`; PATCH/DELETE `.../items/{item_id}` chỉ khi draft, trước giao dịch phát sinh |
| Order addresses | GET/PUT `/{id}/addresses/{billing_or_shipping}` theo trạng thái cho phép; snapshot độc lập user_addresses |
| Adjustments/coupons | GET/POST draft `/{id}/adjustments`, `/{id}/coupons`; PATCH/DELETE record draft phù hợp; đơn hoàn tất chỉ command điều chỉnh có audit |
| Order notes | GET/POST `/{id}/notes`; visibility nội bộ/khách có kiểm soát; lịch sử đã phát sinh không sửa/xóa tùy ý |
| Payments | GET/POST `/{id}/payments`; GET `/api/admin/payments/{payment_id}`; POST `.../record`, `.../void` theo state machine |
| Shipments | GET/POST `/{id}/shipments`; GET/PATCH `/api/admin/shipments/{shipment_id}`; POST `.../transition` |
| Refunds | GET/POST `/{id}/refunds`; GET `/api/admin/refunds/{refund_id}`; GET `.../items`; POST `.../transition` |

Các path `/{id}` trong bảng là `/api/admin/orders/{id}` trừ nơi ghi đầy đủ. Draft chỉ là trạng thái nghiệp vụ được định nghĩa rõ, không tự cho phép sửa tất cả order_status từ importer.

- Order list/detail gồm email nullable đúng kiểu, tổng tiền decimal chính xác, status, dates, items/addresses/payments/shipments/refunds theo include allow-list; không fetch mọi quan hệ không giới hạn.
- Admin tạo đơn từ sản phẩm/variant hiện có, server định giá/tính thuế/phí/discount theo policy; không tin total do client gửi. Guest lưu email + order_addresses, không tạo user/customer guest giả.
- placed_at/created_at/updated_at phải được cấp đúng. Giữ nguyên dữ liệu lịch sử/import; không tự tính lại đơn cũ làm thay đổi chứng từ.
- Command khóa order/payment liên quan; kiểm soát transitions, refund không vượt khoản đã thu/trừ khoản hoàn; tránh double-submit bằng idempotency key lưu DB, không chỉ memory.
- Ghi payment/refund ở giai đoạn schema hiện có là record nghiệp vụ/manual; tích hợp gateway/webhook/payout thực cần adapter, signature, currency minor unit, retry/outbox và đối soát. Không gọi gateway rồi báo rollback DB là hoàn tác tiền được.
- Shipments hiện không tự chứng minh tracking/carrier/items fulfilment đầy đủ. Nếu cần giao một phần phải thêm schema shipment_items/tracking events bằng kế hoạch mới trước khi expose.
- Refund_items dùng quan hệ thực tế trong schema; dữ liệu order item đã thanh toán không DELETE. Quyền xem notes/private payment metadata tách khỏi quyền xem đơn của khách.

## 11. Migration audit và các bảng hạ tầng

- migration_sources, migration_runs, migration_entity_maps, migration_checkpoints, migration_error_logs, migration_meta_audits giữ writer là CLI/importer.
- GET `/api/admin/migrations/runs`, `.../runs/{id}`, `.../runs/{id}/errors`, `.../runs/{id}/checkpoints`, `.../sources`, `.../maps`, `.../meta-audits` với permission riêng, filter, pagination và redaction.
- Không POST/PATCH/DELETE tùy ý mapping/history; không expose source password/raw PII qua log. HTTP chạy import/rollback không nằm trong phạm vi đợt này.
- `_sqlx_migrations` không có CRUD HTTP. Install/migrate/update là CLI vận hành, phải giữ lock/checksum/recovery test và không bị CRUD thao túng.

## 12. Miền chưa có schema: phạm vi mở rộng bắt buộc riêng

| Miền | Việc cần trước khi mở route |
|---|---|
| Cart/session | Chốt guest session token/cookie, owner, expiry, merge cart khi login; schema carts/cart_items hoặc store session bền vững; server định giá, không nhận unit_price làm giá tin cậy |
| Checkout | Idempotency và order transaction, address/tax/shipping/payment policies; không dùng route checkout cũ |
| Inventory | Chốt quản lý simple theo product và variable theo variant theo plan; stock ownership/warehouse/reserve/movement/locking; schema và concurrency tests trước API |
| Coupons/promotions | Rule engine, validity/usage limits, assignment và redemption transaction; order_coupons chỉ là snapshot, không phải catalog mã giảm giá |
| Reviews | Schema rating/moderation/verified purchase trước khi công bố API review |
| Localization/currencies | Xác định locale/translation/currency support; settings locale không đồng nghĩa có module đa ngôn ngữ hoàn chỉnh |
| Notifications/audit | Schema/outbox/delivery/retention và PII policy; thông báo đã gửi/audit không có CRUD sửa lịch sử |
| Shipping methods/zones | Schema carrier/method/rate/zone trước quote API, khác shipments lịch sử |

Không tuyên bố các miền này hoàn tất trong phạm vi 44 bảng. Mỗi miền phải có tài liệu/schema/acceptance riêng, migration mới và profile mapping mới nếu được đưa vào đợt sau.

## 13. Kế hoạch theo giai đoạn và đầu ra

| Giai đoạn | Công việc | Điều kiện hoàn thành |
|---|---|---|
| P0 — nền tảng | Chốt contract/status/decimal/ID; snapshot endpoint; tách platform; profile router; AppError/permission middleware; gỡ debug/route SQL cũ khỏi production | Route manifest cho blog/shop; không endpoint mount trỏ bảng/cột thiếu; kiểm thử auth/permission và response contract |
| P1 — tài khoản | Users/profile/address/RBAC/self-service; khóa user và revoke token | Test user A không đọc/sửa user B; không nâng quyền; không mất admin cuối; không lộ hash; password/security hồi quy |
| P2 — nội dung | Media, terms, CMS/contents, comments, SEO/settings; dùng chung blog/shop | CRUD đầy đủ theo aggregate, version/concurrency, file compensation, public filtering; imported data đọc đúng |
| P3 — catalog | Products/brands/meta/images, variants/decimal pricing, attributes/relations/defaults | Simple/variable round-trip; relation integrity; price resolver; API public/admin riêng |
| P4 — bán hàng | Orders/items/addresses/notes, payment/shipment/refund records, idempotency | Transaction/concurrency tests; không vượt tiền/refund; snapshot giữ nguyên; ownership; không giả gateway |
| P5 — vận hành | Read-only migration report, OpenAPI/client examples, pagination/performance, route/profile regressions | Bao phủ 44 bảng hoặc nội bộ-only có lý do; docs khớp code; staging API acceptance |
| P6 — mở rộng | Cart/inventory/marketing/locale/notification theo schema được duyệt riêng | Có schema/migration/API/tests đầy đủ của từng miền; không dựa route cũ |

P0 không cần hoàn tất mọi miền mới có thể sửa route; từng nhóm API được bật khi qua test và schema sẵn sàng. Không bật đồng loạt skeleton. Ước lượng thời gian chỉ chốt sau P0 và các quyết định schema; không gắn ngày hoàn thành giả định.

## 14. Thay đổi schema, importer và tương thích release

- Không sửa 51 migration đã phát hành. Mọi thêm cột/index/constraint/permission/ID idempotency dùng migration up/down mới; xem xét down có mất dữ liệu và chặn rollback không an toàn.
- Mỗi migration mới phải cập nhật catalog checkpoint, profile selection, signed inventory và thử install mới/resume. Không làm importer đang dùng biến mất; test dữ liệu WordPress đã migrate bằng fixture riêng, không ghi vào nguồn.
- Current updater chặn thay đổi migration inventory; vì vậy release có schema mới không được hướng dẫn `webshop update` như binary-only release. Phải triển khai đường nâng schema có backup/preflight/migrator/restore và thử staging trước, hoặc tách bản đầu chỉ dùng schema hiện có và công bố feature chưa bật.
- API legacy cần inventory consumer, adapter có thời hạn, response compatibility hoặc breaking-change/version policy rõ. Không giữ endpoint sai SQL chỉ vì tên cũ.
- Quan hệ polymorphic contents/terms/SEO không được FK đảm bảo toàn bộ: service phải xác minh entity_type/entity_id và xử lý deletion/archive theo cùng transaction/lock.

## 15. Kiểm thử và nghiệm thu

1. Unit test validation/state transition thực sự; thay `assert!(true)` bằng test hành vi.
2. Integration MariaDB disposable dùng schema hiện hành cho mỗi profile: create/list/detail/patch/delete hoặc command tương ứng; nullable, DECIMAL, UTF-8, FK conflict, soft-delete và pagination ổn định.
3. HTTP test qua router thật: 401/403/404/409, role/permission/ownership, input mass assignment, public privacy, blog mount CMS/media/SEO và blog không mount commerce.
4. Race tests: default address, hierarchy cycle, content current/version, attribute defaults, last admin, double checkout/payment/refund và order edits.
5. Fixture dữ liệu đã import để kiểm tra read path; không coi test importer thay thế test API.
6. File/media tests: MIME/path/size, source missing, transaction fail sau upload, orphan cleanup, xóa media còn tham chiếu.
7. OpenAPI liệt kê route thực mount, request/response/error/pagination/permission; ví dụ curl không chứa credentials thật. Kiểm tra contract bằng test để không lệch docs.
8. `cargo fmt --check`, `cargo check --locked --all-targets`, test phù hợp; release preflight migration/bootstrapping giữ nguyên. Không lấy cargo check làm bằng chứng SQL runtime đúng.
9. Staging dùng đúng signed release, install/profile/schema mới và dữ liệu mẫu; HTTP smoke từng module trước deploy production. Backup/restore diễn tập cho release đổi schema; không tự gọi test ghi dữ liệu trên VPS đang bán hàng.

Checklist kết thúc mỗi miền: schema khớp, DTO rõ, quyền/ownership đúng, transaction/concurrency đúng, không lộ bí mật, tests qua, OpenAPI đầy đủ, endpoint cũ có chính sách, route chỉ bật ở profile đúng. Báo cáo nghiệm thu phân biệt **đã code**, **đã test database**, **đã test HTTP**, **đã staging**, **đã production**.

## 16. Đối chiếu trách nhiệm đủ 44 bảng

| Nhóm triển khai | Các bảng được bao phủ | Cách expose |
|---|---|---|
| User/profile/address | users, user_profiles, user_addresses | Admin và /me; profile là aggregate |
| RBAC | roles, user_roles, permissions, role_permissions | Role CRUD, permission catalog read-only, assignment commands |
| Phiên/auth | refresh_tokens | Vòng đời token; session API khi bổ sung metadata an toàn |
| Media | media_files, media_metadata | Upload/media aggregate |
| Taxonomy | terms, term_assignments | Term CRUD và assignment qua chủ thể |
| CMS/comments | posts, contents, comments, comment_metadata | Post/content aggregate, version, moderation |
| Catalog | products, product_brands, product_variants, product_meta, product_images | Product/variant aggregate và brand CRUD |
| Attributes | product_attributes, product_attribute_values, product_attribute_assignments, product_attribute_value_assignments, product_variant_attribute_values | Definition/value CRUD và quan hệ theo product/variant |
| Đơn hàng | orders, order_items, order_addresses, order_adjustments, order_coupons, order_notes | Aggregate, snapshot và command theo trạng thái |
| Thanh toán/giao vận/hoàn tiền | payments, shipments, refunds, refund_items | Read và command nghiệp vụ, không CRUD tự do |
| SEO/settings | content_seo, settings | SEO aggregate; settings allow-list |
| Migration audit | migration_sources, migration_runs, migration_entity_maps, migration_checkpoints, migration_error_logs, migration_meta_audits | HTTP read-only; CLI giữ writer |

## 17. Quyết định cần khóa trong P0

Các lựa chọn sau là mặc định đề nghị của kế hoạch, phải được thể hiện nhất quán trong DTO/test trước khi code miền tương ứng:

- Không CRUD độc lập user_profiles/media_metadata/product_meta/order snapshots; quản lý theo aggregate.
- Permission catalog do code/migration khai báo; role và assignment được quản trị qua API.
- Term assignments là nguồn category/tag; product_meta chứa projection. Media references trong product_meta là nguồn ảnh, product_images là projection cho ảnh/variant/order hiển thị.
- Nội dung lưu contents; posts/products chỉ metadata. Product description cũ chỉ đọc tương thích trong giai đoạn chuyển, không có hai writer nội dung.
- Đơn đã phát sinh không xóa cứng/sửa tự do; payment/refund giai đoạn đầu là manual records, không giả đã tích hợp thanh toán thật.
- Phần chưa có schema và mail/session/device dependencies được ghi thiếu rõ ràng, không dựng bảng tùy tiện trong quá trình viết handler.
