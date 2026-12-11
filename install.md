# Cài đặt và cập nhật Webshop backend trên VPS

Tài liệu vận hành bản binary Linux. Kế hoạch chi tiết:
[install](docs/install-plan.md) và [release/update](docs/release-update-plan.md).

## 1. Trạng thái hiện tại

- Đã có code CLI `webshop update`: kiểm tra release GitHub đã ký, tải/xác minh
  gói, đổi bản chạy, restart systemd, readiness và rollback binary cùng schema.
- Chưa có `webshop install`, bootstrap tự động hoặc pipeline GitHub Release
  production. Các ví dụ cài mới dưới đây mô tả contract cần chuẩn bị; không có
  nghĩa đã tồn tại gói phát hành để tải ngay.
- Updater hiện chỉ nâng cấp stable trong cùng major, với lịch sử SQLx **giống
  hệt** bản hiện tại và database. Release đổi schema bị chặn trước khi stop
  service. Backup/migrate/recovery cho nâng schema sẽ được triển khai riêng.
- Không cần Rust/Cargo trên VPS khi dùng binary đã build phù hợp OS/CPU/glibc.

## 2. Bố trí thư mục

Ví dụ SSD đã mount tại `/home/data`:

```text
/home/data/webshop/
  releases/
    vX.Y.Z/
      bin/webshop
      bin/webshop-server
      release-manifest.json
      release-manifest.json.minisig
  current -> releases/vX.Y.Z/
  previous -> releases/v.../
  shared/
    webshop.env
    uploads/
  backups/
  .operation.lock
  update-state.json
/etc/webshop/update.toml
/usr/local/bin/webshop -> /home/data/webshop/current/bin/webshop
```

`releases` chứa các bản chạy; `shared` chứa dữ liệu/cấu hình giữ nguyên khi update.
Source được phát hành riêng; có thể lưu ngoài cây release binary nếu muốn tra
cứu. Không cần build lại binary trên VPS.

Các thư mục release, con trỏ, config updater và mọi thư mục cha phải thuộc root,
không cho group/other ghi. Nếu `/home/data` đang thuộc user khác, chọn một mount
point do root quản lý hoặc điều chỉnh quyền có chủ đích; không `chown -R` dữ liệu
của các ứng dụng khác. Chỉ cấp quyền ghi uploads cho service user.

## 3. Cài lần đầu khi có gói release chính thức

1. Xác định kiến trúc bằng `uname -m` và glibc bằng `getconf GNU_LIBC_VERSION`.
   Chọn đúng target `x86_64-unknown-linux-gnu` hoặc `aarch64-unknown-linux-gnu`.
2. Lấy public key Minisign từ kênh tin cậy. Không dùng key vừa tải cùng gói làm
   nguồn tin cậy duy nhất. Pin chuỗi base64 trong `/etc/webshop/update.toml`.
3. Tải archive, manifest đúng target và chữ ký từ GitHub Release đúng tag. Với
   repo private, dùng token có quyền đọc release; không đặt token trong argv/log.
4. Xác minh chữ ký manifest, target/version/glibc, SHA-256 và size archive trước
   khi giải nén/chạy. Lần đầu bootstrap phải thực hiện cùng các kiểm tra này;
   chỉ chạy `tar` mà bỏ qua xác minh là chưa đủ quy trình cài production.
5. Đặt hai binary đã xác minh trong `releases/vX.Y.Z/bin/`; lưu manifest/chữ ký
   ngoài gói dưới tên `release-manifest.json` và `release-manifest.json.minisig`.
   Tạo symlink `current`, rồi liên kết `/usr/local/bin/webshop` tới CLI bên trong.
6. Tạo database và user quyền phù hợp; tạo file môi trường runtime. Giữ quyền
   `0600` hoặc `0640` với group service được phép đọc, không world-readable.
7. Thiết lập systemd và Nginx/Caddy. Khi `webshop install` đã triển khai, lệnh đó
   sẽ thu thập cấu hình, chạy migrations và tạo admin theo kế hoạch install.
   Hiện không chạy `webshop install` vì chưa có command này.
8. Khởi động và kiểm tra service/readiness trước khi mở traffic.

Lệnh symlink minh họa sau khi **đã xác minh và bố trí bản phát hành**; thay version
bằng bản thực tế, không dùng placeholder nguyên văn:

```bash
sudo ln -s /home/data/webshop/releases/vX.Y.Z /home/data/webshop/current
sudo ln -s /home/data/webshop/current/bin/webshop /usr/local/bin/webshop
webshop --version
```

Không dùng lệnh trên để ghi đè một bản cài đang hoạt động; nâng cấp qua updater.

## 4. Cấu hình updater

Sao chép và chỉnh [mẫu cấu hình](releases/templates/update.toml.example):

```toml
install_root = "/home/data/webshop"
env_file = "/home/data/webshop/shared/webshop.env"
public_key = "CHUOI_BASE64_PUBLIC_KEY_MINISIGN_DA_XAC_MINH"
services = ["webshop.service"]
readiness_url = "http://127.0.0.1:3300/api/health/ready"
```

- `services[0]` là HTTP service chính, phải đang active khi update. Khai báo thêm
  mọi worker/scheduler có khả năng ghi DB. Updater stop tất cả và chỉ start lại
  những service vốn active; không bật worker đang tắt.
- Unit systemd phải chạy `current/bin/webshop-server`, nhận đúng file cấu hình
  runtime và có graceful shutdown/TimeoutStopSec phù hợp. `RequiresMountsFor`
  phải bao phủ SSD; tránh ProtectHome chặn đường `/home/data`.
- URL readiness chỉ nhận loopback HTTP, không query/credentials/redirect. Response
  phải báo `status=ready`, `application=Webshop`, đúng `version` và DB `connected`.
- Updater đọc `DATABASE_URL` trực tiếp từ file dotenv đã chỉ định, không đọc `.env`
  theo cwd và không ghi DB. URL phải encode credentials đúng chuẩn, chẳng hạn
  ký tự `$` trong password là `%24`; không đưa mật khẩu vào shell command.
- File dotenv và systemd EnvironmentFile không có cùng toàn bộ quy tắc escaping.
  Cấu hình runtime phải được xác minh với cả hai loader; tránh shell-evaluate file.
- Chỉ hỗ trợ một VPS điều phối writer trong bản updater đầu. Không tự bảo đảm
  an toàn cho nhiều VPS cùng ghi một DB.

## 5. Các lệnh cập nhật đã triển khai

```bash
sudo webshop update --check
sudo webshop update --dry-run
sudo webshop update
sudo webshop update --version 1.2.0
sudo webshop update --rollback
```

Chọn config khác:

```bash
sudo webshop update --config /etc/webshop/update.toml --check
```

| Chế độ | Hành vi |
|---|---|
| `--check` | Đọc cấu hình/DB, tải metadata, kiểm tra chữ ký và tương thích; không ghi file/restart/ghi DB |
| `--dry-run` | Như check, thêm tải vào thư mục tạm, giải nén/xác minh hash và chạy CLI `--version`; dọn file tạm, không đổi service hoặc DB |
| không flag | Giữ khóa, xác minh, stage trên filesystem releases, stop writer, đổi symlink, start và kiểm tra readiness |
| `--version` | Chọn đúng stable tag `vVERSION`; không cho downgrade hoặc đổi major |
| `--rollback` | Dùng `previous` đã xác minh và cùng lịch sử schema hiện tại; không tải mạng, không restore DB |

Repo private: cung cấp `WEBSHOP_GITHUB_TOKEN` trong môi trường tiến trình updater
bằng cơ chế quản lý secrets của VPS. Khi dùng sudo phải chuyển biến này có chủ
đích; không ghi giá trị token vào command history hoặc update.toml.

Nếu đã cùng version thì no-op; nếu manifest cùng version đã bị thay đổi thì báo
lỗi. Không có mạng, chữ ký/hash sai hoặc schema khác: dừng trước stop service.
Không ghi đè config/uploads, không reset JWT secret và không xóa release cũ.

## 6. Contract phát hành cho updater

Mỗi tag stable có ba asset cho mỗi target:

```text
webshop-vX.Y.Z-x86_64-unknown-linux-gnu.tar.gz
release-manifest-x86_64-unknown-linux-gnu.json
release-manifest-x86_64-unknown-linux-gnu.json.minisig
```

Archive chỉ chứa `bin/webshop` và `bin/webshop-server` (có thể có entry thư mục
`bin/`). Không chứa symlink, hardlink, source, config hoặc script thực thi. Source
archive và tài liệu có thể là asset riêng. Manifest được ký bằng Minisign trên
**đúng bytes**, định dạng trong [release contract](releases/README.md).

Manifest khai báo repository, version, git SHA, updater tối thiểu, target, glibc
tối thiểu, archive size/hash, hash từng binary và toàn bộ lịch sử migration của
baseline được hỗ trợ. Chuỗi checksum SQLx là SHA-384 hex, không phải SHA-256.
Nếu DB còn lịch sử migration đã nghỉ hưu, baseline phát hành phải khai báo đúng;
updater không xóa/bỏ qua lịch sử để ép chạy.

## 7. Phục hồi khi lỗi

- Lỗi readiness bản mới: updater stop writer, đổi `current` về bản cũ, start
  những service vốn active và xác minh readiness. Chỉ đánh dấu `rolled_back`
  khi bản cũ khỏe; thao tác update vẫn trả exit code lỗi.
- Nếu crash/reboot hoặc khôi phục thất bại: journal giữ phase chưa hoàn tất;
  lần chạy sau bị chặn. Không xóa journal hoặc chạy lại migrations để vượt lỗi.
- Đọc `update-state.json`, `journalctl -u webshop.service` và trạng thái symlink.
  Dừng toàn bộ writer khai báo, xác minh chữ ký/hash release trong `from` và
  lịch sử SQLx vẫn đúng baseline. Sau đó người vận hành khôi phục `current` tới
  `from` bằng symlink/rename cùng filesystem, start đúng danh sách service đã
  lưu và xác minh readiness phiên bản cũ. Lưu bản sao journal lỗi trước khi
  đánh dấu `rolled_back` nguyên tử. Bản đầu chưa có command recovery tự động.
- Không tự restore DB: updater hiện không thay đổi schema/dữ liệu. Nếu DB bị
  thay đổi bởi thao tác khác, phải điều tra và khôi phục theo runbook database.

## 8. Domain và chạy nền

DNS domain trỏ IP VPS. Nginx/Caddy nhận HTTPS và proxy tới địa chỉ loopback/cổng
backend thực tế; không trỏ domain vào thư mục source hoặc releases. Cổng mặc
định hiện tại của ứng dụng là `3300`; dùng cổng đã cấu hình nếu khác.

Sau khi unit systemd đã được thiết lập và cài đặt hoàn tất:

```bash
sudo systemctl enable --now webshop.service
sudo systemctl status webshop.service
curl --fail http://127.0.0.1:3300/api/health/ready
```

Trước khi dùng production: cần pipeline ký/phát hành thật, bootstrap/install,
kiểm thử nâng cấp và lỗi trên VPS staging. Unit tests không thay thế nghiệm thu
systemd, filesystem mount và recovery trên VPS.
