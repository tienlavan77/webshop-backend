# Kế hoạch thiết lập backend bằng `webshop install`

Trạng thái: kế hoạch, chưa triển khai lệnh. Áp dụng cho một website và một
database Webshop. Thống nhất với [kế hoạch release/update](release-update-plan.md).

## 1. Mục tiêu và phạm vi

Viết bằng Rust, tích hợp trong binary CLI `webshop`. Sau khi cài binary vào PATH,
người vận hành chạy `webshop install` để cấu hình backend lần đầu. VPS không cần
Rust/Cargo khi dùng binary phát hành sẵn.

Tách hai công việc:

- Bootstrap Bash: tải và xác minh bản phát hành, bố trí thư mục, tạo service user,
  thiết lập PATH và unit systemd theo kế hoạch release.
- `webshop install`: thu thập cấu hình, kiểm tra kết nối, chạy migrations, tạo
  quản trị viên và lưu cấu hình website. Không tự cài MariaDB hoặc reverse proxy.

Chỉ khởi động service sau khi thiết lập hoàn tất. Cập nhật phiên bản sau này dùng
`webshop update`; không chạy lại install để nâng cấp.

## 2. Thông tin cần thu thập

| Nhóm | Thông tin | Mặc định / cách xử lý | Nơi lưu |
|---|---|---|---|
| Đường dẫn | install_root, file môi trường, uploads, backups | Đường dẫn tuyệt đối; ví dụ `/home/data/webshop` | Bootstrap/update config |
| Database | host, port, database, username, password | `127.0.0.1`, `3306`; tài khoản/database đã được cấp trước | File môi trường |
| Website | tên, mô tả ngắn, URL chính thức | URL HTTP(S); production ưu tiên HTTPS | `settings` |
| Địa phương | ngôn ngữ, múi giờ | `vi`, `Asia/Ho_Chi_Minh` | `settings` |
| Cửa hàng | quốc gia, tiền tệ, đơn vị khối lượng/kích thước | `VN`, `VND`, `kg`, `cm` | `settings` |
| Backend | bind host, port, danh sách origin frontend | `127.0.0.1`, `8080`; xác nhận cổng không trùng | File môi trường |
| Admin | username, email, password nhập hai lần | Bắt buộc; kiểm tra chính sách mật khẩu hiện tại | `users`, `user_roles` |
| Hồ sơ admin | first_name, last_name, tên hiển thị | Theo schema thực tế của `user_profiles` | `user_profiles` |
| Media | thư mục upload, URL public | Uploads ngoài thư mục release; không mất khi update | Môi trường / `settings` |
| Email tùy chọn | SMTP host/port, TLS mode, username/password, sender email/name | Có thể bỏ qua và cấu hình sau | Secrets trong môi trường; sender trong `settings` |

Không thu thập thông tin thanh toán/vận chuyển chi tiết ở bước đầu. Không tự
import WordPress trong install. JWT signing secret dùng bộ sinh ngẫu nhiên an
toàn của hệ điều hành; cấu hình issuer/audience theo cơ chế auth hiện tại.

## 3. Quy ước bảng settings

Giữ bảng `settings` đã thiết kế: mỗi key duy nhất là một dòng, `data` chứa giá trị
JSON có kiểu. Không thêm website_id hoặc bảng singleton cấu hình.

| Key dự kiến | Kiểu JSON | Ý nghĩa |
|---|---|---|
| `site.name` | string | Tên website |
| `site.description` | string | Mô tả ngắn |
| `site.url` | string | URL chính thức |
| `site.locale` | string | Ngôn ngữ mặc định |
| `site.timezone` | string | Múi giờ IANA |
| `shop.country` | string | Quốc gia |
| `shop.currency` | string | Tiền tệ |
| `shop.weight_unit` | string | Đơn vị khối lượng |
| `shop.dimension_unit` | string | Đơn vị kích thước |
| `media.public_url` | string | URL public của media |
| `mail.sender_email` | string | Địa chỉ gửi, khi cấu hình email |
| `mail.sender_name` | string | Tên người gửi |
| `installation.completed_at` | string | Thời điểm hoàn tất UTC, ghi trong transaction cuối |

Tên key phải thống nhất với consumer khi triển khai. Không coi URL frontend,
URL API và URL media là cùng một giá trị. Không lưu mật khẩu DB/SMTP hoặc JWT
secret trong settings. Public settings API về sau phải dùng danh sách key cho phép.

## 4. Giao diện CLI dự kiến

```bash
webshop install
webshop install --config /home/data/webshop/shared/webshop.env
webshop install --config /home/data/webshop/shared/webshop.env --check
webshop install --config /home/data/webshop/shared/webshop.env --resume
```

Đây là cú pháp thiết kế, chưa phải lệnh đã hỗ trợ. `--config` phải dùng cùng quy
ước toàn CLI/server/updater; xác định vị trí flag sau khi đối chiếu parser hiện tại.

- Mặc định chạy tương tác, nhập bí mật ẩn và hiển thị bản xem lại đã che secrets.
- `--check` kiểm tra cấu hình, quyền và trạng thái DB; không ghi file, tạo bảng,
  tạo user hoặc gửi email thử. Trường nào thiếu thì báo rõ.
- `--resume` tiếp tục lần cài đang dở, xác minh journal và trạng thái thực tế.
- Không nhận mật khẩu qua argv. Chưa triển khai chế độ unattended trong đợt đầu;
  nếu không có TTY thì báo rõ thay vì chờ nhập vô hạn.
- Không chọn `.env` từ working directory trong production. Dùng đường dẫn tường
  minh hoặc bootstrap config đáng tin cậy; dev mode phải được phân biệt rõ.

## 5. Trình tự thực hiện

1. Đọc đường dẫn/cấu hình bootstrap; khóa độc quyền install/update và kiểm tra
   trạng thái dịch vụ. Install lần đầu yêu cầu server/worker chưa nhận traffic.
2. Xác định trạng thái: database trống, cài đang dở, đã hoàn tất hoặc schema đã tồn
   tại ngoài luồng installer. Nếu hoàn tất thì dừng, không ghi đè. DB đã có dữ
   liệu nhưng thiếu marker cần quy trình nhận quản lý riêng, không tự coi là mới.
3. Thu thập và validate input: URL/origin, timezone, locale/currency/unit được hỗ
   trợ, port, email, username, chính sách mật khẩu và các đường dẫn.
4. Kết nối DB bằng SQLx options/bộ dựng URL chuẩn; không ghép credentials bằng
   chuỗi thủ công. Password có `$`, `@`, `:`, `#`, `%`, dấu nháy phải round-trip
   đúng qua file môi trường và loader production. Không shell-evaluate file này.
5. Kiểm tra quyền DB cần cho migrations và runtime, schema SQLx/checksum, dung
   lượng và quyền thư mục. Không tự CREATE DATABASE hoặc nâng quyền tài khoản.
6. Hiển thị bản tổng hợp đã che secrets; người vận hành xác nhận trước khi ghi.
7. Ghi cấu hình/journal nguyên tử với quyền tối thiểu. Dùng định dạng writer
   tương thích loader thực tế, không dùng shell interpolation. Giữ JWT secret
   đã tạo khi resume. Không ghi đè file cấu hình sẵn có nếu chưa được xác nhận.
8. Chạy migrator hiện có. Không sửa checksum hoặc xóa `_sqlx_migrations` để vượt
   lỗi. Ghi trạng thái thành công/thất bại và migration liên quan.
9. Trong một transaction nghiệp vụ: bảo đảm role admin/permissions đúng seed,
   tạo admin qua logic hash Argon2id hiện có, tạo profile và gán role, lưu settings
   và marker hoàn tất. Xung đột username/email phải dừng; không tự nâng quyền user
   đã có. Chỉ resume tài khoản đã chứng minh thuộc lần cài này.
10. Kiểm tra cấu hình và DB bằng logic dùng chung với server; đánh dấu journal
    hoàn tất. In đường dẫn cấu hình và bước khởi động dịch vụ. Readiness HTTP
    được kiểm tra sau khi service khởi động, không tuyên bố server đã chạy chỉ
    vì cài đặt DB thành công.

## 6. Lỗi, bảo mật và khả năng tiếp tục

- MariaDB DDL có implicit commit: không hứa toàn bộ install atomic. Transaction
  chỉ bao phủ phần dữ liệu nghiệp vụ; schema có thể đã tạo một phần khi lỗi.
- Journal lưu install ID, version/schema, config path và phase; không chứa
  password, JWT secret hoặc hash mật khẩu. DB marker là nguồn xác nhận hoàn tất;
  nếu crash sau DB commit nhưng trước ghi journal thì reconcile trạng thái.
- Không tự DROP database/table hoặc chạy down để xử lý lỗi. Resume chỉ chạy phần
  còn thiếu sau khi kiểm tra SQLx history; báo hướng xử lý nếu không tương thích.
- File secrets thuộc owner/group phù hợp, quyền `0600` hoặc `0640` khi service
  cần đọc qua group hạn chế; server user không được sửa release/update config.
- Phân biệt file dotenv và systemd EnvironmentFile: dùng một loader/định dạng
  được kiểm chứng, hoặc sinh file riêng tương thích. Không giả escaping giống nhau.
- Lỗi/log/report phải che credentials và dùng AppError thống nhất; không in DB
  URL có password, không log input admin password. Không tạo admin mặc định.
- Gửi email test chỉ khi người vận hành chọn rõ; bỏ qua SMTP không làm hỏng
  cài đặt nhưng phải báo các chức năng email chưa sẵn sàng.

## 7. Tổ chức code dự kiến

```text
src/cli/commands/install.rs        # adapter CLI
src/cli/install/
  mod.rs                          # điều phối và trạng thái
  input.rs                        # prompt, nhập ẩn, kiểm tra dữ liệu
  config.rs                       # đường dẫn, secrets, ghi cấu hình
  preflight.rs                    # kiểm tra chỉ đọc
  state.rs                        # lock, journal, resume
  setup.rs                        # admin/profile/role/settings transaction
```

Đối chiếu cấu trúc repo trước khi tạo file. Tái sử dụng migrator, auth/password,
RBAC, config loader và repository phù hợp; không sao chép logic nghiệp vụ vào
CLI. Bổ sung settings repository/service có validate key và kiểu dữ liệu cần
thiết. Dùng lock tương thích updater; không tạo hai cơ chế khóa độc lập.

## 8. Kiểm chứng và tiêu chí hoàn tất

- Test cấu hình round-trip với password chứa ký tự đặc biệt và Unicode; không
  rò secrets trong output, error hoặc process arguments.
- Trên MariaDB tạm: install mới tạo schema/admin/profile/role/settings đúng;
  đăng nhập admin thành công; không tạo customer guest hoặc dữ liệu WordPress.
- `--check` không mutation; chạy install lại không trùng dữ liệu; DB có dữ liệu
  ngoài installer được phát hiện và dừng.
- Mô phỏng lỗi trước/sau migrations, trong transaction và sau commit trước
  journal; resume giữ nguyên secret và không tạo admin hay settings trùng.
- Hai tiến trình install/update không được đồng thời thay đổi cùng bản cài.
- Kiểm tra trên VPS/image được hỗ trợ: dùng binary không có Rust, đường dẫn
  `/home/data/...`, service đọc đúng config, uploads ghi được, readiness đạt.
- Hoàn tất tài liệu cài mới/recovery; build hai binary cùng release, cập nhật
  bootstrap và release packaging. Chỉ khi các tiêu chí đạt mới công bố lệnh dùng
  được trên production.

## 9. Thứ tự triển khai

1. Đối chiếu CLI/config/auth/schema hiện tại, chốt contract đường dẫn/settings.
2. Làm config writer/loader, preflight, lock/journal và prompt.
3. Làm orchestration migrations và transaction admin/profile/role/settings.
4. Làm resume, kiểm thử lỗi và bảo mật trên database tạm.
5. Tích hợp bootstrap/systemd/release, smoke-test VPS và viết hướng dẫn sử dụng.

Tài liệu này chỉ lập kế hoạch. Chưa thêm command, chưa build binary, chưa chạy
migrations hoặc thay đổi database hiện tại.
