# Cài binary Webshop trên VPS — v1.1.8

Bộ cài dành cho Linux x86_64 GNU; không cần Rust/Cargo trên VPS. Kiểm tra yêu cầu
glibc trong release manifest. Không dùng bộ cài v1.1.0 cho bản cài mới.

## Tải bootstrap

Chạy trong một thư mục trống trên VPS:

```bash
curl --fail --location --output webshop-bootstrap \
  https://github.com/tienlavan77/webshop-backend/releases/download/v1.1.8/webshop-bootstrap-v1.1.8-x86_64-unknown-linux-gnu
curl --fail --location --output SHA256SUMS \
  https://github.com/tienlavan77/webshop-backend/releases/download/v1.1.8/SHA256SUMS
```

Kiểm tra SHA-256 bootstrap theo giá trị công bố trên trang Release trước khi cấp
quyền chạy. SHA256SUMS cũng có chữ ký Minisign (`SHA256SUMS.minisig`) để xác minh
bằng public key từ tài liệu/kênh tin cậy. Không lấy một public key tùy ý từ cùng
nguồn tải rồi coi đó là bằng chứng tin cậy.

Tên file cục bộ đã đổi thành `webshop-bootstrap`, nên dùng đúng dòng checksum:

```bash
awk '$2 == "webshop-bootstrap-v1.1.8-x86_64-unknown-linux-gnu" {print $1 "  webshop-bootstrap"}' SHA256SUMS | sha256sum --check --strict
chmod +x webshop-bootstrap
./webshop-bootstrap install --version 1.1.8 --check
```

`--check` tải và kiểm tra manifest/chữ ký, archive, binary, glibc và version CLI;
chỉ dùng thư mục tạm, không tạo database hoặc cài service. Public key release
được pin trong binary bootstrap; `--public-key` chỉ dùng khi chủ đích chọn khóa
khác đã xác minh.

## Cài binary và website

MariaDB và systemd cần có sẵn; bootstrap không cài MariaDB hoặc reverse proxy.
Thư mục cài và thư mục cha được phép thuộc root hoặc user gọi sudo. Quyền
775 được chấp nhận với group local riêng chỉ có user đó; không cho world ghi.
Owner hiện có được giữ nguyên. User sở hữu đường dẫn được tin cậy quản lý binary.
Nếu cài trong cây thư mục của user, chạy sudo từ chính user đó, không từ phiên
root đăng nhập riêng. Không cần chown các thư mục cha về root.
Ví dụ `/home/data` đã mount SSD và có quyền phù hợp:

```bash
sudo ./webshop-bootstrap install --version 1.1.8 --install-root /home/data/webshop
sudo ./webshop install --site shop-a --install-root /home/data/webshop
```

Bootstrap cài binary, tạo `current`, config và CLI trong PATH. Install hỏi tên DB,
DB user/password, blog/shop, port, tên/URL site và tài khoản admin. Không hỏi
MariaDB admin password: dùng `root@localhost` qua Unix socket như `sudo mariadb`.
Socket khác mặc định: thêm `--socket /duong/dan/mysql.sock`.

Installer tự tạo DB/user/grant, ghi `sites/shop-a/webshop.env`, chạy migrations,
tạo admin Argon2id/profile/role/settings rồi chạy service không root. Chỉ báo
thành công khi readiness đúng version và DB kết nối. Mỗi site thêm bằng một lần
install riêng, port/database/user riêng.

```bash
sudo ./webshop install --site blog-b --install-root /home/data/webshop
sudo systemctl status webshop-shop-a.service
curl --fail http://127.0.0.1:3300/api/health/ready
```

Dùng port thực tế đã chọn. Domain qua Nginx/Caddy tới loopback/port của site;
proxy và HTTPS không được tự tạo ở bước install.

## Tiếp tục khi gián đoạn

```bash
sudo ./webshop-bootstrap install --version 1.1.8 --install-root /home/data/webshop --resume
sudo ./webshop install --site shop-a --install-root /home/data/webshop --resume
```

Bootstrap resume chỉ dùng trước khi có site; sau đó nâng bằng update.
Install resume giữ credentials/JWT secret, đối chiếu checkpoint và marker DB,
không tạo admin trùng. Crash ngay trong CREATE DATABASE/CREATE USER có thể không
chứng minh được quyền sở hữu tài nguyên: installer dừng và báo phục hồi thủ công.
Không tự DROP hoặc đổi mật khẩu tài khoản tồn tại. Nếu chỉ có env nhưng chưa có
checkpoint, giữ env và điều tra; không xóa dữ liệu để ép cài tiếp.

## Update toàn bộ site

```bash
sudo ./webshop update --check
sudo ./webshop update --dry-run
sudo ./webshop update
sudo ./webshop update --rollback
```

Đọc `<install_root>/update.toml` và registry mọi site, kiểm tra tất cả DB trước khi
stop service. Một con trỏ binary chung; start lại các service vốn active, kiểm
tra readiness từng site. Site chưa hoàn tất hoặc DB lỗi chặn update chung.
Không ghi đè env/uploads; release đổi schema vẫn bị chặn cho đến khi có workflow
backup/migrate/recovery. Rollback chỉ dành cho binary cùng schema.

Khóa của v1.1.7 khác bộ release thử v1.1.0. Không tự xoay khóa của bản cài cũ;
không dùng bootstrap ghi đè bản có site. Cần xác minh khóa và chuyển cấu hình
quản trị có chủ đích nếu đã cài v1.1.0.

## Kiểm chứng và giới hạn

Đã kiểm thử provisioning trên MariaDB tạm, blog/shop, login/RBAC qua server
binary, tính lặp admin/migration và lỗi transaction. Các test service dùng adapter
mô phỏng cho activation/rollback; kiểm tra unit bằng systemd-analyze khi có thể.
Máy phát triển không có sudo không mật khẩu nên chưa chạy toàn bộ install dưới
systemd/root trên VPS staging. Cần nghiệm thu bước đó trước website production.
Không sửa database hoặc service hiện có để kiểm thử bộ cài.

Tài liệu thiết kế: [docs/install-binary.md](docs/install-binary.md).

## Đường cài thuộc user (v1.1.7)

Ví dụ được hỗ trợ khi user `tienlavan` gọi sudo:

```bash
sudo ./webshop-bootstrap install --version 1.1.8 \
  --install-root /home/data/sites/rustapps/shopbackend
sudo ./webshop install --site shop-a \
  --install-root /home/data/sites/rustapps/shopbackend
```

Group có nhiều thành viên có quyền ghi không được coi là group riêng. ACL và
quyền traverse đến thư mục site phải phù hợp với service user; không tự mở quyền
hoặc đổi ACL các thư mục cha. Backend vẫn chạy bằng user dịch vụ riêng.

## Cài ngay thư mục đang đứng, group dùng chung (v1.1.7)

Đứng tại thư mục muốn chứa backend, ví dụ:

```bash
cd /home/data/sites/rustapps/shopbackend
sudo ./webshop-bootstrap install --version 1.1.8 --allow-shared-group
sudo ./webshop install --site shop-a
```

Không truyền `--install-root`: bootstrap và install mặc định dùng chính thư mục
hiện tại (không tạo thêm thư mục webshop con). Binary bootstrap có thể nằm ở
đường dẫn khác, ví dụ `sudo /tmp/webshop-bootstrap install --allow-shared-group`;
thư mục đích vẫn là cwd. Chỉ dùng `--install-root` khi muốn chọn nơi khác.

`--allow-shared-group` chấp nhận GID của thư mục cài (hoặc parent nếu thư mục
chưa tồn tại). Mọi thành viên group đó được tin cậy có thể thay deployment binary
qua thư mục cha có quyền ghi. Không đổi owner/quyền của cây thư mục hiện có.
Vẫn chặn world-write và group khác chưa được chấp thuận. Nếu cây có nhiều group
có quyền ghi khác nhau, CLI dừng để người vận hành xác định policy.

Bootstrap lưu `accepted_shared_group` vào `bootstrap.toml` và
`<install_root>/update.toml`. Chỉ file policy regular thuộc root hoặc user gọi sudo, không cho group
hoặc other ghi mới có quyền bật ngoại lệ đã lưu. Install/update dùng lại policy.
Backend vẫn chạy service user riêng. Chỉ sửa policy khi hiểu ranh giới quyền của
toàn bộ thành viên group; không tự chấp nhận nhóm khác qua dữ liệu env.

Bộ cài không thêm/chỉnh ACL ở thư mục cha; service user vẫn cần quyền traverse.
Lỗi schema migration trước đó là vấn đề riêng, chưa được sửa trong bản quyền path.

## v1.1.7: bản cài local độc lập

Bootstrap chỉ tạo `./webshop -> current/bin/webshop` và `./update.toml` trong
thư mục cài. Không kiểm tra/ghi `/usr/local/bin/webshop` hoặc
`/etc/webshop/update.toml`. Không cần xóa hay đổi tên cấu hình cũ ở đường hệ thống.
Đứng trong thư mục cài và dùng `sudo ./webshop install --site shop-a`,
`sudo ./webshop update`. `--config` vẫn có thể chọn file updater khác rõ ràng.

Nếu bootstrap cũ đã giải nén release nhưng dừng vì config toàn hệ thống trùng,
và chưa có site, chạy bootstrap mới với `--resume --allow-shared-group` để hoàn
thiện bản cài local. Không xóa database hoặc thư mục sites để ép tiếp tục.

## Quyền sở hữu bản cài (v1.1.7)

Bootstrap đặt owner/group của các file triển khai công khai theo owner/group của
thư mục cài hiện có. Thư mục mới kế thừa owner/group từ parent. Các thư mục cài,
`releases`, `shared`, release và `bin` dùng `0755`; binary dùng `0755`;
`bootstrap.toml`, `update.toml`, manifest và operation lock dùng `0644`.
Symlink `current` và `webshop` cũng thuộc owner đó.

Toàn bộ file/thư mục được tạo và giữ lại bên trong bản cài kế thừa owner của
thư mục cài, bao gồm site registry, secrets, backups, release và metadata update.
Không chown đệ quy dữ liệu không liên quan. Không đổi owner/quyền thư mục cha.
File `.env` dùng owner vận hành, group riêng của service và quyền `0640`;
uploads dùng owner vận hành, group service và `2770` để service ghi được.
Checkpoint và backups giữ `0600`/`0700`. Unit trong `/etc/systemd/system`
vẫn thuộc root theo cơ chế systemd, nằm ngoài thư mục cài.
Parent có group dùng chung được ghi vẫn cần `--allow-shared-group` vì chown
thư mục con không ngăn thành viên group thay thế thư mục con qua parent.

`--resume` chấp nhận cấu hình local cùng root/key dù khác định dạng TOML, và có
thể bổ sung group được chấp thuận tường minh nếu cấu hình cũ chưa lưu group.
Root/key khác thật vẫn bị chặn; đổi owner không sửa được nội dung cấu hình sai.
Lỗi `Existing updater config belongs to another install` đến từ bootstrap cũ;
source hiện tại chỉ dùng cấu hình local, không sửa cấu hình hệ thống cũ.

## v1.1.7: tiếp tục migration đã hoàn tất DDL

Installer tự dò socket bằng truy vấn local read-only của MariaDB client, sau đó
kiểm tra các đường dẫn phổ biến. Nếu có nhiều socket không phân biệt được, dùng
`--socket PATH`. Không cần sửa source hay cấu hình lại mật khẩu root.

`install --resume` chỉ tự khôi phục trạng thái SQLx cho migration
`20261215002100` và `20261215003200` khi checksum trùng SQL đã phát hành và tất cả
thay đổi cột/index/check/foreign key tương ứng đều được xác minh. Thao tác giữ
migration lock, không chạy lại ALTER, không xóa bảng hay dữ liệu. Checksum sai,
schema thiếu hoặc migration khác chưa hoàn tất đều bị chặn với mã lỗi cụ thể.
Không khẳng định đã xác định nguyên nhân VPS không ghi hoàn tất DDL.

Nếu site đã ở phase `granted` hoặc cài bị gián đoạn, dùng bootstrap mới:

```bash
sudo ./webshop-bootstrap install --version 1.1.8 --resume --site print --allow-shared-group
```

Bootstrap tải/xác minh helper đã ký và chạy installer mới trong thư mục tạm,
không thay `current`, không ghi đè release cũ. Helper chỉ tiếp tục nếu cùng major,
mới hơn bản đang cài và toàn bộ migration inventory trùng nhau. Readiness kiểm
tra server hiện hành. Nếu phiên bản helper bằng bản đang cài thì tiếp tục theo
luồng install thông thường. Có thể truyền `--socket PATH` nếu cần. Không xóa
site hoặc database. Bản cài hoàn chỉnh vẫn nâng cấp bằng `webshop update`.

## v1.1.8: kiểm thử gói trước phát hành và phục hồi từng bước

Runner MariaDB mới không bọc DDL bằng transaction giả định rollback được.
Nó giữ advisory lock SQLx trên connection riêng, bật autocommit tường minh,
ghi dirty history trước DDL, kiểm tra schema từng bước rồi ghi hoàn tất.
SQL/checksum migration cũ được giữ nguyên; catalog bước thực thi được compile
vào binary đã ký và gắn với checksum SHA-384 của từng migration gốc.

Catalog bao phủ 51 migration hiện có, không chỉ các mã lỗi đã gặp. Khi resume,
runner so sánh toàn bộ SHOW CREATE TABLE (chỉ bỏ bộ đếm AUTO_INCREMENT động)
với checkpoint trước/sau các bước. Nó bỏ qua tiền tố đã hoàn tất của từng bảng,
chạy tiếp bước thiếu, rồi xác minh. Điều này xử lý cả trường hợp migration
03300 mới cập nhật user_profiles nhưng chưa xong user_addresses. Dữ liệu user
không bị xóa; schema khác dự kiến, checksum khác, trigger riêng hoặc history
không phù hợp sẽ bị chặn. Không đảm bảo tự sửa mọi schema tùy chỉnh hay mọi lỗi
MariaDB. Kiểu biểu diễn schema không tương thích cũng bị chặn để tránh đoán.

Các seed role/permission hiện có được review riêng là upsert lặp lại an toàn;
DML mới phải có review/checkpoint plan trước khi được runner chấp nhận.

Nhà phát hành kiểm tra gói đã ký ở local trước khi upload:

```bash
./target/release/webshop-bootstrap install --bundle releases/dist/v1.1.8 --version 1.1.8 --check
python3 releases/preflight.py --bundle releases/dist/v1.1.8
```

Preflight tạo MariaDB/socket/schema riêng trong /tmp, thử cài mới blog/shop,
gián đoạn từng checkpoint, resume, checksum sai/schema lệch, kiểm tra dữ liệu
mẫu và chạy đúng binary bootstrap trong gói. Nó thử cả manifest, chữ ký và
archive bị sửa. Báo cáo JSON ghi hash của artifact đã thử. GitHub workflow chỉ
upload khi gate này qua. Không dùng database thật; không cần sửa lịch sử SQL
bằng tay. Root/systemd cài đầy đủ vẫn cần nghiệm thu trên VPS staging riêng;
preflight không giả nhận đã kiểm thử phần đó.
