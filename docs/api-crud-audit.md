# Kiểm tra API CRUD và database Webshop

Đối chiếu source tại commit `5763d47` (v1.1.8), ngày 2026-12-12. Phạm vi: migrations hiện hành, route thực sự mount, handler/service/repository và kiểu dữ liệu. Đây là audit tĩnh; không gọi ghi dữ liệu lên VPS và không xác nhận mọi endpoint đã qua kiểm thử HTTP/database.

## Kết luận

- Có 44 bảng nghiệp vụ/hạ tầng trong migration up, cộng `_sqlx_migrations` do runner quản lý. 51 migration không có nghĩa 51 bảng.
- Chưa có tài nguyên nghiệp vụ nào được expose đủ CRUD tạo/đọc/sửa/xóa.
- Auth có register/login/refresh/logout/logout-all. Products có tạo/list/detail. Users và roles có service/repository nhưng không có HTTP CRUD quản trị.
- Một số route chỉ là code theo schema cũ, không sử dụng được với schema hiện tại: variants, CMS create, media create, SEO, payments, refunds và nhiều route platform khác.
- WordPress importer ghi được dữ liệu không có nghĩa đã có API vận hành dữ liệu tương ứng.
- Cài thành công/readiness chỉ xác nhận backend/phiên bản/database, không chứng minh các API nghiệp vụ đã đầy đủ.

## Ma trận đầy đủ 44 bảng

C/R/U/D tính theo HTTP API, không tính importer, installer hay phương thức nội bộ. “Gián tiếp” là thao tác qua auth/nghiệp vụ; không phải CRUD tự do. “Có route lỗi” nghĩa SQL hoặc bảng không khớp migrations hiện hành.

| Bảng | API hiện tại | Trạng thái và phần thiếu |
|---|---|---|
| users | POST /api/auth/register; login đọc user | C gián tiếp; chưa list/detail/update/delete tài khoản qua HTTP; chưa endpoint đổi/reset password |
| user_profiles | Auth register ghi một phần profile | C gián tiếp; service update_profile có nhưng chưa expose HTTP; chưa CRUD hồ sơ đầy đủ |
| user_addresses | Không | Chưa có CRUD địa chỉ billing/shipping |
| roles | Không | Có service tạo/tìm/list; chưa HTTP CRUD |
| user_roles | Không | Có service gán/gỡ/list; auth register gán customer; chưa API quản trị role |
| permissions | Không | Migration seed có; chưa CRUD API |
| role_permissions | Không | Migration seed có; chưa API gán/gỡ permission |
| refresh_tokens | POST /api/auth/login, refresh, logout, logout-all | Có vòng đời token qua auth; chưa API xem/quản lý phiên của user; không nên expose hash bằng CRUD |
| media_files | GET/POST /api/admin/media | GET chỉ trả id; POST dùng các cột metadata generic không tồn tại; chưa upload/detail/update/delete |
| media_metadata | Không | Chưa API metadata/file dimensions/checksum |
| products | GET/POST /api/products; GET /api/products/{id} | Có C/R cơ bản; thiếu U/D, phân trang/lọc, lấy giá/biến thể/meta/ảnh/terms trong response |
| product_brands | Không | Chưa CRUD API |
| product_variants | POST /api/product-variants | Có route lỗi: INSERT/SELECT compare_at_price không có trong schema; chưa R/U/D |
| product_attributes | Không | Chưa CRUD global/local attributes |
| product_attribute_values | Không | Chưa CRUD giá trị con |
| product_attribute_assignments | Không | Chưa API gán thuộc tính cho product |
| product_attribute_value_assignments | Không | Chưa API allowed values/defaults |
| product_variant_attribute_values | Không | Chưa API exact/any selections của variant |
| product_meta | Không | Chưa API thông số, ảnh, category/tag ids; create product không tạo meta |
| product_images | Không | Chưa API quản lý ảnh sản phẩm/biến thể |
| terms | Không | Chưa CRUD taxonomy/cây cha con |
| term_assignments | Không | Chưa API gắn/gỡ terms cho entity |
| posts | Không | Chưa CRUD post/page theo schema mới |
| contents | GET/POST /api/admin/contents | GET chỉ trả id; POST dùng content_type_id/author_id/title/slug/status/visibility không tồn tại; chưa version/body/excerpt CRUD chuẩn |
| comments | Không | Chưa CRUD/moderation/reply |
| comment_metadata | Không | Chưa API metadata bình luận |
| orders | GET /api/orders | Có list; nguy cơ decode: DECIMAL đọc f64, customer_email nullable đọc String; chưa detail/create/update/cancel nghiệp vụ đúng schema |
| order_items | Không | Checkout cũ có SQL ghi nhưng phụ thuộc cart thiếu schema, tên cột/order insert không phù hợp; không tính là API dùng được |
| order_addresses | Không | Chưa API snapshot billing/shipping |
| order_adjustments | Không | Chưa API phí/điều chỉnh |
| order_coupons | Không | Chưa API coupon snapshots của order |
| order_notes | Không | Chưa API đọc/thêm note |
| payments | POST /api/admin/payments dùng sai bảng | Handler ghi payment_transactions (không tồn tại), không ghi payments; chưa API payment thực tế |
| shipments | Không | Route shipping-methods không quản lý shipments; chưa API giao vận/tracking |
| refunds | POST /api/admin/refunds | Có route lỗi: generic entity_type/entity_id/name/code/meta_key/meta_value/status không khớp refunds; chưa workflow hoàn tiền |
| refund_items | Không | Chưa API phân bổ refund |
| content_seo | GET/POST /api/admin/seo dùng sai bảng | Handler dùng seo_metadata không tồn tại; chưa CRUD content_seo |
| settings | Không | Installer ghi thiết lập; chưa API đọc/sửa có allow-list và validation |
| migration_sources | Không | CLI migration nội bộ; chưa API HTTP quản trị nguồn |
| migration_runs | Không | CLI migration nội bộ; chưa API HTTP đọc run/report |
| migration_entity_maps | Không | CLI nội bộ; chưa API HTTP mapping |
| migration_checkpoints | Không | CLI nội bộ; chưa API HTTP checkpoint |
| migration_error_logs | Không | CLI nội bộ; chưa API HTTP log |
| migration_meta_audits | Không | CLI nội bộ; chưa API HTTP audit |

Không nên tạo CRUD tùy tiện cho token, lịch sử migration hay snapshot đơn hàng. Các phần này nên có endpoint nghiệp vụ/read-only phù hợp, kiểm soát ownership và audit.

## Route có code nhưng schema không tồn tại

| Route | SQL phụ thuộc | Kết quả đối chiếu |
|---|---|---|
| GET/POST /api/admin/content-types | content_types | Không có bảng |
| POST /api/inventory/adjust | inventory_stocks, inventory_movements | Không có bảng; locking trong code không làm endpoint hoạt động được |
| POST /api/cart | carts | Không có bảng |
| POST /api/cart/items | carts, cart_items | Không có bảng |
| POST /api/checkout | carts, cart_items, orders, order_items | Cart thiếu; INSERT orders còn thiếu placed_at/created_at/updated_at bắt buộc; không tính tổng đúng |
| POST /api/admin/shipping-methods | shipping_methods | Không có bảng |
| POST /api/admin/coupons | coupons | Không có bảng; order_coupons là bảng khác |
| POST /api/admin/promotions | promotions | Không có bảng |
| POST /api/admin/reviews | product_reviews | Không có bảng |
| POST /api/admin/locales | locales | Không có bảng |
| POST /api/admin/notifications | notifications | Không có bảng |
| POST /api/admin/activity-logs | activity_logs | Không có bảng |

## Route/auth/profile và chất lượng cần lưu ý

1. `src/server/router.rs`: platform chỉ mount cho profile shop. Profile blog chỉ mount health/auth/admin-example, vì vậy CMS/media/SEO API cũng không có cho blog dù schema có.
2. Catalog/list/detail và các route commerce/variants/inventory yêu cầu Admin. Chưa có catalog public cho khách xem sản phẩm.
3. Các route platform admin yêu cầu Admin. Cart/checkout mount ngoài middleware auth của admin, chưa xác minh ownership/session đầy đủ; không nên bật nghiệp vụ này trước khi thiết kế lại.
4. `platform::list_rows` SELECT * nhưng chỉ serialize `{id}`; list media/contents không trả dữ liệu nghiệp vụ.
5. SQL truy vấn runtime có thể compile dù tên cột/bảng sai; cargo check không đủ chứng minh API hoạt động.
6. Test catalog hiện chỉ `assert!(true)` (`src/modules/catalog/tests.rs`), không xác minh SQL/CRUD. Auth có kiểm thử integration riêng, importer có test riêng; chưa thấy bộ API CRUD integration bao phủ các miền còn lại.
7. Middleware RBAC kiểm tra role; chưa thấy cơ chế kiểm tra permission key tương ứng bảng permissions/role_permissions trên từng endpoint.
8. Health/live/ready là API vận hành, không phải CRUD. Các route debug lỗi vẫn mount qua health module.

## Thứ tự đề nghị

1. User/profile/address và RBAC quản trị; thêm ownership, DTO riêng, không lộ password/token hash.
2. Sửa hoặc ngừng mount route schema cũ để không báo có chức năng nhưng gọi lỗi; tách CMS/media/SEO khỏi điều kiện shop.
3. Media + metadata, terms/assignments, posts + contents/version, content_seo, settings theo schema hiện tại.
4. Products/brands/meta/images, variants/pricing DECIMAL, attributes/values/assignments/defaults.
5. Order detail/list và command nghiệp vụ, item/address/note/adjustment, payment/shipment/refund snapshots. Không xóa cứng chứng từ đã phát sinh.
6. Cart/inventory/marketing/localization chỉ triển khai sau khi chốt và bổ sung schema phù hợp; không khôi phục hàng loạt schema cũ chỉ để khớp route cũ.
7. Mỗi miền có integration test trên MariaDB thật: happy path, validation, auth/RBAC/ownership, dữ liệu nullable/DECIMAL, quan hệ FK và transaction.

Audit này không thay đổi API, schema hoặc dữ liệu production.
