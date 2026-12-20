# Webshop HTTP API — CRUD và nghiệp vụ

Đối chiếu source ngày 12/12/2026, package 1.1.11. Tài liệu mô tả code hiện tại, không khẳng định VPS đã cập nhật cùng phiên bản. Có **105 đường dẫn, 172 thao tác** trong inventory và thêm endpoint tài liệu `/api/openapi.json` do router chính mount.

## 1. Kết nối và quy ước

Dev hiện tại trong `.env` workspace dùng `http://127.0.0.1:3400`. Base URL mặc định/ví dụ: `http://127.0.0.1:3300`; thay port/domain theo site thực tế. Mọi path bên dưới bắt đầu bằng `/api`. Dùng HTTPS ở production. Header JSON: `Content-Type: application/json`; route yêu cầu đăng nhập dùng `Authorization: Bearer <access_token>`.

- Path `{id}` là ID database đích, không phải ID WordPress. `{user}`, `{variant}`, `{item}`, `{attribute}`, `{child}`, `{refund}`, `{shipment}` cũng là ID đích và phải thuộc đúng parent trên URL.
- Các API CRUD mới serialize BIGINT ID và decimal bằng chuỗi; `version`, bộ đếm, pagination có thể là JSON number. Ngoại lệ legacy: response đăng ký `auth.RegisterResponse.id` đang là JSON number. Không coi mọi number trong response là chuỗi.
- Tiền, quantity, weight, length/width/height trong request dùng chuỗi decimal, ví dụ `"100000.0000"`; không gửi float rồi kỳ vọng giữ chính xác.
- Query pagination tại các route có khai báo: `page=1`, `per_page=20`, tối đa 100 mỗi trang. Không giả định mọi collection có filter/sort/search giống nhau; xem query từng route.
- PATCH với JSON object động: omit giữ nguyên; null chỉ xóa khi field cho phép. DTO typed `Option<T>` không luôn phân biệt omit và null. PUT cũng phải theo hợp đồng cụ thể, không suy ra mọi PUT thay thế toàn bản ghi.
- DELETE có thể trash/archive hoặc xóa quan hệ tùy tài nguyên; không đồng nghĩa DROP hay xóa lịch sử tài chính.
- Không gửi cột provenance `source_system`, source ID, fingerprint, password_hash hoặc generated columns để ghi trực tiếp.

Collection dùng Page thường có dạng:

```json
{"items":[],"pagination":{"page":1,"per_page":20,"total":0}}
```

`items: []` là request thành công nhưng không có bản ghi khớp điều kiện. Public chỉ thấy bản ghi đủ điều kiện public/published; token admin không biến route public thành route admin. Một số nested collection trả mảng/object riêng, không có Page wrapper.

## 2. Profile, xác thực và quyền

Profile **blog** mount health/auth/accounts/CMS/comments/taxonomy/media/SEO/settings/migration reports. Profile **shop** thêm catalog/attributes/orders và taxonomy assignment cho products. Blog không mount API bán hàng, kể cả khi token admin hợp lệ.

- Public: không cần access token nhưng có filter visibility, publication, trạng thái xóa.
- Self: bắt buộc token và chỉ truy cập dữ liệu của chính tài khoản. Ownership kiểm tra phía server.
- Permission: token hợp lệ và permission hiện hành từ DB. Role `admin` là superuser theo cơ chế permission; một số thao tác RBAC còn yêu cầu admin trực tiếp.
- CMS chọn `cms.articles.manage` hay `cms.pages.manage` theo loại tài nguyên thực tế. Không tự thêm role vào JWT để vượt kiểm tra DB.
- Tài khoản blocked/inactive/deleted không được dùng như tài khoản active. Không xóa/khóa admin hoạt động cuối cùng.
- Thay mật khẩu thu hồi refresh tokens; access token đã cấp không tự mất hiệu lực chỉ vì đổi mật khẩu. Request vẫn kiểm tra trạng thái tài khoản và quyền hiện hành.
- `logout` và `logout-all` dùng refresh_token trong body; không phải endpoint chỉ cần bearer access token.

## 3. Đăng nhập và ví dụ sử dụng

Chạy tại máy có `curl` và `jq`; biến mật khẩu đọc tương tác để không ghi literal vào shell history:

```bash
BASE_URL=http://127.0.0.1:3300
read -r -p 'Username: ' LOGIN_USER
read -r -s -p 'Password: ' LOGIN_PASSWORD
printf '\n'
LOGIN_JSON=$(jq -n --arg username "$LOGIN_USER" --arg password "$LOGIN_PASSWORD" \
  '{username:$username,password:$password}')
AUTH_JSON=$(curl --fail-with-body -sS -H 'Content-Type: application/json' \
  --data-binary "$LOGIN_JSON" "$BASE_URL/api/auth/login")
unset LOGIN_PASSWORD LOGIN_JSON
ACCESS_TOKEN=$(printf '%s' "$AUTH_JSON" | jq -er '.access_token')
REFRESH_TOKEN=$(printf '%s' "$AUTH_JSON" | jq -er '.refresh_token')
unset AUTH_JSON

curl -i -H "Authorization: Bearer $ACCESS_TOKEN" "$BASE_URL/api/me"
curl -i "$BASE_URL/api/posts?per_page=20"
curl -i -H "Authorization: Bearer $ACCESS_TOKEN" \
  "$BASE_URL/api/admin/posts?per_page=100"
```

Login trả access_token, refresh_token, token_type, expires_in và refresh_expires_in. Lưu token an toàn; không đưa token/mật khẩu vào Git hoặc log. Refresh rotation trả cặp token mới, client phải thay cả hai. Hash mật khẩu WP đã import cần cơ chế verify legacy phía server; không gửi hash làm password và không thể chuyển hash sang Argon2 bằng thao tác giải mã.

Ví dụ CMS (các ID là minh họa):

```bash
curl --fail-with-body -sS -H "Authorization: Bearer $ACCESS_TOKEN" \
  -H 'Content-Type: application/json' \
  -d '{"content_type":"post","title":"Bài viết","slug":"bai-viet","body":"<p>Nội dung</p>","excerpt":"Tóm tắt"}' \
  "$BASE_URL/api/admin/posts"

# Đọc version hiện tại trước khi ghi; 0 chỉ dùng khi chưa có content.
curl --fail-with-body -sS -X PUT -H "Authorization: Bearer $ACCESS_TOKEN" \
  -H 'Content-Type: application/json' \
  -d '{"expected_version":1,"body":"<p>Nội dung mới</p>","excerpt":"Tóm tắt mới"}' \
  "$BASE_URL/api/admin/posts/123/content/vi"

curl --fail-with-body -sS -X POST -H "Authorization: Bearer $ACCESS_TOKEN" \
  "$BASE_URL/api/admin/posts/123/publish"
```

Ví dụ upload và tạo sản phẩm simple:

```bash
curl --fail-with-body -sS -H "Authorization: Bearer $ACCESS_TOKEN" \
  -F 'file=@/path/to/photo.png' -F 'title=Ảnh sản phẩm' -F 'alt=Mô tả ảnh' \
  "$BASE_URL/api/admin/media"

curl --fail-with-body -sS -H "Authorization: Bearer $ACCESS_TOKEN" \
  -H 'Content-Type: application/json' \
  -d '{"product_code":"P-1","name":"Sản phẩm","slug":"san-pham","sku":"SKU-1","price":"100000.0000","currency":"VND"}' \
  "$BASE_URL/api/admin/products"
```

## 4. Hành vi theo miền dữ liệu

| Miền | Hợp đồng và giới hạn |
|---|---|
| Users/profiles | CRUD tài khoản admin, self profile, soft-delete; không trả password_hash. Username unique; schema mới cho phép email trùng, đăng nhập dùng username. Validation email khi tạo tài khoản vẫn áp dụng. customer_code chỉ admin được chỉnh |
| Addresses | Self/admin CRUD, ownership theo parent; billing/shipping độc lập; make-default khóa user để tránh hai địa chỉ mặc định cạnh tranh |
| Roles/permissions | Custom role CRUD và thay bộ assignment; role hệ thống được bảo vệ; permission catalog do code quản lý. Không nhận permission key tùy ý |
| Sessions/password | Liệt kê/thu hồi session qua ID record; không trả token hash/family; chưa có thông tin thiết bị hoặc forgot/reset password |
| CMS | Tạo post/page ở trạng thái draft; metadata khác body. Publish/unpublish/trash/restore qua command. Nội dung dùng contents, có optimistic version, hash, word count, reading time và sanitize HTML |
| Contents | `expected_version` phải khớp bản hiện hành; 0 là tạo lần đầu. Restore history tạo bản hiện hành theo version service, không sửa lịch sử trực tiếp. Xung đột trả 409; đọc lại trước khi thử tiếp |
| Media | Multipart ảnh PNG/JPEG/WebP/GIF tối đa 10 MiB, kiểm tra dimensions/checksum server. Trash/restore metadata; file local chỉ serve khi được entity public tham chiếu và nằm trong uploads root. Metadata WP chưa copy file không bảo đảm GET file thành công |
| Terms | Parent/type/cycle validation; xóa term leaf theo ràng buộc; replacement assignment qua term_ids. category/tag đồng bộ projection product_meta. pa_* thuộc attribute, không trộn vào terms |
| Comments | Public chỉ đọc approved; tạo comment cần đăng nhập và comments.enabled; tạo pending; self edit/trash; admin moderation. Guest comment chưa bật; email/IP không trả qua projection public |
| SEO | entity kind post/product/term, language và ID đích; operational upsert/reset giữ provenance nhập WP. Public chỉ trả entity public; validate URL/media/JSON. Chưa có redirect CRUD trong nhóm này |
| Settings | Chỉ allowlist site-facing; không đọc/ghi DB/JWT/installation secrets. Key công khai không đồng nghĩa tất cả settings DB đều được expose |
| Catalog | Public chỉ published; admin product CRUD/archive/restore; brands CRUD; simple tạo default variant; variable variant phải có selection hợp lệ trước activate/publish |
| Product meta | Cha/variant cùng product_meta; null ở variant dùng kế thừa theo field. category_ids/tag_ids cập nhật qua terms API, không patch tùy ý; attribute_list không phải field writer |
| Attributes | Definition/value CRUD; global/local scope; allowed/default values; exact/any variant selections; chặn thao tác làm selection hiện có không hợp lệ |
| Orders | Tạo draft từ variant và giá server; khách chỉ đọc/cancel đơn của mình. Chỉnh item/address/fee/coupon giới hạn draft; expected_status chống thao tác trạng thái cũ. Đơn nhập lịch sử không được sửa tài chính tùy ý |

| Coupons | `GET/POST /api/admin/coupons`, `GET/PATCH/DELETE /api/admin/coupons/{id}`; definition có rule và usage count, DELETE chỉ disable mềm. Snapshot đơn hàng dùng `/api/admin/orders/{id}/coupons`. |
| Payments | Manual recording, khóa order, chặn thu vượt tổng; request_id UUID phục vụ idempotency. Không gọi gateway |
| Shipments | Một whole-order shipment cho đơn đủ điều kiện paid/processing; transition shipped→delivered. Chưa hỗ trợ carrier API hoặc partial fulfilment |
| Refunds | Manual recording theo tiền đã thu và giới hạn phân bổ từng dòng; kiểm tra parent ownership. Không gọi gateway hoàn tiền |
| Migration reports | Chỉ GET summaries phân trang. Import vẫn CLI-only; không có HTTP sửa mapping, fingerprint hay SQLx history |

Các command tài chính có `request_id` trong DTO cần UUID ổn định cho một ý định thao tác. Gửi lại cùng ID và cùng payload được đối soát; cùng ID nhưng payload khác bị từ chối. Không nhầm request_id nghiệp vụ với header trace `x-request-id`. Receipt hiện lưu trong internal order notes; chưa có outbox/idempotency table độc lập cho side effects ngoài DB.

## 5. Danh sách endpoint đầy đủ

Các bảng dưới lấy từ inventory đã kiểm tra với source. “Body” chỉ schema request, không phải response. Tên schema xem phần 6. “object theo allowlist” cần xem phần 7. Dấu `—` nghĩa không có body/query được inventory ghi nhận, không phải quyền ghi mọi field. Các path blog+shop vẫn có thể kiểm tra entity loại product theo profile bên trong handler.


### Tài khoản, profile, địa chỉ và RBAC

| Method | Path | Profile | Quyền/xác thực | Body | Query |
|---|---|---|---|---|---|
| GET | `/api/me` | blog+shop | Self + bearer | — | — |
| PATCH | `/api/me` | blog+shop | Self + bearer | object theo allowlist | — |
| GET | `/api/me/sessions` | blog+shop | Self + bearer | — | page: integer, per_page: integer |
| DELETE | `/api/me/sessions/{id}` | blog+shop | Self + bearer | — | — |
| GET | `/api/me/profile` | blog+shop | Self + bearer | — | — |
| PATCH | `/api/me/profile` | blog+shop | Self + bearer | object theo allowlist | — |
| POST | `/api/me/password/change` | blog+shop | Self + bearer | accounts_PasswordChange | — |
| GET | `/api/me/addresses` | blog+shop | Self + bearer | — | page: integer, per_page: integer |
| POST | `/api/me/addresses` | blog+shop | Self + bearer | object theo allowlist | — |
| GET | `/api/me/addresses/{id}` | blog+shop | Self + bearer | — | — |
| PATCH | `/api/me/addresses/{id}` | blog+shop | Self + bearer | object theo allowlist | — |
| DELETE | `/api/me/addresses/{id}` | blog+shop | Self + bearer | — | — |
| POST | `/api/me/addresses/{id}/make-default` | blog+shop | Self + bearer | — | — |
| GET | `/api/admin/users` | blog+shop | users.view | — | page: integer, per_page: integer |
| POST | `/api/admin/users` | blog+shop | users.manage | accounts_CreateUser | — |
| GET | `/api/admin/users/{id}` | blog+shop | users.view | — | — |
| PATCH | `/api/admin/users/{id}` | blog+shop | users.manage | accounts_AccountPatch | — |
| DELETE | `/api/admin/users/{id}` | blog+shop | users.manage | — | — |
| GET | `/api/admin/users/{id}/profile` | blog+shop | users.view | — | — |
| PATCH | `/api/admin/users/{id}/profile` | blog+shop | users.manage | object theo allowlist | — |
| GET | `/api/admin/users/{id}/roles` | blog+shop | roles.view | — | — |
| PUT | `/api/admin/users/{id}/roles` | blog+shop | roles.manage | accounts_RoleAssignments | — |
| GET | `/api/admin/users/{id}/addresses` | blog+shop | users.view | — | page: integer, per_page: integer |
| POST | `/api/admin/users/{id}/addresses` | blog+shop | users.manage | object theo allowlist | — |
| GET | `/api/admin/users/{user}/addresses/{id}` | blog+shop | users.view | — | — |
| PATCH | `/api/admin/users/{user}/addresses/{id}` | blog+shop | users.manage | object theo allowlist | — |
| DELETE | `/api/admin/users/{user}/addresses/{id}` | blog+shop | users.manage | — | — |
| POST | `/api/admin/users/{user}/addresses/{id}/make-default` | blog+shop | users.manage | — | — |
| GET | `/api/admin/roles` | blog+shop | roles.view | — | — |
| POST | `/api/admin/roles` | blog+shop | roles.manage | accounts_RoleInput | — |
| GET | `/api/admin/roles/{id}` | blog+shop | roles.view | — | — |
| PATCH | `/api/admin/roles/{id}` | blog+shop | roles.manage | accounts_RoleInput | — |
| DELETE | `/api/admin/roles/{id}` | blog+shop | roles.manage | — | — |
| GET | `/api/admin/roles/{id}/permissions` | blog+shop | roles.view | — | — |
| PUT | `/api/admin/roles/{id}/permissions` | blog+shop | roles.manage | accounts_PermissionAssignments | — |
| GET | `/api/admin/permissions` | blog+shop | roles.view | — | — |

### CMS post/page và content versions

| Method | Path | Profile | Quyền/xác thực | Body | Query |
|---|---|---|---|---|---|
| GET | `/api/admin/posts` | blog+shop | CMS theo post/page | — | page: integer, per_page: integer, content_type: string, status: string; status=deleted lọc bản ghi xoá mềm |
| GET | `/api/admin/posts/status/counts` | blog+shop | Số lượng bài theo trạng thái; có bucket `deleted` | — | content_type: `post`, `article` hoặc `page` (mặc định `post`) |
| POST | `/api/admin/posts` | blog+shop | CMS theo post/page | cms_NewPost | — |
| GET | `/api/admin/posts/{id}` | blog+shop | CMS theo post/page | — | language: string |
| PATCH | `/api/admin/posts/{id}` | blog+shop | CMS theo post/page | object theo allowlist | — |
| DELETE | `/api/admin/posts/{id}` | blog+shop | CMS theo post/page | — | — |
| POST | `/api/admin/posts/{id}/restore` | blog+shop | CMS theo post/page | — | — |
| POST | `/api/admin/posts/{id}/publish` | blog+shop | CMS theo post/page | — | — |
| POST | `/api/admin/posts/{id}/unpublish` | blog+shop | CMS theo post/page | — | — |
| GET | `/api/admin/posts/{id}/content/{language}` | blog+shop | CMS theo post/page | — | — |
| PUT | `/api/admin/posts/{id}/content/{language}` | blog+shop | CMS theo post/page | cms_WriteContent | — |
| GET | `/api/admin/posts/{id}/content/{language}/versions` | blog+shop | CMS theo post/page | — | page: integer, per_page: integer |
| GET | `/api/admin/posts/{id}/content/{language}/versions/{version}` | blog+shop | CMS theo post/page | — | — |
| DELETE | `/api/admin/posts/{id}/content/{language}/versions/{version}` | blog+shop | Xóa revision lịch sử chưa current/public | — | — |
| POST | `/api/admin/posts/{id}/content/{language}/compare` | blog+shop | So sánh hai revision bất biến | `{from_version,to_version}` | — |
| POST | `/api/admin/posts/{id}/content/{language}/versions/{version}/restore` | blog+shop | CMS theo post/page | cms_Restore | — |
| GET | `/api/posts` | blog+shop | Public | — | page: integer, per_page: integer, content_type: string, status: string |
| GET | `/api/posts/{id}` | blog+shop | Public | — | language: string |
| GET | `/api/pages` | blog+shop | Public | — | page: integer, per_page: integer, content_type: string, status: string |
| GET | `/api/pages/{id}` | blog+shop | Public | — | language: string |

### Terms và assignments

| Method | Path | Profile | Quyền/xác thực | Body | Query |
|---|---|---|---|---|---|
| GET | `/api/admin/terms` | blog+shop | terms.manage | — | page: integer, per_page: integer, term_type: string, parent_id: string |
| POST | `/api/admin/terms` | blog+shop | terms.manage | taxonomy_Term | — |
| GET | `/api/admin/terms/{id}` | blog+shop | terms.manage | — | — |
| PUT | `/api/admin/terms/{id}` | blog+shop | terms.manage | taxonomy_Term | — |
| DELETE | `/api/admin/terms/{id}` | blog+shop | terms.manage | — | — |
| GET | `/api/admin/posts/{id}/terms` | blog+shop | terms.manage | — | — |
| PUT | `/api/admin/posts/{id}/terms` | blog+shop | terms.manage | taxonomy_Assignments | — |
| GET | `/api/terms` | blog+shop | Public | — | page: integer, per_page: integer, term_type: string, parent_id: string |
| GET | `/api/terms/{id}` | blog+shop | Public | — | — |
| GET | `/api/admin/products/{id}/terms` | shop | products.view | — | — |
| PUT | `/api/admin/products/{id}/terms` | shop | products.update | taxonomy_Assignments | — |

Product category, product tag, blog category và blog tag đều dùng chung các route `terms`.
Loại term được chọn bằng `term_type`:

```text
category          blog category
tag               blog tag
product_category  product category
product_tag       product tag
```

Ví dụ lấy category sản phẩm:

```text
GET /api/admin/terms?term_type=product_category&page=1&per_page=100
```

Khi tạo hoặc cập nhật, `term_type` phải là một trong các giá trị được hỗ trợ và không được tự ý đổi loại khi cập nhật.

### Media

| Method | Path | Profile | Quyền/xác thực | Body | Query |
|---|---|---|---|---|---|
| GET | `/api/admin/media` | blog+shop | media.manage | — | page, per_page, status=`active|deleted`, mime_type=`image/png|image/jpeg|image/webp|image/gif`, type=`image` |
| GET | `/api/admin/media/counts` | blog+shop | media.manage | — | status, mime_type, type; trả tổng và nhóm `by_status`, `by_mime_type` |
| POST | `/api/admin/media` | blog+shop | media.manage | multipart: file, title?, alt? | — |
| GET | `/api/admin/media/{id}` | blog+shop | media.manage | — | — |
| PATCH | `/api/admin/media/{id}` | blog+shop | media.manage | object theo allowlist | — |
| DELETE | `/api/admin/media/{id}` | blog+shop | media.manage | — | — |
| POST | `/api/admin/media/{id}/restore` | blog+shop | media.manage | — | — |
| DELETE | `/api/admin/media/{id}/permanent` | blog+shop | media.manage | — | Chỉ xóa bản ghi đã soft-delete; xóa file local; trả 409 nếu còn trong product gallery |
| GET | `/api/media/{id}` | blog+shop | Self + bearer | — | — |
| GET | `/api/media/{id}/file` | blog+shop | Self + bearer | — | — |

### SEO

| Method | Path | Profile | Quyền/xác thực | Body | Query |
|---|---|---|---|---|---|
| GET | `/api/admin/seo` | blog+shop | seo.manage | — | page: integer, per_page: integer |
| GET | `/api/admin/seo/{kind}/{id}/{language}` | blog+shop | seo.manage | — | — |
| PUT | `/api/admin/seo/{kind}/{id}/{language}` | blog+shop | seo.manage | object theo allowlist | — |
| DELETE | `/api/admin/seo/{kind}/{id}/{language}` | blog+shop | seo.manage | — | — |
| GET | `/api/seo/{kind}/{id}/{language}` | blog+shop | Public | — | — |

### Site settings

Cấu hình được lưu trong bảng `settings` của database shop; không ghi vào file môi trường.
CLI tương ứng: [cli-settings.md](cli-settings.md).

| Method | Path | Profile | Quyền/xác thực | Body | Query |
|---|---|---|---|---|---|
| GET | `/api/admin/settings` | blog+shop | settings.manage | — | group: website/localization/commerce/units/contact/identity/comments |
| PATCH | `/api/admin/settings` | blog+shop | settings.manage | `{ "settings": { "key": value } }` | — |
| GET | `/api/admin/settings/schema` | blog+shop | settings.manage | — | — |
| GET | `/api/admin/settings/{key}` | blog+shop | settings.manage | — | — |
| PATCH | `/api/admin/settings/{key}` | blog+shop | settings.manage | `{ "data": value }` | — |
| GET | `/api/settings/public` | blog+shop | Public | — | — |

Danh mục:

| Nhóm | Key | Kiểu / giới hạn |
|---|---|---|
| Website | `site.name`, `site.description`, `site.url` | String: 255, 2000, 2000 ký tự; tên không rỗng; URL HTTP(S) không credentials |
| Website | `site.logo_media_id` | ID ảnh dạng string hoặc null |
| Địa phương | `site.locale`, `site.timezone` | vi/en; múi giờ IANA |
| Bán hàng | `shop.country`, `shop.currency` | Danh mục ISO quốc gia/tiền tệ; chuẩn hóa chữ hoa |
| Đơn vị | `shop.weight_unit`, `shop.dimension_unit` | kg/g/lb/oz; mm/cm/m/in/yd |
| Liên hệ | `shop.phone`, `shop.email` | String 40/254 ký tự; cho phép rỗng |
| Liên hệ | `shop.address` | Object đủ các trường bên dưới |
| Nhận diện | `site.favicon_media_id` | ID ảnh dạng string hoặc null |
| Nhận diện | `shop.business_name`, `shop.tax_code` | String 255/50 ký tự; mã thuế giữ số 0 đầu |
| Tương thích | `comments.enabled` | Boolean |

`shop.address` thay toàn bộ object:

```json
{
  "address_line": "123 Nguyễn Trãi",
  "address_line_2": "",
  "ward": "",
  "province": "Hồ Chí Minh",
  "country_code": "VN",
  "postal_code": ""
}
```

Giới hạn ký tự tương ứng: 500, 500, 150, 150, 2, 20. Không chấp nhận key thừa.
String được trim; không chấp nhận ký tự điều khiển. Chỉ ID media được nhận null.
Logo/favicon phải là ảnh active chưa xóa; gỡ tham chiếu trước khi xóa media (nếu không DELETE media trả 409).
Ảnh đã chọn có thể đọc qua `/api/media/{id}` và `/api/media/{id}/file` công khai.

GET list/public trả object key → giá trị; GET một key giữ `{ "key": "…", "data": … }`.
Thiếu key dùng mặc định, riêng tên/URL chưa cấu hình trả null; GET không ghi database.
Admin giữ dữ liệu cũ không hợp lệ để sửa; `schema` trả mảng metadata gồm `key`, `group`, `kind`,
`max_length`, `choices`, `default`, `public`, `editable`, `required`, `constraints`, `configured`, `valid`, `error`.
Public bỏ key sai; chỉ trả các key công khai có trong catalog, không lộ `installation.*` hoặc secrets.
Thông tin liên hệ/doanh nghiệp thuộc cấu hình công khai của shop.

Ví dụ batch:

```http
PATCH /api/admin/settings
Content-Type: application/json
Authorization: Bearer <token>

{"settings":{"site.name":"TSP Print","shop.currency":"VND"}}
```

Phản hồi: `{"settings":{"site.name":"TSP Print","shop.currency":"VND"}}`.
Batch atomic, tối đa 32 KiB, từ chối key trùng lặp trong JSON và key không được hỗ trợ.
Lỗi validation trả HTTP 400 với `error.errors` là mảng `{ key, code, message }`; không ghi trường nào.
JSON sai cấu trúc/kiểu envelope trả lỗi BAD_REQUEST chung.
GET key lạ trả 404; PATCH key lạ/nhóm lạ trả 400; thiếu token 401, thiếu quyền 403.
Thay đổi tiền tệ/đơn vị không quy đổi sản phẩm hay đơn hàng lịch sử. Ghi cuối cùng có hiệu lực.

### Comments

| Method | Path | Profile | Quyền/xác thực | Body | Query |
|---|---|---|---|---|---|
| POST | `/api/posts/{id}/comments` | blog+shop | Bearer; xem policy miền | comments_Comment | — |
| GET | `/api/posts/{id}/comments` | blog+shop | Public | — | page: integer, per_page: integer |
| GET | `/api/me/comments/{id}` | blog+shop | Self + bearer | — | — |
| PATCH | `/api/me/comments/{id}` | blog+shop | Self + bearer | comments_Comment | — |
| DELETE | `/api/me/comments/{id}` | blog+shop | Self + bearer | — | — |
| GET | `/api/admin/comments` | blog+shop | comments.manage | — | page: integer, per_page: integer |
| GET | `/api/admin/comments/{id}/metadata` | blog+shop | comments.manage | — | — |
| PATCH | `/api/admin/comments/{id}/metadata` | blog+shop | comments.manage | object theo allowlist | — |
| GET | `/api/admin/comments/{id}` | blog+shop | comments.manage | — | — |
| PATCH | `/api/admin/comments/{id}` | blog+shop | comments.manage | comments_Moderation | — |
| DELETE | `/api/admin/comments/{id}` | blog+shop | comments.manage | — | — |

### Catalog, variants, brands và product content

| Method | Path | Profile | Quyền/xác thực | Body | Query |
|---|---|---|---|---|---|
| POST | `/api/admin/products/{id}/variants/{variant}/activate` | shop | products.update | — | — |
| GET | `/api/admin/products/{id}/variants/{variant}/meta` | shop | products.view | — | — |
| PATCH | `/api/admin/products/{id}/variants/{variant}/meta` | shop | products.update | object theo allowlist | — |
| GET | `/api/admin/products` | shop | products.view | — | page: integer, per_page: integer |
| POST | `/api/admin/products` | shop | products.create | catalog_NewProduct | — |
| GET | `/api/admin/products/{id}` | shop | products.view | — | — |
| PATCH | `/api/admin/products/{id}` | shop | products.update | object theo allowlist | — |
| DELETE | `/api/admin/products/{id}` | shop | products.delete | — | — |
| POST | `/api/admin/products/{id}/restore` | shop | products.update | — | — |
| GET | `/api/admin/products/{id}/meta` | shop | products.view | — | — |
| PATCH | `/api/admin/products/{id}/meta` | shop | products.update | object theo allowlist | — |
| GET | `/api/admin/products/{id}/variants` | shop | products.view | — | — |
| POST | `/api/admin/products/{id}/variants` | shop | products.update | catalog_Variant | — |
| GET | `/api/admin/products/{id}/variants/{variant}` | shop | products.view | — | — |
| PUT | `/api/admin/products/{id}/variants/{variant}` | shop | products.update | catalog_Variant | — |
| DELETE | `/api/admin/products/{id}/variants/{variant}` | shop | products.delete | — | — |
| GET | `/api/admin/product-brands` | shop | products.view | — | page: integer, per_page: integer |
| POST | `/api/admin/product-brands` | shop | products.create | catalog_Brand | — |
| GET | `/api/admin/product-brands/{id}` | shop | products.view | — | — |
| PUT | `/api/admin/product-brands/{id}` | shop | products.update | catalog_Brand | — |
| DELETE | `/api/admin/product-brands/{id}` | shop | products.delete | — | — |
| GET | `/api/products` | shop | Public | — | page: integer, per_page: integer |
| GET | `/api/products/{id}` | shop | Public | — | — |
| GET | `/api/admin/products/{id}/content/{language}` | shop | products.view | — | — |
| PUT | `/api/admin/products/{id}/content/{language}` | shop | products.update | cms_WriteContent | — |
| GET | `/api/admin/products/{id}/content/{language}/versions` | shop | products.view | — | page: integer, per_page: integer |
| GET | `/api/admin/products/{id}/content/{language}/versions/{version}` | shop | products.view | — | — |
| POST | `/api/admin/products/{id}/content/{language}/versions/{version}/restore` | shop | products.update | catalog_Restore | — |

### Attributes và selections

`product_attributes` là bảng duy nhất cho thuộc tính cha và giá trị con. `parent_id = null` là cha; `parent_id` có giá trị là con. Frontend chỉ dùng CRUD node dưới đây; không dùng các route `/values`.

| Method | Path | Profile | Quyền/xác thực | Body | Query |
|---|---|---|---|---|---|
| GET | `/api/admin/attributes` | shop | products.view | — | page: integer, per_page: integer, parent_id: string (optional) |
| POST | `/api/admin/attributes` | shop | products.update | attributes_Attribute | — |
| GET | `/api/admin/attributes/{id}` | shop | products.view | — | — |
| PUT | `/api/admin/attributes/{id}` | shop | products.update | attributes_Attribute | — |
| DELETE | `/api/admin/attributes/{id}` | shop | products.update | — | — |
| GET | `/api/admin/products/{id}/attributes` | shop | products.view | — | — |
| PUT | `/api/admin/products/{id}/attributes` | shop | products.update | attributes_Assignments | — |
| GET | `/api/admin/products/{id}/variants/{variant}/attributes` | shop | products.view | — | — |
| PUT | `/api/admin/products/{id}/variants/{variant}/attributes` | shop | products.update | attributes_Selections | — |

### Orders, payments, shipping, refunds

| Method | Path | Profile | Quyền/xác thực | Body | Query |
|---|---|---|---|---|---|
| GET | `/api/admin/orders` | shop | orders.view | — | page: integer, per_page: integer, status: draft/pending/processing/paid/completed/cancelled/refunded/failed |
| GET | `/api/admin/orders/stats` | shop | orders.view | — | — |
| POST | `/api/admin/orders` | shop | orders.manage | orders_NewOrder | — |
| GET | `/api/admin/orders/{id}` | shop | orders.view | — | — |
| POST | `/api/admin/orders/{id}/transition` | shop | orders.manage | orders_Transition | — |
| GET | `/api/admin/orders/{id}/notes` | shop | orders.view | — | page: integer, per_page: integer |
| POST | `/api/admin/orders/{id}/notes` | shop | orders.manage | orders_Note | — |
| GET | `/api/admin/orders/{id}/payments` | shop | orders.view | — | page: integer, per_page: integer |
| POST | `/api/admin/orders/{id}/payments` | shop | payments.manage | orders_Payment | — |
| GET | `/api/admin/orders/{id}/shipments` | shop | orders.view | — | page: integer, per_page: integer |
| POST | `/api/admin/orders/{id}/shipments` | shop | shipments.manage | orders_Shipment | — |
| GET | `/api/admin/orders/{id}/refunds` | shop | orders.view | — | page: integer, per_page: integer |
| POST | `/api/admin/orders/{id}/refunds` | shop | refunds.manage | orders_Refund | — |
| GET | `/api/admin/orders/{id}/items` | shop | orders.view | — | page: integer, per_page: integer |
| POST | `/api/admin/orders/{id}/items` | shop | orders.manage | orders_Item | — |
| GET | `/api/admin/orders/{id}/addresses` | shop | orders.view | — | page: integer, per_page: integer |
| GET | `/api/admin/orders/{id}/adjustments` | shop | orders.view | — | page: integer, per_page: integer |
| POST | `/api/admin/orders/{id}/adjustments` | shop | orders.manage | object theo allowlist | — |
| GET | `/api/admin/orders/{id}/coupons` | shop | orders.view | — | page: integer, per_page: integer |
| POST | `/api/admin/orders/{id}/coupons` | shop | orders.manage | object theo allowlist | — |
| PUT | `/api/admin/orders/{id}/addresses/{kind}` | shop | orders.manage | object theo allowlist | — |
| PATCH | `/api/admin/orders/{id}/items/{item}` | shop | orders.manage | orders_Quantity | — |
| DELETE | `/api/admin/orders/{id}/items/{item}` | shop | orders.manage | — | — |
| GET | `/api/admin/orders/{id}/refunds/{refund}/items` | shop | orders.view | — | page: integer, per_page: integer |
| DELETE | `/api/admin/orders/{id}/adjustments/{child}` | shop | orders.manage | — | — |
| DELETE | `/api/admin/orders/{id}/coupons/{child}` | shop | orders.manage | — | — |
| POST | `/api/admin/orders/{id}/shipments/{shipment}/transition` | shop | shipments.manage | orders_Transition | — |

Các trường tiền và `quantity` của API orders trả chuỗi thập phân chính xác, bỏ số 0 thừa sau dấu chấm: `"150000.0000"` → `"150000"`, `"12.5000"` → `"12.5"`. Giá trị có phần lẻ được giữ nguyên; không đổi sang số thực JSON.

Đơn giá `unit_price` là giá trước giảm giá và thuế. Với dòng import cũ có `unit_price = NULL`, API tính từ `subtotal_amount / quantity`, làm tròn tối đa 4 chữ số thập phân. Không dùng giá hiện tại của sản phẩm. Import mới ghi trực tiếp đơn giá này.

Đơn giá mỗi dòng là `unit_price`, trả trong `items` của `GET /api/admin/orders/{id}` và trong danh sách `GET /api/admin/orders/{id}/items`. Danh sách đơn hàng `GET /api/admin/orders` chỉ trả header và tổng tiền, không chứa dòng hàng. Ví dụ dòng hàng:

```json
{
  "id": "14",
  "product_name": "Sản phẩm mẫu",
  "quantity": "2",
  "unit_price": "150000",
  "subtotal_amount": "300000",
  "discount_amount": "0",
  "tax_amount": "0",
  "line_total": "300000"
}
```

Order list/detail trả thêm `first_name`, `last_name` và `order_date`. Tên ưu tiên billing snapshot trong `order_addresses`; nếu thiếu thì dùng `user_profiles`. Không có dữ liệu trả `null`. `order_date` là thời điểm đặt hàng (`placed_at`) ở định dạng ISO-8601.
| GET | `/api/me/orders` | shop | Self + bearer | — | page: integer, per_page: integer |
| GET | `/api/me/orders/{id}` | shop | Self + bearer | — | — |
| POST | `/api/me/orders/{id}/cancel` | shop | Self + bearer | orders_Transition | — |

### Migration observability

| Method | Path | Profile | Quyền/xác thực | Body | Query |
|---|---|---|---|---|---|
| GET | `/api/admin/migrations/{resource}` | blog+shop | migration.reports.view | — | page: integer, per_page: integer |

### Authentication

| Method | Path | Profile | Quyền/xác thực | Body | Query |
|---|---|---|---|---|---|
| POST | `/api/auth/login` | blog+shop | Public | auth_LoginRequest | — |
| POST | `/api/auth/register` | blog+shop | Public | auth_RegisterRequest | — |
| POST | `/api/auth/refresh` | blog+shop | Refresh token trong body | auth_RefreshTokenRequest | — |
| POST | `/api/auth/logout` | blog+shop | Refresh token trong body | auth_RefreshTokenRequest | — |
| POST | `/api/auth/logout-all` | blog+shop | Refresh token trong body | auth_RefreshTokenRequest | — |

### Health

| Method | Path | Profile | Quyền/xác thực | Body | Query |
|---|---|---|---|---|---|
| GET | `/api/health` | blog+shop | Public | — | — |
| GET | `/api/health/live` | blog+shop | Public | — | — |
| GET | `/api/health/ready` | blog+shop | Public | — | — |

Endpoint bổ sung: `GET /api/openapi.json` (public, blog+shop), trả tài liệu OpenAPI nhúng trong binary. Debug builds có endpoint kiểm tra lỗi và `/api/admin/example`; không dùng chúng làm API production.

## 6. Schema request typed

Các trường dưới được đối chiếu từ DTO/OpenAPI. “Không bắt buộc” chỉ mô tả có thể omit theo DTO; validator vẫn có thể yêu cầu theo nghiệp vụ (ví dụ SKU/price khi tạo simple). Null chỉ dùng khi schema/handler cho phép; không suy ra mọi optional đều có ý nghĩa clear.


### `accounts_AccountPatch`

| Field | Kiểu JSON | Bắt buộc |
|---|---|---|
| `username` | string / null | Không |
| `email` | string / null | Không |
| `is_active` | boolean / null | Không |
| `account_status` | string / null | Không |

### `accounts_CreateUser`

| Field | Kiểu JSON | Bắt buộc |
|---|---|---|
| `username` | string | Có |
| `email` | string | Có |
| `password` | string | Có |

### `accounts_PasswordChange`

| Field | Kiểu JSON | Bắt buộc |
|---|---|---|
| `current_password` | string | Có |
| `new_password` | string | Có |

### `accounts_PermissionAssignments`

| Field | Kiểu JSON | Bắt buộc |
|---|---|---|
| `permission_keys` | array<string> | Có |

### `accounts_RoleAssignments`

| Field | Kiểu JSON | Bắt buộc |
|---|---|---|
| `role_ids` | array<string> | Có |

### `accounts_RoleInput`

| Field | Kiểu JSON | Bắt buộc |
|---|---|---|
| `role_key` | string | Có |
| `name` | string | Có |
| `description` | string | Có; không có mô tả dùng chuỗi rỗng `""` |

### `attributes_Assignment`

| Field | Kiểu JSON | Bắt buộc |
|---|---|---|
| `attribute_id` | string | Có |
| `sort_order` | integer / null | Không |
| `is_visible` | boolean / null | Không |
| `is_variation` | boolean / null | Không |
| `value_ids` | array<string> | Có |
| `default_value_id` | string / null | Không |

### `attributes_Assignments`

| Field | Kiểu JSON | Bắt buộc |
|---|---|---|
| `attributes` | array<attributes_Assignment> | Có |

### `attributes_Attribute`

| Field | Kiểu JSON | Bắt buộc |
|---|---|---|
| `parent_id` | string / null | Có; `null` nếu là cha |
| `code` | string / null | Không; chỉ tương thích dữ liệu cũ |
| `name` | string | Có |
| `slug` | string | Có; duy nhất toàn bảng |
| `description` | string | Có; không có mô tả dùng `""` |
| `input_type` | string / null | Không |
| `sort_by` | string / null | Không |
| `is_public` | boolean / null | Không |
| `status` | string / null | Không |
| `scope_product_id` | string / null | Không |

`POST /api/admin/attributes` và `PUT /api/admin/attributes/{id}` dùng cùng payload cho cả cha và con. Node cha đặt `parent_id: null`; node con đặt `parent_id` là ID cha. `code` không do frontend gửi. GET không có `parent_id` trả node cha; GET với `parent_id=<id>` trả các node con của cha đó.

Ví dụ cha:

```json
{"parent_id":null,"name":"Kích thước","slug":"kich-thuoc","description":"","input_type":"select","sort_order":0,"is_public":true,"is_variation":true,"status":"active"}
```

Ví dụ con:

```json
{"parent_id":"13","name":"6 x 24 (cm)","slug":"6cm-x-24cm","description":"","sort_order":0,"status":"active"}
```

### `attributes_Selection`

| Field | Kiểu JSON | Bắt buộc |
|---|---|---|
| `attribute_id` | string | Có |
| `selection_mode` | string | Có |
| `value_id` | string / null | Không |

### `attributes_Selections`

| Field | Kiểu JSON | Bắt buộc |
|---|---|---|
| `attributes` | array<attributes_Selection> | Có |

### `auth_LoginRequest`

| Field | Kiểu JSON | Bắt buộc |
|---|---|---|
| `username` | string | Có |
| `password` | string | Có |

### `auth_RefreshTokenRequest`

| Field | Kiểu JSON | Bắt buộc |
|---|---|---|
| `refresh_token` | string | Có |

### `auth_RegisterRequest`

| Field | Kiểu JSON | Bắt buộc |
|---|---|---|
| `username` | string | Có |
| `email` | string | Có |
| `password` | string | Có |
| `full_name` | string / null | Không |
| `phone` | string / null | Không |

### `catalog_Brand`

| Field | Kiểu JSON | Bắt buộc |
|---|---|---|
| `name` | string | Có |
| `slug` | string | Có |
| `description` | string / null | Không |
| `status` | string / null | Không |

### `catalog_NewProduct`

| Field | Kiểu JSON | Bắt buộc |
|---|---|---|
| `product_code` | string | Có |
| `name` | string | Có |
| `slug` | string | Có |
| `product_type` | string | Có |
| `description` | string / null | Không |
| `brand_id` | integer / null | Không |
| `status` | string | Có |
| `visibility` | string | Có |
| `is_featured` | boolean | Có |

### `catalog_Restore`

| Field | Kiểu JSON | Bắt buộc |
|---|---|---|
| `expected_version` | integer | Có |

### `catalog_Variant`

| Field | Kiểu JSON | Bắt buộc |
|---|---|---|
| `sku` | string | Có |
| `variant_name` | string | Có |
| `price` | string | Có |
| `regular_price` | string / null | Không |
| `sale_price` | string / null | Không |
| `sale_starts_at` | string / null | Không |
| `sale_ends_at` | string / null | Không |
| `currency` | string / null | Không |
| `cost_price` | string / null | Không |

### `cms_NewPost`

| Field | Kiểu JSON | Bắt buộc |
|---|---|---|
| `content_type` | string | Có |
| `title` | string | Có |
| `slug` | string | Có |
| `parent_id` | string / null | Không |
| `featured_image_id` | string / null | Không |
| `language` | string / null | Không |
| `excerpt` | string / null | Không |
| `body` | string / null | Không |

### `cms_Restore`

| Field | Kiểu JSON | Bắt buộc |
|---|---|---|
| `expected_version` | integer | Có |

### `cms_WriteContent`

| Field | Kiểu JSON | Bắt buộc |
|---|---|---|
| `expected_version` | integer | Có |
| `excerpt` | string / null | Không |
| `body` | string / null | Không |
| `change_note` | string / null | Không |

### `comments_Comment`

| Field | Kiểu JSON | Bắt buộc |
|---|---|---|
| `content` | string | Có |
| `parent_id` | string / null | Không |

### `comments_Moderation`

| Field | Kiểu JSON | Bắt buộc |
|---|---|---|
| `status` | string | Có |

### `orders_Item`

| Field | Kiểu JSON | Bắt buộc |
|---|---|---|
| `variant_id` | string | Có |
| `quantity` | string | Có |

### `orders_NewOrder`

| Field | Kiểu JSON | Bắt buộc |
|---|---|---|
| `request_id` | string | Có |
| `user_id` | string / null | Không |
| `customer_email` | string / null | Không |
| `currency_code` | string | Có |
| `items` | array<orders_Item> | Có |
| `customer_note` | string / null | Không |

### `orders_Note`

| Field | Kiểu JSON | Bắt buộc |
|---|---|---|
| `content` | string | Có |
| `is_customer_visible` | boolean / null | Không |

### `orders_Payment`

| Field | Kiểu JSON | Bắt buộc |
|---|---|---|
| `request_id` | string | Có |
| `amount` | string | Có |
| `method_code` | string | Có |
| `method_title` | string / null | Không |

### `orders_Quantity`

| Field | Kiểu JSON | Bắt buộc |
|---|---|---|
| `quantity` | string | Có |

### `orders_Refund`

| Field | Kiểu JSON | Bắt buộc |
|---|---|---|
| `request_id` | string | Có |
| `payment_id` | string / null | Không |
| `amount` | string | Có |
| `reason` | string / null | Không |
| `items` | array<orders_RefundItem> | Có |

### `orders_RefundItem`

| Field | Kiểu JSON | Bắt buộc |
|---|---|---|
| `order_item_id` | string | Có |
| `amount` | string | Có |
| `quantity` | string / null | Không |

### `orders_Shipment`

| Field | Kiểu JSON | Bắt buộc |
|---|---|---|
| `request_id` | string | Có |
| `method_code` | string | Có |
| `carrier` | string / null | Không |
| `tracking_number` | string / null | Không |

### `orders_Transition`

| Field | Kiểu JSON | Bắt buộc |
|---|---|---|
| `expected_status` | string | Có |
| `status` | string | Có |

### `settings_Setting`

| Field | Kiểu JSON | Bắt buộc |
|---|---|---|
| `data` | JSON | Có |

### `taxonomy_Assignments`

| Field | Kiểu JSON | Bắt buộc |
|---|---|---|
| `term_ids` | array<string> | Có |

### `taxonomy_Term`

| Field | Kiểu JSON | Bắt buộc |
|---|---|---|
| `term_type` | string | Có |
| `name` | string | Có |
| `slug` | string | Có |
| `parent_id` | string / null | Không |
| `featured_image_id` | string / null | Không |
| `status` | string / null | Không |

## 7. Payload object động và giới hạn ghi

OpenAPI hiện để JSON object động generic; handler vẫn kiểm tra allowlist, kiểu, ownership và kích thước. Không gửi tùy ý các cột database.

| Resource | Field/quy tắc |
|---|---|
| Profile PATCH | `first_name`, `last_name`, `full_name`, `phone`, `customer_code`, `avatar_media_id`, `gender`, `date_of_birth`, `company_name`, `tax_number`, `website`, `bio`, `locale`, `timezone`, `nickname`, `user_nicename`, `salutation`, `company_industry`; customer_code chỉ admin |
| Address object | `address_type`, `recipient_name`, `phone`, `address_line`, `ward`, `district`, `province`, `country_code`, `postal_code`, `first_name`, `last_name`, `company_name`, `email`, `fax`, `address_line_2`, `city`; kind billing/shipping; is_default dùng command make-default theo contract handler |
| Self account PATCH | Chỉ username, ví dụ {"username":"ten-moi"}; đổi email/state qua luồng riêng |
| Product core PATCH | name, slug, status, visibility, is_featured, brand_id; không sửa product_code/type/giá trực tiếp qua payload này |
| Post metadata PATCH | title, slug, parent_id, featured_image_id, visibility(public/private); status đổi qua publish/unpublish/trash/restore |
| Product metadata PATCH | tax_status, tax_class, weight, length, width, height, weight_unit, dimension_unit, upsell_product_ids, crosssell_product_ids, feature_image_id, image_library |
| SEO PUT | meta_title, meta_description, focus_keywords, canonical_url, robots, advanced_robots, og_title/description/image_id/image_url, twitter_card/title/description/image_id/image_url, schema_data. Không nhận source_metadata/provenance để sửa |
| Settings PATCH | site.name, site.description, site.url, site.logo_media_id, site.locale, site.timezone, comments.enabled; body {"data": giá_trị_JSON}; ví dụ comments.enabled dùng {"data":true}, không phải key/value tự do |
| Comment metadata PATCH | Chỉ moderation_reason theo allowlist hiện hành; không nhận mọi commentmeta WordPress |

Các writer object chưa liệt kê đầy đủ field ở bảng này phải đối chiếu handler đi kèm; chưa có JSON Schema đầy đủ cho mọi object động. Tài liệu không cấp quyền ghi một field chỉ vì field đó có trong bảng SQL.

## 8. Response và xử lý lỗi

Không có wrapper success thống nhất cho mọi response thành công. DTO/object/mảng/Page phụ thuộc endpoint; DELETE/logout có thể trả 204 không body. Dùng HTTP status trước khi parse JSON; không gọi `jq` trên body rỗng. Các response trong OpenAPI còn generic; danh sách 200/201/204 sinh tự động không phải cam kết mọi POST luôn 201 hay mọi DELETE luôn 204.

| HTTP | Ý nghĩa |
|---|---|
| 2xx | Thành công; có thể không có body |
| 400 | Payload/query/kiểu/giá trị không hợp lệ |
| 401 | Thiếu, hết hạn hoặc credential/token không hợp lệ |
| 403 | Không đủ quyền hoặc trạng thái tài khoản không được phép |
| 404 | Không có tài nguyên, không public, sai profile hoặc route không tồn tại |
| 409 | Unique conflict, expected_version/status cũ, quan hệ hoặc nghiệp vụ xung đột |
| 500 | Lỗi nội bộ; xem log bằng x-request-id, không retry ghi tài chính với ID mới tùy ý |

AppError thông thường trả:

```json
{"success":false,"error":{"code":"BAD_REQUEST","message":"..."}}
```

Các code: BAD_REQUEST, UNAUTHORIZED, FORBIDDEN, NOT_FOUND, CONFLICT, INTERNAL_SERVER_ERROR. `request_id` trong JSON là optional; dùng header `x-request-id` nếu có. Router fallback 404 và một số extractor/framework errors có thể không trả cùng JSON shape; route sai có thể body rỗng.

Ví dụ response content hiện hành:

```json
{"id":"10","entity_type":"post","relation_id":"123","language_code":"vi","excerpt":"Tóm tắt","body":"<p>Nội dung</p>","body_format":"html","content_hash":null,"word_count":2,"reading_time_seconds":1,"version":1,"is_current":true,"created_by":"1","change_note":null}
```

Đây là ví dụ hình dạng, không phải số hash/số từ do server cam kết cho nội dung mẫu. Response aggregate khác cần xem thực tế và DTO trước khi tạo client strict.

## 9. Chẩn đoán thường gặp

| Hiện tượng | Kiểm tra |
|---|---|
| GET /api/posts trả items rỗng | Đúng site/database/port chưa; bản ghi có content_type post, published/public và chưa xóa không; dùng admin list để đối chiếu |
| HTTP 404 body rỗng | Đúng port/binary mới/path/profile chưa; không mặc định là hết token |
| Admin có token vẫn 403 | Role/permission từ DB và trạng thái account; token của site này không dùng cho site khác |
| Content update 409 | Đọc bản hiện hành, lấy version mới; không tự ghi đè thay đổi của người khác |
| Media có metadata nhưng file 404 | File đã copy/upload local chưa; storage_path hợp lệ và ảnh có public reference chưa |
| Variant activate/publish lỗi | Allowed values, exact/any selection và trạng thái attribute/value có hợp lệ không |
| Collection không nhận filter | Chỉ gửi query được route khai báo; không giả định search/sort/filter dùng chung |
| Có table nhưng không có route CRUD | Xem phạm vi dưới; bảng nội bộ/financial không được expose CRUD SQL tự do |

## 10. Phạm vi chưa hỗ trợ đầy đủ

- OpenAPI response schema đầy đủ cho từng aggregate và schema object động; filter/search/sort và ETag không đồng đều.
- Forgot/reset password, email verification/change flow có mail adapter, MFA, device session metadata.
- Media replace file và tự động reconcile orphan/crash; không tự fetch file WP chỉ nhờ source_url.
- CMS scheduler, frontend slug resolver đa ngôn ngữ đầy đủ, guest comments/anti-spam, quyền editorial chi tiết.
- Cart/checkout sessions, inventory, coupon/promotion engine, reviews rating tổng hợp, notification/outbox chưa được khẳng định trong bộ route này. Legacy source còn trong repo không có nghĩa route đó đang mount.
- Orders chưa có tự tính thuế, shipping quote, carrier integration, gateway/webhook/void, partial shipment hoặc invoice engine. Financial records không có generic PUT/DELETE tự do.
- Không có HTTP import WP, sửa identity mapping hay SQLx history; migration reports chỉ là summaries, không full export/detail workflow.
- Profile blog có thể mount route SEO/comments dùng kind/entity nhưng khả năng truy cập vẫn phụ thuộc schema và validator; không suy ra blog có catalog API.

## 11. Đối chiếu source và kiểm thử

Nguồn chính: `src/server/router.rs`, route/handler/DTO/service của từng module và `src/server/openapi.json`. Tài liệu cũ `api-crud-audit.md`, `api-crud-completion-plan.md`, `api-crud-implementation.md` dùng tham khảo lịch sử, không dùng các mốc kiểm thử cũ làm bằng chứng production hiện tại.

```bash
# Kiểm tra inventory không lệch route/request schema hiện tại
python3 scripts/api_contract.py --check

# Tải contract của binary đang thực sự chạy
curl --fail-with-body -sS "$BASE_URL/api/openapi.json" > /tmp/webshop-openapi.json

# Smoke read-only
curl -i "$BASE_URL/api/health/live"
curl -i "$BASE_URL/api/health/ready"
curl -i "$BASE_URL/api/posts"
curl -i -H "Authorization: Bearer $ACCESS_TOKEN" "$BASE_URL/api/me"
```

HTTP acceptance test đầy đủ dùng router thật và MariaDB tạm, có ghi/xóa dữ liệu test. Chỉ chạy bằng socket/UPLOADS_DIR disposable theo `tests/api_crud.rs` và `releases/preflight.py`, không trỏ tới production. Kiểm tra route inventory không thay thế test SQL, ownership, permission, concurrent writes và transaction rollback.

Lần viết tài liệu này chỉ chạy kiểm tra contract và đối chiếu code; không khẳng định đã gọi đủ 172 thao tác trên production.


## Định dạng số và tiền tệ

| Nhóm | Key | Kiểu | Giá trị | Mặc định |
|---|---|---|---|---|
| units | `shop.thousand_separator` | string | `"."`, `","`, `" "` hoặc `""` để tắt phân nhóm | `"."` |
| units | `shop.decimal_separator` | string | `"."` hoặc `","` | `","` |
| commerce | `shop.number_of_decimals` | integer | 0 đến 4, không gửi chuỗi | `0` |
| commerce | `shop.currency_position` | string | `left`, `right`, `left_space`, `right_space` | `right_space` |

Hai dấu phân cách không được trùng nhau. Khi đổi chỗ dấu, gửi hai key cùng batch;
backend cũng kiểm tra thay đổi một key với key còn lại đã lưu. Khoảng trắng phân nhóm được giữ nguyên.
Vị trí ký hiệu: `left` → `₫1.000`, `right` → `1.000₫`, `left_space` → `₫ 1.000`, `right_space` → `1.000 ₫`.
Đây là tùy chọn hiển thị: không thay đổi số tiền trong database hoặc định dạng decimal chính xác của API.
Frontend lấy cấu hình công khai để format số tiền; không gửi số có dấu phân nhóm vào API ghi tiền.

```http
PATCH /api/admin/settings
Content-Type: application/json

{"settings":{"shop.thousand_separator":".","shop.decimal_separator":",","shop.number_of_decimals":2,"shop.currency_position":"right_space"}}
```

Ví dụ `1234.5` hiển thị `1.234,50 ₫` với cấu hình trên.
CLI: `webshop settings set shop.number_of_decimals --json 2`,
`webshop settings set shop.currency_position --value right_space`.

### Đếm bài viết theo trạng thái

`GET /api/admin/posts/status/counts?content_type=post` trả về tổng số bản ghi CMS theo trạng thái cho dashboard. `draft`, `published` và các trạng thái lưu trong `posts.status` được đếm riêng; bản ghi xoá mềm được gom vào `deleted`. Không có dữ liệu ở một bucket thì UI coi là `0`.

Ví dụ:

```json
{"content_type":"post","total":27,"by_status":{"draft":12,"published":14,"deleted":1}}
```
