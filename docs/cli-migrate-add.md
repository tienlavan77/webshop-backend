# Cấu hình database nguồn migration

`webshop migrate` vẫn chạy migration schema Webshop. `webshop migrate add` là wizard lưu thông tin nguồn, không import dữ liệu và không chạy schema migration.

## Development

Đứng ở root backend:

```bash
cargo run --bin webshop -- migrate add
```

Nhập host (127.0.0.1), port (3306), tên database, user quản lý nguồn, prefix WordPress và password (ẩn). Thông tin không bí mật có thể truyền sẵn:

```bash
cargo run --bin webshop -- migrate add --database in_test --user tinsinhphucer --prefix shop_
```

Lệnh kiểm tra kết nối chỉ đọc và sự tồn tại users/usermeta/posts/postmeta/options theo prefix trước khi lưu. Nếu lỗi kết nối/schema, env không đổi. Không có flag password để tránh lộ trong shell history. Password Enter giữ password đã lưu; nếu chưa có thì thử password rỗng. Không áp chính sách độ mạnh mật khẩu mới cho credential nguồn có sẵn.

## Production

Đứng trong install root:

```bash
sudo ./webshop migrate add --site print
```

Lưu vào `sites/print/webshop.env`. Nếu root chỉ có một site, có thể bỏ `--site`; nếu nhiều site phải chỉ định. Khi đứng ngay thư mục site có `webshop.env`, lệnh tự dùng file đó.

Chọn file tường minh:

```bash
sudo ./webshop migrate add --env-file /home/data/sites/shop/sites/print/webshop.env
```

Thứ tự chọn file: --env-file, --site, WEBSHOP_ENV_FILE, ./webshop.env, site duy nhất trong ./sites/, cuối cùng ./.env ở development. Hai lựa chọn --site và --env-file không dùng cùng nhau. Không tự tạo thư mục site chưa install.

Chỉ WP_HOST/WP_PORT/WP_DATABASE/WP_USER/WP_PASSWORD/WP_TABLE_PREFIX được cập nhật. DATABASE_URL vẫn là database đích Webshop, không bị thay bằng nguồn. Comments và dòng cấu hình khác được giữ; dotenv trùng key/syntax không an toàn bị chặn. Password chứa dollar, quote, backslash được encode/kiểm tra round-trip bằng dotenvy, không source file bằng bash.

Env được ghi nguyên tử, fsync, giữ owner/group và quyền đọc service: 0600 hoặc 0640 nếu file cũ có group-read. Không dùng chmod 777; không in password. Nếu env đổi trong lúc wizard đang nhập, lệnh dừng để không ghi đè thay đổi của tiến trình khác.

## Sử dụng nguồn đã lưu

```bash
sudo ./webshop wp --site print --module users
sudo ./webshop wp --site print --module users --confirm
```

Hoặc:

```bash
./webshop wp --env-file /absolute/path/webshop.env --module cms
```

Không có --confirm là preflight. CLI wp dùng cùng selector env cho nguồn WP_* và cấu hình đích, không dotenv_override từ project khác. Giá trị trong file đã chọn ưu tiên hơn biến môi trường WP_* của shell; CLI --host/--port/--database/--user/--prefix vẫn ưu tiên cao nhất. Khi chưa lưu password, wp hỏi ẩn.

Hiện chỉ triển khai source-type wordpress/wp; đây là nền cho nguồn khác trong tương lai, chưa giả nhận có transformer/importer cho mọi loại database. Mỗi file env lưu một nguồn WordPress đang hoạt động. Chạy migrate add lại để thay nguồn sau khi kiểm tra kết nối.

Code local cần build CLI mới. Không thay .env thật trong quá trình test; chưa phát hành binary production mới cho chức năng này.


## Thống nhất cấu hình theo site

Dev và production cùng hỗ trợ `sites/<site>/webshop.env`; môi trường được xác định bằng `APP_ENV=development|production|test` trong file, không suy ra từ `--site` hay tên file. File theo site phải tồn tại, có APP_ENV và DATABASE_URL đích trước khi thêm nguồn. `migrate add` không phải lệnh tạo site hay install.

```bash
./target/debug/webshop migrate add --site dev
./target/debug/webshop migrate all --site dev
./webshop migrate add --site print
./webshop migrate all --site print
```

Dev chưa có site vẫn dùng `.env` tại root backend. Không bắt tạo site để tiếp tục làm việc. Có thể dùng `--env-file PATH` cho cả hai môi trường. Trước khi hỏi credential, wizard hiển thị môi trường và đường dẫn file đích; không tạo một file cấu hình runtime rỗng chỉ chứa WP_*.

### Chọn file cấu hình an toàn

Với `--site NAME`, CLI ưu tiên `sites/NAME/.env`; nếu site cũ chưa đổi tên, dùng `sites/NAME/webshop.env`. File phải tồn tại, có `DATABASE_URL` đích và `APP_ENV` hợp lệ khi là runtime site. Dev chưa tạo site dùng `.env` tại root dự án. `--env-file` luôn là lựa chọn tường minh và được kiểm tra trước khi nhập password.
