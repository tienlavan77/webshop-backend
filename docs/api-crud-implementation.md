# API CRUD đã triển khai — trạng thái thực tế

Đối chiếu [kế hoạch](api-crud-completion-plan.md) và [audit ban đầu](api-crud-audit.md). Bản code trong workspace, chưa commit/push/phát hành và chưa cập nhật VPS. Ngày 2026-12-12.

## Phạm vi đã có code

| Miền | Hành vi đã triển khai |
|---|---|
| Nền tảng | API mới dùng AppError; JSON body lỗi về cùng contract; JWT kiểm tra account_status hiện hành; public/admin/me tách riêng; route schema cũ không mount |
| Users | /me; admin list/detail/create/patch/soft-delete; username tự sửa; khóa tài khoản thu hồi refresh; không serialize password_hash |
| Profiles | Đọc/patch đầy đủ trường user_profiles; phân biệt omit và null; customer_code chỉ admin; avatar/date/timezone/website validation |
| Addresses | Self/admin create/list/detail/patch/delete; ownership trong SQL; make-default theo billing/shipping có lock parent |
| RBAC | Custom role create/read/replace/delete; role/permission assignment; catalog permission theo code; role hệ thống được bảo vệ; không xóa admin hoạt động cuối |
| Session/password | Đổi mật khẩu kiểm tra credential cũ, Argon2 và revoke refresh; list/revoke refresh family qua ID dòng ổn định, không trả hash/family; chưa có metadata thiết bị |
| CMS | Post/page draft create/read/patch/trash/restore/publish/unpublish; body/excerpt lưu contents; optimistic expected_version, version history/restore; hash/word count/reading time; sanitize HTML |
| Media | Multipart upload ảnh PNG/JPEG/WebP/GIF tối đa 10 MiB, kiểm tra dimensions, checksum server; media + metadata trong transaction; list/detail/patch/trash/restore; serve file local có kiểm tra public reference và root confinement |
| Terms | List/detail/create/replace/delete leaf; taxonomy parent/type/cycle validation; gán post/product; category/tag product_meta đồng bộ từ assignments; pa_* không trộn vào terms |
| Comments | Public approved list; authenticated create pending khi enabled; self edit/trash; admin moderate/trash; metadata chỉ allow-list moderation_reason; không lộ email/IP; guest comment chưa bật |
| SEO | Đọc/list/upsert/reset operational content_seo cho post/product/term/language; giữ source metadata/mapping; public chỉ entity public; validate URL/media/JSON |
| Settings | Public allow-list; admin read/patch allow-list; không expose installation.id/secret/DB/JWT; dùng site.locale cùng key installer |
| Catalog | Public published list/detail; admin product CRUD archive/restore; brands CRUD; exact decimal strings; simple tạo default variant; variable tạo variant inactive, gán selection rồi activate |
| Product metadata | Product/variant meta cùng product_meta; variant null kế thừa parent; images projection đồng bộ khi đổi image_library; không có writer attribute_list/category_ids/tag_ids trực tiếp |
| Product content | Dùng lại contents/version service với entity_type=product; không ghi chồng products.description |
| Attributes | Definition/value CRUD; local scope; parent assignment/allowed/default; variant exact/any; chặn xóa/đổi làm invalid selection hiện có; publish kiểm tra variant coverage |
| Orders | Admin list/detail/create draft từ giá server; customer own list/detail/cancel; draft addresses/items quantity/add/delete; manual fee/coupon snapshots; notes append-only; exact totals và expected-status transition |
| Payments | Ghi nhận manual payment, order lock, kiểm tra thu vượt tổng; UUID + fingerprint receipt trong internal notes để idempotent/reject payload mismatch; không gọi gateway |
| Shipping | Ghi nhận một whole-order shipment cho paid processing order; shipped → delivered; không phải carrier integration/partial fulfilment |
| Refunds | Manual refund dưới collected funds/order-item allocation limits; kiểm tra parent ownership; idempotency; refund allocation reads; không gọi gateway |
| Migration audit | Read-only nguồn/run/mapping/checkpoint/error/meta-audit summaries có pagination; không cho HTTP sửa mapping hoặc SQLx history |
| API docs | /api/openapi.json: danh sách route/method hiện mount và schema request typed; script kiểm tra drift; response aggregates/dynamic patches còn generic, chưa phải schema response đầy đủ |

## Quyền và khóa

Permission được kiểm tra từ database trên mỗi request. Role admin được coi là superuser hệ thống; role thường dùng permission key hiện hành. Code-owned permission catalog được materialize bằng upsert khi admin cấp một key hợp lệ; không tự tạo key tùy ý, không sửa migration cũ. Việc thay role/permission chỉ dành cho superuser; users.manage không cho thao túng tài khoản admin nếu actor không phải admin.

Các writer admin-account/role dùng khóa role admin trước user; địa chỉ mặc định khóa user; content khóa owner; term/attribute hierarchy có guard trước entity; order command khóa order. Đây là protocol của API mới, không phải bảo đảm mọi câu SQL chạy ngoài ứng dụng cũng tuân thủ. Importer/live migration phải giữ điều kiện vận hành không ghi đồng thời đã quy định.

Các route legacy platform/inventory/checkout/variants sai SQL không còn được mount. Source legacy còn giữ để đối chiếu; không được dùng làm bằng chứng tính năng hoạt động. Namespace catalog mới: public GET /api/products, admin writer /api/admin/products; không giữ POST /api/products cũ. Bản phát hành cần công bố thay đổi endpoint/DTO trước khi dùng cho client cũ.

## Ví dụ sử dụng

Dùng access token trả từ login; không đưa token/password thật vào tài liệu hoặc Git.

```bash
curl -H "Authorization: Bearer $ACCESS_TOKEN" http://127.0.0.1:3300/api/me

curl -X PATCH -H "Authorization: Bearer $ACCESS_TOKEN" \
  -H 'Content-Type: application/json' \
  -d '{"first_name":"An","last_name":"Nguyen","nickname":null}' \
  http://127.0.0.1:3300/api/me/profile

curl -H "Authorization: Bearer $ACCESS_TOKEN" \
  -F 'file=@/path/to/photo.png' -F 'title=Photo' -F 'alt=Image description' \
  http://127.0.0.1:3300/api/admin/media

curl -H "Authorization: Bearer $ACCESS_TOKEN" \
  -H 'Content-Type: application/json' \
  -d '{"content_type":"post","title":"Article","slug":"article","body":"<p>Body</p>","excerpt":"Summary"}' \
  http://127.0.0.1:3300/api/admin/posts

curl -X PUT -H "Authorization: Bearer $ACCESS_TOKEN" \
  -H 'Content-Type: application/json' \
  -d '{"expected_version":1,"body":"<p>Updated</p>","excerpt":null}' \
  http://127.0.0.1:3300/api/admin/posts/123/content/vi

curl -H "Authorization: Bearer $ACCESS_TOKEN" \
  -H 'Content-Type: application/json' \
  -d '{"product_code":"P-1","name":"Product","slug":"product","sku":"SKU-1","price":"100000.0000"}' \
  http://127.0.0.1:3300/api/admin/products
```

BIGINT ID trong JSON là chuỗi; đường dẫn dùng chuỗi số. Giá/khối lượng/kích thước cũng là chuỗi decimal, không JSON number. Resolver dùng sale_price trong sale window, ngoài ra regular_price hoặc price làm fallback; storefront và tạo đơn dùng cùng quy tắc. Sale không vượt giá regular/fallback. PATCH object giữ nguyên field không gửi; null xóa/khôi phục kế thừa nếu field cho phép. Endpoint PUT full metadata như term/attribute/brand/variant yêu cầu đủ trường bắt buộc của DTO. Role metadata hiện nhận DTO đầy đủ, không phải partial field patch hoàn chỉnh.

## Kiểm thử đã chạy và cách chạy lại

- cargo fmt --check; cargo check --locked --all-targets.
- cargo test --locked --lib: 91 passed, 8 ignored ở lượt kiểm tra đã ghi nhận.
- api_errors_test, config_test, health_readiness: 17 passed.
- tests/api_crud.rs dùng router thật và MariaDB 11.8.9 disposable: identity/role/redaction/ownership, nullable profile, default-address race, last-admin guard, content conflict/restore, public filtering, taxonomy cycle, SEO/settings, product/decimal/meta/attributes, manual payment race/idempotency/refund, migration summaries; test bổ sung upload file thật, variant inheritance và blog-only database.
- Lượt HTTP acceptance cuối đã qua sau các sửa đổi: gồm upload/serve ảnh thật, kế thừa variant meta, blog-only schema và kiểm tra sale-price/username không hợp lệ. Không suy ra production đã được nghiệm thu.

```bash
python3 scripts/api_contract.py --check
WEBSHOP_INSTALL_TEST_SOCKET=/tmp/webshop-install-db-.../mysql.sock \
UPLOADS_DIR=/tmp/webshop-api-media-... \
cargo test --locked --test api_crud -- --ignored --nocapture
```

Socket phải là database disposable với prefix cho phép; test tạo/xóa schema random riêng. Uploads test phải là thư mục disposable đúng prefix. Release preflight được bổ sung API gate này để bản sau chạy trước upload GitHub. Không chạy test này với database production.

## Phần chưa kết thúc theo toàn bộ plan

Không đánh dấu toàn bộ P0–P6 hoàn tất chỉ vì đã có nhiều route. Những mục còn cần làm/khóa thêm:

1. OpenAPI response schemas đầy đủ cho từng aggregate, examples và client contract; hiện route/request inventory đã có nhưng response generic. Filter/search/sort chưa đầy đủ ở mọi collection; chưa có ETag cho mọi metadata write.
2. Forgot/reset password và đổi email có xác minh/mail adapter; MFA và device session metadata chưa có. JWT access token hiện có không tự bị vô hiệu chỉ vì đổi password; refresh grants bị revoke, access vẫn bị kiểm tra account state và role hiện hành.
3. Media crash/orphan reconciliation tự động và thay file; hiện lưu file immutable trước transaction, giữ file khi commit outcome không rõ để không xóa nhầm upload đã commit; cần job dọn orphan xác minh. API serve local chỉ cho ảnh được entity public tham chiếu; không tự fetch source_url WordPress khi file chưa được copy.
4. CMS scheduler, slug lookup/route resolver đa ngôn ngữ đầy đủ, quyền tác giả/editor chi tiết hơn, comment guest anti-spam. Public metadata hiện không thay thế resolver/rendering của frontend.
5. Catalog response chưa hydrate đầy đủ mọi quan hệ/default/local attribute và mọi ngôn ngữ trong một request; frontend dùng CRUD thống nhất `/api/admin/attributes` với `parent_id` để đọc/ghi cả cha và con. Product meta fallback đã có nhưng frontend cần contract kết hợp SEO/terms/images/attributes. Vô hiệu attribute/value đang dùng cần policy tốt hơn cho lifecycle.
6. Orders là manual draft/record workflow giới hạn: không có tính thuế tự động, shipping quote/carrier, gateway/webhook/void thực, partial fulfilment hoặc invoice engine. Idempotency command receipts hiện dùng append-only internal order notes dưới lock; cần bảng idempotency/outbox riêng khi tích hợp side effects ngoài DB. Không sửa financial imported snapshots tùy ý.
7. Order metadata patch/fee/coupon replace và một số command/item-detail endpoint trong plan còn cần hoàn thiện; trạng thái unsupported bị chặn, không giả thành công.
8. Migration report hiện summaries, chưa full run-detail/filter/export hoặc PII-aware error message redaction hoàn chỉnh; importer vẫn CLI-only.
9. Cart/checkout session, kho, coupon/promotion engine, reviews rating, locale/currency catalog, notifications/audit/outbox: chưa có schema phù hợp và không được khôi phục bảng cũ tùy tiện. Đây là P6 riêng theo kế hoạch.
10. Chưa build signed release mới, chưa staging root/systemd hay deploy VPS. Schema SQL cũ không đổi; khi bổ sung schema mới phải tuân thủ đường nâng database đã ghi trong plan, không dùng updater binary-only để vượt migration inventory.

Tài liệu này ghi rõ phạm vi thực tế của đợt code, không thay thế checklist nghiệm thu toàn bộ kế hoạch.
