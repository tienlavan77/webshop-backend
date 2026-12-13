# Kế hoạch cài Webshop từ binary trên VPS

Tổng hợp các quyết định về bootstrap, install và vận hành nhiều website. Tài liệu
này thay thế các giả định cũ về chỉ một site, bootstrap Bash và database tạo thủ
công trong [install-plan.md](install-plan.md). Một số phần đã có code; trạng thái cụ thể được ghi rõ bên dưới.


## Trạng thái triển khai v1.1.2

Hướng dẫn vận hành hiện tại ở [install.md](../install.md). Bản v1.1.2 bổ sung:
bootstrap `--check`/`--resume`, ghi bootstrap.toml và /etc/webshop/update.toml;
installer `--resume` giữ env/secret và checkpoint, đọc dotenv chỉ bên trong Rust;
marker hoàn tất ghi sau readiness; updater đọc registry và cập nhật mọi site
qua con trỏ chung. Tự động nâng schema/restore DB chưa bật. DDL gián đoạn mà
không chứng minh được tài nguyên thuộc lần install phải dừng để recovery thủ công.

Các lệnh bên dưới mô tả mục tiêu; dùng install.md để xem cú pháp đã kiểm chứng.

## 1. Mô hình triển khai

Dùng chung một bộ binary backend, mỗi website chạy một process/service riêng,
có database, tài khoản database, cấu hình và dữ liệu riêng. Không triển khai một
process chọn database động theo domain trong giai đoạn này.

VPS chạy binary phù hợp Linux/CPU/glibc, không cần cài Rust/Cargo. Rust dùng ở
máy build hoặc CI. Source archive phát hành riêng để tra cứu hoặc tự build.

| Thành phần | Trách nhiệm |
|---|---|
| `webshop-bootstrap` | App nhỏ viết Rust, tải/xác minh/giải nén và bố trí bản phát hành ban đầu |
| `webshop` | CLI quản trị: install từng site, migrations, import và update |
| `webshop-server` | Backend HTTP, chạy bằng user dịch vụ không có quyền root |
| MariaDB | Mỗi site một database và user riêng |
| Nginx/Caddy | Nhận HTTPS theo domain và proxy tới đúng port backend |

## 2. Thư mục trên VPS

Đường cài đặt được chọn khi bootstrap, ví dụ SSD đã mount tại
`/home/data/webshop`; không bắt buộc dùng `/opt`.

```text
/home/data/webshop/
  releases/
    vX.Y.Z/
      bin/webshop
      bin/webshop-server
      release-manifest.json
      release-manifest.json.minisig
  current -> releases/vX.Y.Z/          # Binary chung cho mọi site
  previous -> releases/.../
  update-state.json
  sites/
    shop-a/
      webshop.env
      uploads/
      backups/
      install-state.json
    blog-a/
      webshop.env
      uploads/
      backups/
  .operation.lock
/etc/webshop/
  bootstrap.toml
  sites/
    shop-a.toml
    blog-a.toml
/usr/local/bin/webshop -> /home/data/webshop/current/bin/webshop
```

Các site dùng chung một phiên bản đã xác minh qua `current`. Mọi service chạy
`<install_root>/current/bin/webshop-server` với file cấu hình riêng của site.
`webshop update` nâng cấp toàn bộ site trong bản cài; không chọn từng site.

Mỗi site có database/user DB, JWT secret, issuer/audience, uploads, port, service
và cấu hình frontend origin riêng. Nên có Linux service user riêng cho từng site
để cô lập cả quyền đọc file secrets. Root quản lý release, symlink và cấu hình
quản trị; service user chỉ ghi được thư mục dữ liệu cần thiết.

Đây là bố trí đích. Install đã tạo site directory/service unit; updater fleet dùng chung registry nhiều site vẫn cần hoàn thiện.

## 3. Bootstrap: tải bộ cài đầu tiên

Người vận hành tải app bootstrap đúng CPU từ GitHub Releases, kiểm tra tính xác
thực của chính bootstrap theo hướng dẫn phát hành, cấp quyền chạy rồi gọi:

```bash
chmod +x webshop-bootstrap
sudo ./webshop-bootstrap install
```

Tên file có thể có hậu tố target khi phát hành; ví dụ trên dùng file đã đổi tên.
Chưa có URL tải thật để sử dụng ngay.

Bootstrap thực hiện:

1. Kiểm tra quyền root, Linux/CPU/glibc, dung lượng và mount point.
2. Hỏi đường cài đặt; kiểm tra quyền và nhận diện bản cài đã tồn tại.
3. Tải manifest đã ký và gói binary đúng target từ GitHub Release stable.
4. Xác minh chữ ký bằng public key tin cậy đã pin; kiểm tra version, target,
   kích thước, SHA-256 và giải nén chống traversal/symlink nguy hiểm.
5. Đặt release bất biến vào `releases/vVERSION/`, lưu manifest và chữ ký.
6. Tạo symlink CLI trong PATH, thư mục quản trị/site registry, cấu hình updater
   và mẫu systemd. Service cụ thể được tạo khi cài site.
7. Hướng dẫn chạy `sudo webshop install --site shop-a`.

Bootstrap không tạo database, không chạy migrations và không tạo admin. `webshop install` đã có provisioning cơ bản: tạo database/user/grant, ghi env, chạy migrations, tạo admin/settings và tạo unit systemd.

`webshop install` đã có luồng cơ bản: hỏi thông tin site/database/admin, tạo DB/user/grant qua MariaDB socket, ghi env, chạy migrations, tạo admin/settings và tạo service unit. Cần kiểm thử staging trước production.
Không tải public key kèm artifact rồi tự coi key đó là tin cậy. App bootstrap là
công cụ cài gói phát hành, không phải server và không bắt VPS biên dịch source.

## 4. Install: cấu hình và tạo từng website

Cú pháp hiện có trong CLI (chỉ chạy thật sau bootstrap có release `current`):

```bash
sudo webshop install --site shop-a
sudo webshop install --site blog-a
```

Install dùng quyền root để thiết lập tài nguyên của site. Server sau đó chạy
bằng user dịch vụ; không chạy HTTP bằng root. Thêm site mới cũng cần quyền quản
trị để tạo database, service và các file được bảo vệ.

### Thông tin cần nhập

| Nhóm | Trường nhập | Mặc định / xử lý |
|---|---|---|
| Site | slug, tên hiển thị, mô tả, URL chính thức | Slug duy nhất, kiểm tra an toàn cho đường dẫn/service |
| Loại website | Blog/CMS hoặc bán hàng | Lưu loại site và module đã bật |
| MariaDB | database name, database user, database password | Người dùng tự nhập; password ẩn và xác nhận lại |
| Kết nối ứng dụng | host, port MariaDB | Local: `127.0.0.1:3306` |
| Backend | bind host, port, frontend origins | Bind loopback; port riêng không trùng site khác |
| Admin đầu tiên | username, email, password, xác nhận password | Password ẩn, kiểm tra chính sách hiện tại |
| Profile admin | first_name, last_name, tên hiển thị | Theo schema user_profiles |
| Địa phương | locale, timezone | `vi`, `Asia/Ho_Chi_Minh` |
| Shop | quốc gia, tiền tệ, đơn vị khối lượng/kích thước | `VN`, `VND`, `kg`, `cm`; chỉ hỏi khi cần |
| Media | đường dẫn upload, URL public | Dữ liệu nằm ngoài release |
| Email tùy chọn | SMTP/TLS, user/password, tên/email gửi | Có thể bỏ qua và cấu hình sau |

Không nhận password qua command arguments và không hỏi MariaDB admin
user/password trong luồng local chuẩn. JWT secret tự sinh bằng nguồn ngẫu nhiên
an toàn; issuer/audience phải tách riêng site và tương thích code auth.

### Tự tạo database qua quyền root local

Cơ chế kết nối quản trị tương đương:

```bash
sudo mariadb
```

Installer dùng SQLx kết nối `root@localhost` qua Unix socket MariaDB (dò đường
socket phù hợp, cho cấu hình đường dẫn). Không gọi shell để ghép câu SQL hoặc
đưa password vào lệnh. Quyền root Linux cho phép cách này khi MariaDB đã bật
xác thực unix_socket cho root; sudo không mặc nhiên vượt mọi chính sách MariaDB.

Người dùng nhập database/user/password của website. Installer tạo database
utf8mb4, tạo DB user và chỉ GRANT trên database đó. Tài khoản ứng dụng phải khớp
host kết nối thực tế và được kiểm tra đăng nhập lại bằng chính credentials đó.

Sau CREATE USER và GRANT, quyền đã có hiệu lực; không cần FLUSH PRIVILEGES trong
luồng chuẩn. Chỉ thực hiện nếu có lý do tương thích thực tế, không sửa trực tiếp
bảng quyền MariaDB.

Nếu socket authentication không hoạt động, dừng với hướng dẫn cấu hình hoặc
dùng database/user đã tạo trước. Không tự đổi plugin xác thực root, không giữ
password quản trị trong file hoặc journal. Tạo DB từ xa bằng root socket không
thuộc luồng tự động này; remote DB cần được cấp sẵn.

Tên database/user phải validate và quote đúng ngữ cảnh; password phải truyền qua
cơ chế driver/SQL được kiểm chứng. Không tái sử dụng user đã tồn tại, đổi mật khẩu
user khác hoặc chiếm database đã có dữ liệu một cách tự động.

## 5. Khi install có chạy migrations và tạo admin không?

Có. Luồng dự kiến:

1. Lấy khóa dùng chung install/update; kiểm tra cấu hình, trạng thái site và
   resources đã tồn tại.
2. Thu thập thông tin, validate, kiểm tra socket/quyền MariaDB, đường dẫn, port.
3. Hiển thị bản cấu hình che secrets để người vận hành xác nhận.
4. Tạo site directory, service user, database, DB user và grants.
5. Kiểm tra kết nối bằng user DB website, tự sinh JWT secret.
6. Ghi cấu hình môi trường nguyên tử với quyền hạn chế.
7. Chạy migrations phù hợp loại site, seed role/permission cần thiết.
8. Trong transaction nghiệp vụ: tạo user admin đầu tiên, hash Argon2id, profile,
   gán role admin, lưu settings và marker hoàn tất thiết lập DB.
9. Tạo service systemd riêng, chọn release cho site và enable/start khi cấu hình
   đã hợp lệ; kiểm tra readiness đúng version và DB.
10. Đánh dấu cài đặt hoàn tất sau khi service khỏe; báo URL, site, service và
    đường dẫn cấu hình, không in secrets.

Không công khai API “user đăng ký đầu tiên tự làm admin”. Admin được tạo qua
installer có quyền quản trị local. Không tự nâng quyền tài khoản có sẵn khi
xung đột email/username.

## 6. Blog hay shop và tổ chức migrations

Nên hỏi loại site để không tạo toàn bộ bảng commerce cho website chỉ viết blog.

| Profile | Nhóm schema/chức năng |
|---|---|
| Blog/CMS | Core/auth/users/profile/address theo phụ thuộc thực tế, settings, CMS, media, terms, comments và SEO đã hỗ trợ |
| Shop | Core/CMS và commerce: products/attributes/variants, cart, orders, inventory, payment/shipping/coupons theo module đã triển khai |

Cần tổ chức migrations thành nhóm phụ thuộc `core`, `cms`, `commerce` với một
cơ chế theo dõi history/version nhất quán. Không sửa/xóa migrations đã phát hành
hoặc bỏ qua checksum. Import audit là nhóm tùy chọn khi bật công cụ chuyển dữ liệu.

Server chỉ mount route/start worker khi module đã cài đủ schema. Lưu loại site
và module đã cài; khi nâng blog thành shop thì chạy migrations bổ sung trước khi
bật commerce. Không tự chạy down/drop bảng khi tắt tính năng.

Đây là phần phải code thêm: migrator hiện chạy tập migrations chung; chỉ thêm
câu hỏi “blog/shop” chưa đủ để thực hiện phân nhóm an toàn.

## 7. Tự ghi file môi trường và settings

File của mỗi site:

```text
/home/data/webshop/sites/shop-a/webshop.env
```

Đây là file định dạng dotenv, dù tên không phải `.env`. Chứa DB credentials,
host/port backend, JWT và secrets SMTP nếu có. Không lưu tài khoản quản trị MariaDB.

- Installer tự dựng DATABASE_URL với percent-encoding credentials chính xác.
- Password chứa `$`, `@`, `:`, `#`, `%`, dấu nháy hoặc Unicode phải
  round-trip đúng; không diễn giải như shell.
- Dùng đường dẫn cấu hình tường minh cho CLI/server/systemd; không đọc nhầm
  `.env` theo cwd hoặc cấu hình của site khác.
- Ghi file nguyên tử; root sở hữu, `0640` với group service riêng, hoặc `0600`
  nếu cơ chế khởi động truyền cấu hình cho service không cần quyền đọc file trực tiếp.
- Dotenv và systemd EnvironmentFile có khác biệt escaping. Chọn một cơ chế load
  thống nhất, kiểm thử; không tùy tiện dùng cùng file cho hai parser.
- Khi resume/update, giữ nguyên JWT secret và credentials đã tạo.

Tên/mô tả/URL site, locale, timezone, site type, module và cấu hình shop lưu trong
`settings`: mỗi key duy nhất một dòng, giá trị JSON có kiểu. Mỗi site có bảng
settings trong database riêng nên chưa cần website_id trong bảng nghiệp vụ.

Secrets không nằm trong settings. Public settings sau này dùng allowlist.

## 8. Lỗi và cài lại

MariaDB DDL có implicit commit; tạo database/user/grants và migrations không thể
gộp cùng file/service thành một transaction atomic toàn bộ.

- Journal lưu install ID, site ID, phase và tài nguyên đã tạo; không chứa secrets.
- Resume đối chiếu file, SQLx history và marker DB; không chỉ tin journal.
- Tạo admin/profile/role/settings/marker trong transaction nghiệp vụ.
- Crash sau DB commit nhưng trước service/journal phải tiếp tục được mà không
  tạo admin trùng hoặc đổi secret.
- Ghi credentials an toàn theo phase để không mất mật khẩu DB user nếu crash
  giữa CREATE USER và ghi config.
- Không tự DROP DATABASE, DROP USER, chạy down hoặc xóa SQLx history để chữa lỗi.
- Site đã hoàn tất thì báo đã cài; tài nguyên có sẵn ngoài lần install phải dừng
  để người vận hành xử lý hoặc chọn chế độ dùng DB được cấp sẵn rõ ràng.
- Kiểm tra port/site/service trùng; dùng khóa chung để tránh install/update đồng thời.

## 9. Domain và dịch vụ

Ví dụ:

```text
blog.example.com -> Nginx/Caddy -> 127.0.0.1:3301 -> service blog-a -> database A
shop.example.com -> Nginx/Caddy -> 127.0.0.1:3302 -> service shop-a -> database B
```

DNS trỏ IP VPS; domain không trỏ vào source/releases. Reverse proxy/TLS có hướng
dẫn riêng; không giả rằng tạo systemd là đã cấu hình HTTPS xong.

Systemd chạy site user, hỗ trợ graceful shutdown, restart/reboot và
RequiresMountsFor cho SSD. Không bật ProtectHome nếu chặn install_root đã chọn.
Endpoint readiness hiện dùng `/api/health/ready`.

## 10. Update chung cho toàn bộ website

Lệnh vận hành đích:

```bash
sudo webshop update --check
sudo webshop update --dry-run
sudo webshop update
sudo webshop update --rollback
```

Không có `--site` trong luồng update. Một lệnh nâng phiên bản CLI/server cho tất
cả website đã đăng ký trong cùng install_root. Database và cấu hình vẫn riêng.

Quy trình nâng cấp chung:

1. Lấy khóa toàn bản cài và đọc registry tất cả site; không âm thầm bỏ qua site lỗi.
2. Tải và xác minh gói release một lần; kiểm tra cấu hình từng site, service và
   readiness contract trước khi thay đổi service. Updater core không đọc hoặc
   so sánh migration history của các database site.
3. Nếu có site không đạt kiểm tra vận hành, dừng toàn bộ kế hoạch trước khi stop writer.
4. Lưu trạng thái active/inactive của từng service; dừng và drain mọi writer của
   toàn bộ site. Site vốn tắt vẫn phải được kiểm tra DB, không tự bật sau update.
5. Nếu release có thay đổi schema, chạy `webshop migrate` riêng cho từng site
   theo kế hoạch phát hành đã duyệt; updater core không tự chạy DDL và không chặn
   binary update chỉ vì mỗi site có migration history khác nhau.
6. Khi mọi database đạt yêu cầu, đổi symlink `current` chung nguyên tử, nâng CLI
   và server cùng phiên bản; khởi động lại những service vốn active.
7. Kiểm tra readiness/version/database cho từng site được khởi động. Chỉ báo
   thành công khi toàn bộ site cần chạy đã đạt.

Nếu một service không khỏe, phục hồi binary chung cho tất cả site chỉ khi schema
mọi database vẫn tương thích bản cũ. Nếu migration đã chạy một phần hoặc không
thể rollback binary an toàn, giữ maintenance, báo rõ DB/phase và hướng phục hồi.
Không tự restore DB hoặc báo toàn bộ migration nhiều DB là một transaction atomic.

Không ghi đè env/uploads/backups/secrets. Giữ release cũ và backup theo policy.
Journal cấp bản cài lưu tiến trình chung và kết quả từng site để xử lý crash.

Updater đọc registry service/readiness và env theo từng site để khởi động lại đúng
site, nhưng không dùng `DATABASE_URL` để quyết định core release có được tải hay
không. Database migration là thao tác riêng, có thể chạy sau khi core đã cập nhật.

## 11. Phát hành và điều kiện nghiệm thu

GitHub Releases cần bootstrap binary, CLI/server archive đúng target,
manifest/chữ ký; source archive riêng tùy chọn. Không đóng gói env, dump SQL,
uploads, token, private key, MCP/Codex config hay target build.

Trước production cần kiểm thử:

- Tải gói, xác minh bootstrap/manifest, binary đúng CPU/glibc, không cần Rust.
- Root socket tạo DB/user/grants; user site không truy cập DB site khác.
- Cài blog/shop đúng schema, admin đăng nhập được và role/Argon2id đúng.
- Hai site không lẫn database/config/token/media; service không chạy root.
- Password ký tự đặc biệt qua SQL/URL/dotenv/systemd không sai và không lộ.
- Cài gián đoạn/resume, tên trùng, DB có dữ liệu, lỗi migration và khóa đồng thời.
- Restart/reboot, SSD mount, proxy/readiness và update/rollback toàn bộ site và lỗi tại một site.
- Backup/restore và upgrade history thực tế trước khi cho phép nâng schema.

## 12. Thứ tự triển khai tiếp theo

1. Chốt registry site, đường dẫn, cấu hình tường minh và con trỏ release chung cho toàn bộ site.
2. Tổ chức migrator/module profiles; giữ tương thích lịch sử SQLx.
3. Code install: prompt, root socket provisioning, config writer, admin/settings,
   journal/resume và systemd.
4. Đồng bộ updater với registry nhiều site, preflight mọi DB và update chung.
5. Code bootstrap Rust, packaging và CI ký/phát hành GitHub Releases.
6. Nghiệm thu trên VPS staging trước release production.

Việc viết tài liệu này không tạo database, chạy migrations, cài service hoặc
thay đổi code installer/updater hiện có.


## Bổ sung v1.1.3: đường cài thuộc người vận hành

Bootstrap/install/update chấp nhận path thuộc root hoặc user gọi sudo, kể cả
775 với group local riêng chỉ chứa user đó. Không tự chown/chmod cây thư mục cha.
Không cho world ghi hoặc group chung ghi. User sở hữu path là người vận hành
được tin cậy thay binary; backend dùng service user riêng. Dùng install.md mới
nhất cho hướng dẫn, thay cho điều kiện root sở hữu toàn bộ path ở bản thiết kế cũ.

## Bổ sung v1.1.4: cwd và group dùng chung

Bỏ `--install-root` thì bootstrap/install cài ngay cwd. Khi người vận hành dùng
cây thư mục group-write có nhiều thành viên, dùng `--allow-shared-group` một lần
ở bootstrap. Policy ghi GID vào file root-owned được bảo vệ; install/update
đọc lại policy đó. Group members được tin cậy quản lý binary trong cây này.
Không đổi owner/chmod thư mục cha. Hướng dẫn đầy đủ ở install.md.

## Bổ sung v1.1.5: CLI và cấu hình updater local

`./webshop` là symlink tới `current/bin/webshop`. `./update.toml` nằm cạnh
`bootstrap.toml`; updater mặc định đọc file local này. Bootstrap không kiểm tra
hoặc ghi `/usr/local/bin/webshop`, `/etc/webshop/update.toml`. Dùng lệnh
`sudo ./webshop install --site shop-a` và `sudo ./webshop update` từ root bản cài.
Đường hệ thống cũ giữ nguyên. Systemd unit vẫn ở /etc/systemd/system vì là dịch
vụ hệ điều hành, còn executable/config/data đều thuộc root cài đã chọn.

### Lệnh `webshop` ổn định

Khi install production hoàn tất, installer tạo symlink `/usr/local/bin/webshop` trỏ tới `current/bin/webshop`. Alias chỉ được tạo sau khi schema và readiness pass; file thường hoặc alias thuộc installation khác sẽ bị từ chối. Khi update release, updater đổi alias cùng luồng activation sau readiness. Nếu readiness hoặc alias update lỗi, release cũ và alias cũ được phục hồi.

Ở môi trường phát triển, đăng ký binary của người dùng bằng:

```bash
cargo build --locked --bin webshop
./target/debug/webshop install-bin --force
export PATH="$HOME/.local/bin:$PATH"
webshop --version
```

Lệnh này cài bản CLI hiện tại vào `~/.local/bin/webshop`. Bản production dùng
alias do install/update quản lý; không dùng `install-bin` để ghi đè alias
`/usr/local/bin/webshop`.

Đăng ký lệnh production cho bản cài sẵn (chạy tại root bản cài sau khi update):

```bash
sudo ./current/bin/webshop install-bin --system
hash -r
webshop --version
sudo webshop update --check
```

Có thể chỉ rõ `--install-root /duong/dan/ban-cai`. `--system` yêu cầu sudo,
xác minh chữ ký và hash hai binary hiện hành, dùng khóa thao tác chung và không
nhận `--force`. Không sao chép `.env` hay thay đổi database/service.
Alias luôn trỏ `<install-root>/current/bin/webshop`, nên đi theo cả update và
rollback. `update` tìm cấu hình cạnh bản cài nếu cwd không có `update.toml`;
`--config /duong/dan/update.toml` vẫn dùng được để chọn tường minh.
