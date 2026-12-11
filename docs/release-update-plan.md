# Kế hoạch release Webshop và cập nhật qua CLI trên VPS

Trạng thái: đã triển khai updater binary cùng schema; chưa có pipeline release,
bootstrap/install hoặc workflow backup/migrate cho nâng schema. Xem
[hướng dẫn hiện tại](../install.md) và [contract artifact](../releases/README.md).
Phần dưới giữ mục tiêu đầy đủ; không phải mọi command/khả năng đã có. Repo nguồn:
`tienlavan77/webshop-backend`. Mục tiêu: sau lần cài đặt đầu tiên, người vận hành
chạy `sudo webshop update` để nâng cấp dịch vụ và CLI từ GitHub Releases.

Contract triển khai bước đầu: manifest/chữ ký riêng theo target
`release-manifest-TARGET.json[.minisig]`; tên gói dùng target triple Rust đầy đủ.
Gói binary chỉ chứa hai executable; source/tài liệu/config phát hành riêng.
Code hiện ở `src/cli/commands/update.rs` và `src/cli/commands/update/`.
Đường dẫn có thể cấu hình; lock chung installer/updater là
`<install_root>/.operation.lock`. Recovery sau crash hiện dừng và yêu cầu xử lý
theo runbook, chưa tự resume. `--check`, `--dry-run`, chọn version và rollback
binary cùng schema đã có code; release đổi migration history bị chặn trước stop
service. Chưa nghiệm thu trên VPS production.

## 1. Hiện trạng cần xử lý

- Có hai binary `webshop` (CLI) và `webshop-server` (HTTP).
- Cargo package hiện là 1.1.0; version release phải thống nhất với tag.
- Chưa có GitHub Actions build/release hoặc command update.
- `webshop server` còn placeholder; systemd phải chạy binary server thực.
- Cấu hình hiện tìm `.env` theo working directory và có fallback ở home;
  cần đường dẫn cấu hình production tường minh, không phụ thuộc cwd.
- CLI migration SQLx đã có; lịch sử migrations từng thay đổi/xóa nhiều bảng.
  Release đầu phải khai báo baseline tương thích, không cho updater tự chữa
  checksum hoặc xóa `_sqlx_migrations` để vượt lỗi.
- Một số module nghiệp vụ/importer chưa hoàn tất. Có updater không đồng nghĩa
  toàn backend đã đủ điều kiện vận hành bán hàng thật; release notes phải nêu rõ.

## 2. Mã nguồn phục vụ release nằm trong dự án

Thư mục `releases/` đặt ngay tại root repo, được quản lý bằng Git cùng mã nguồn
backend. Đây là nơi chứa công cụ, mẫu và hướng dẫn phát hành:

```text
releases/
  README.md                 # quy trình build, phát hành, cài đặt và recovery
  manifest.schema.json      # schema manifest mà updater kiểm tra
  packaging/                # danh sách file, cấu trúc gói source/binary
  systemd/                  # mẫu webshop.service và service phụ nếu có
  scripts/                  # build/package/verify và installer lần đầu
  templates/                # update.toml.example, config mẫu, release notes
src/cli/
  commands/update.rs        # adapter lệnh webshop update dự kiến
  update/                   # download/verify/state/service/backup/rollback
.github/workflows/
  release.yml               # CI gọi công cụ trong releases/
```

Code Rust của updater nằm trong crate hiện tại, không tạo một bản backend sao
chép bên trong `releases/`. Các script đóng gói dùng source tại đúng tag/commit,
không lấy file chưa commit trong working tree. Không lưu nhiều bản sao toàn bộ
source ở `releases/vX.Y.Z/src`; Git tag xác định mã nguồn từng phiên bản.

Gói mã nguồn hoàn chỉnh được tạo từ tag, bao gồm chính thư mục `releases/` và
hướng dẫn để build/cài trên VPS. Gói source và binary sinh ra đặt tại
`releases/dist/`, đưa vào `.gitignore` và upload lên GitHub Releases. Staging tạm
ở `releases/staging/` cũng được ignore. Không commit binary, archive, database
backup hoặc khóa ký riêng; chỉ commit công cụ và mẫu không có secrets.

`releases/` trong repo là mã nguồn công cụ phát hành. `<install_root>/releases/`
trên VPS là nơi các phiên bản đã cài chạy thực tế; hai đường dẫn có nhiệm vụ
khác nhau, không yêu cầu VPS clone repo để update bằng binary.

### 2.1. Gói phát hành theo tag

Mỗi tag ổn định `vMAJOR.MINOR.PATCH` tạo GitHub Release bất biến:

| Artifact | Nội dung |
|---|---|
| webshop-vX.Y.Z-source.tar.gz | Source đã lọc từ tag, Cargo.lock, migrations, docs, releases/ và hướng dẫn build/cài VPS |
| webshop-vX.Y.Z-linux-x86_64-gnu.tar.gz | Hai binary release, cấu hình mẫu, unit systemd mẫu, license và thông tin build |
| webshop-vX.Y.Z-linux-aarch64-gnu.tar.gz | Tương tự cho VPS ARM64 nếu CI đã kiểm thử kiến trúc này |
| release-manifest.json | Version, git SHA, target, OS/libc tối thiểu, hash/size artifact, schema compatibility và upgrade policy |
| release-manifest.json.minisig | Chữ ký Ed25519 của manifest, khóa ký giữ trong CI secret |
| SHA256SUMS | Hash artifact để người vận hành kiểm tra thủ công |

Chỉ công bố target đã build và smoke-test thực sự. Chọn glibc baseline cụ thể
cho Debian/Ubuntu, kiểm tra trên image tối thiểu được hỗ trợ; không ghi chung
"mọi Linux". musl chỉ thêm sau khi đã thử TLS/SQLx/DNS đầy đủ.

GitHub source archive tự sinh không đủ để làm gói triển khai. Gói binary cho phép
VPS update không cần Rust/compiler. Không đưa `.env`, dump SQL chứa dữ liệu,
uploads, private key, cấu hình MCP/Codex hoặc target build vào release.

## 3. Phương án đã thống nhất và bố trí VPS

Phương án người dùng đã chọn: GitHub Actions build core từ source tại tag;
VPS tải gói binary đã ký, giải nén đúng vị trí, nâng cả CLI/server và restart.
Không cần Rust/compiler hay chạy cargo build trên VPS. Source tương ứng được
phát hành riêng để tra cứu/build lại; có thể cài kèm vào source/ nếu có nhu cầu,
không bắt buộc tải source cho mỗi lần update binary.

Đường cài đặt là cấu hình `install_root`, không hard-code /opt. Ví dụ dùng SSD
phụ đã mount tại /home/data:

```text
/home/data/webshop/
  releases/
    vX.Y.Z/
      bin/
        webshop
        webshop-server
      source/              # tùy chọn: source archive đúng tag đã xác minh
      release-manifest.json
      README.md
  current -> releases/vX.Y.Z/
  previous -> releases/...
  shared/
    webshop.env            # cấu hình và secrets runtime
    uploads/               # dữ liệu bền vững
  backups/                 # backup DB + manifest, quyền hạn chế
  update-state.json        # journal update
/etc/webshop/update.toml    # bootstrap config, root sở hữu
/run/lock/webshop-update.lock
/usr/local/bin/webshop -> /home/data/webshop/current/bin/webshop
```

Cấu hình dự kiến:

```toml
install_root = "/home/data/webshop"
env_file = "/home/data/webshop/shared/webshop.env"
uploads_dir = "/home/data/webshop/shared/uploads"
backup_dir = "/home/data/webshop/backups"
service_name = "webshop.service"
```

Installer nhận đường dẫn tuyệt đối và sinh cấu hình systemd/updater nhất quán.
/opt/webshop chỉ là lựa chọn khác khi cài, không phải đường dẫn bắt buộc. Toàn
bộ ancestor của thư mục release phải có quyền an toàn: server user không sửa
được release, symlink hay config updater. SSD phải mount trước khi khởi động,
không có noexec; unit khai báo RequiresMountsFor cho install_root và shared.
Không mặc định bật ProtectHome=true nếu nó chặn đường /home/data đã chọn.

Service `webshop.service` chạy bằng user `webshop` không có quyền sửa release;
ExecStart ví dụ `/home/data/webshop/current/bin/webshop-server`. systemd khởi
động lại sau reboot, gửi SIGTERM và chờ graceful shutdown. Log dùng journald.
Updater chạy bằng root hoặc quyền sudo giới hạn; server không tự tải/nâng cấp
chính nó. Install-bin development là profile riêng với installer production.

Config truyền qua EnvironmentFile hoặc config path tường minh. Updater dùng
đường dẫn tuyệt đối, không đọc nhầm .env tại cwd. Không đổi JWT secret khi update;
giữ nguyên token/password hash và DB. Không ghi đè shared, uploads hoặc backups.
Không log database URL chứa credentials.

Domain DNS trỏ IP VPS; Nginx/Caddy nhận HTTPS và proxy tới cổng server ở loopback.
Không cấu hình web root vào releases/source. Đổi current/restart backend không
làm thay đổi DNS hoặc proxy upstream. Nginx static uploads chỉ cấu hình khi cần.

## 4. CLI dự kiến

```bash
webshop version                     # CLI/server build, git SHA, target
sudo webshop update --check         # kiểm tra bản mới, không mutation
sudo webshop update --dry-run       # tải metadata/kiểm tra upgrade plan, không đổi service/DB
sudo webshop update                 # nâng lên stable tương thích mới nhất
sudo webshop update --version 1.2.0  # chọn release ổn định cụ thể
sudo webshop update --rollback      # quay lại binary khi schema tương thích
sudo webshop status                 # service + version + DB + migration state
```

Tên flag là thiết kế, chưa dùng được hiện tại. Command không có prompt ở upgrade
thường lệ đã được policy cho phép: một lệnh thực hiện đủ các bước. Trường hợp
major version, migration phá hủy dữ liệu, baseline không khớp hoặc không có
đường rollback hợp lệ thì dừng trước mutation, chỉ rõ điều kiện cần giải quyết.
Không tự chọn prerelease hoặc downgrade. Không lấy branch main làm bản cập nhật.
Repo private dùng token qua environment/file hạn chế quyền, không qua argv/log;
không bắt buộc mở public repository để dùng release.

## 5. Quy trình một lần update

1. Khóa độc quyền; đọc journal để nhận biết update đang dở sau crash/reboot.
2. Xác định phiên bản đang chạy, kiến trúc, OS/glibc, dung lượng, quyền ghi,
   service state và cấu hình. Không giả version CLI chính là version server.
3. Lấy release stable; tải manifest/chữ ký qua HTTPS có timeout/size limit.
   Kiểm tra khóa công khai đã pin trong bản cài hiện tại; không tin khóa đi kèm
   artifact vừa tải. Checksum đơn lẻ không thay thế chữ ký.
4. Kiểm tra source repository, tag/version/target, upgrade path, minimum updater
   version và compatibility của migrations. Nếu updater quá cũ: dừng với hướng
   nâng cấp bootstrap được ký riêng; không tải rồi chạy script shell tùy ý.
5. Tải đúng artifact vào staging cùng filesystem với releases, xác minh hash/size;
   giải nén chống path traversal, symlink/hardlink ngoài root, decompression bomb.
6. Smoke-test binary `--version` và `config validate` không ghi DB; xác nhận hai
   binary cùng SHA/version. Kiểm tra schema hiện tại và pending migrations.
7. Nếu có migration DB: bật maintenance, dừng toàn bộ writer đã khai báo
   (HTTP/worker/scheduler), chờ drain. Lưu service nào vốn đang chạy để phục hồi
   đúng trạng thái. Với nhiều VPS cùng DB phải phối hợp writer, không chỉ khóa file.
8. Backup MariaDB nhất quán trước migration; dump routines/events/triggers khi
   cần, không lộ password trong process list. Kiểm tra exit status, file và manifest
   backup; test restore định kỳ trên DB tạm, không coi file tồn tại là đã đảm bảo.
9. Chạy migrator từ release mới với config production. MariaDB DDL có implicit
   commit: không tuyên bố toàn bộ schema upgrade atomic. Lưu journal từng giai đoạn.
10. Đổi symlink current bằng rename nguyên tử; binary CLI đang chạy vẫn từ bản cũ
    nhưng tiếp tục điều phối quá trình, không ghi đè executable tại chỗ.
11. Khởi động writer/dịch vụ đã khai báo bằng bản mới. Kiểm tra readiness thực sự
    gồm DB/schema và version endpoint đúng manifest; timeout/retry hữu hạn.
12. Nếu đạt: tắt maintenance, đánh dấu complete, giữ previous và backup theo policy.
    Ghi report version cũ/mới, SHA, migration range, backup ID và thời gian downtime.

Nâng cấp một VPS chấp nhận downtime ngắn; không hứa zero downtime. Nếu không có
schema migration vẫn cần drain/restart an toàn. Không xóa releases/backups đang
được journal/rollback tham chiếu. Không có mạng thì update fail và dịch vụ hiện tại
tiếp tục chạy nếu chưa bước vào maintenance.

## 6. Database và rollback

- Từ baseline release production trở đi: migration đã phát hành bất biến, không
  sửa/xóa file applied và không chạy down tự động trong update thường lệ.
- Dùng expand/contract cho schema: bản mới thêm cột/bảng tương thích trước;
  xóa/đổi nghĩa chỉ ở release riêng sau cửa sổ rollback đã công bố.
- Manifest khai báo baseline, min/max schema và compatibility bản previous.
  CLI kiểm tra trạng thái thực bằng SQLx history, không chỉ tin version text.
- Health check fail: chỉ tự đổi binary về previous nếu schema vẫn tương thích.
  Nếu migration đã áp dụng một phần/không tương thích, giữ maintenance và báo
  đường phục hồi; không bật binary cũ lên schema sai.
- Không tự restore database sau khi dịch vụ mới đã nhận ghi: có thể mất dữ liệu
  đơn hàng mới. Restore DB là thao tác recovery tường minh, xác định downtime,
  điểm khôi phục và backup cụ thể. Không dùng down để giả vờ rollback dữ liệu.
- Mỗi migration có checklist lock/table rebuild, thời gian dự kiến, dung lượng,
  tác động và kiểm thử upgrade từ baseline supported. Không tự chạy import WP
  hoặc reset/seed production trong update.

## 7. CI và bảo mật phát hành

- Workflow PR: format, cargo check, unit và integration tests với MariaDB tạm.
- Workflow release từ tag protected: `cargo build --release --locked`, test
  package/version/CLI, smoke-test server health trên target được hỗ trợ.
- Checkout đúng tag/SHA; publish release chỉ khi toàn bộ job bắt buộc đạt.
  Tag và assets không được thay bằng nội dung khác cùng version.
- Khóa ký chỉ ở job phát hành được bảo vệ, tách khỏi build PR không tin cậy.
  Phát hành provenance và SBOM khi toolchain hỗ trợ; pin action theo SHA.
- Update không chạy script từ release notes/manifest; chỉ thực hiện action
  updater đã triển khai và kiểm tra. Không dùng `curl | sh` cho update thường lệ.
- Key rotation có manifest chuyển khóa được khóa cũ ký và chính sách thu hồi;
  không nhận khóa mới chưa có trust chain.

## 8. Các bước triển khai

1. Chốt hệ điều hành/kiến trúc VPS, đường cài đặt, tên systemd service, backup
   location và source repository visibility; tạo test VM giống production.
2. Hoàn thiện version/build-info, config validate với config path tường minh,
   health/version endpoint; rà graceful shutdown HTTP/worker.
3. Tạo `releases/` theo mục 2; viết unit systemd và installer lần đầu chạy được từ source hoặc binary release;
   giữ secrets/data bên ngoài releases. Cài mới và restore phải có runbook.
4. Tạo manifest schema, packaging source/binary và mẫu trong `releases/`;
   CI release gọi các công cụ này, tạo artifacts tại `releases/dist/` và ký manifest.
5. Implement updater trong `src/cli/commands/update.rs` và `src/cli/update/`:
   discovery/download/verify/staging/lock/journal trước;
   rồi service drain, backup/migrate/switch/readiness/rollback và status.
6. Kiểm thử vA→vB trên VM; mô phỏng crash/reboot ở từng phase, tải hỏng, chữ ký
   sai, thiếu disk, migration fail, DB unreachable, health fail và concurrent update.
7. Restore backup lên MariaDB tạm và đối soát users/orders/payment; không thử
   recovery bằng cách phá production.
8. Release candidate chạy staging, ký tag stable đầu tiên sau khi acceptance đạt.

## 9. Điều kiện nghiệm thu trên VPS

- Cài mới không cần source/Rust khi dùng binary package, service lên sau reboot.
- Gói source chứa đủ `releases/`, Cargo.lock và migrations để build/cài từ tag;
  release tooling nằm trong repo, artifacts sinh ra không nằm trong lịch sử Git.
- `webshop update --check` không ghi DB, không restart dịch vụ.
- Một lệnh update nâng cả CLI/server đúng release, giữ config/uploads/DB.
- Update cùng phiên bản là no-op; hai updater không chạy đồng thời.
- Chữ ký/hash sai bị chặn trước stop service; release không tương thích bị từ chối.
- Readiness fail có rollback binary tương thích hoặc maintenance rõ ràng;
  không có thông báo thành công nếu migration/backup/service chưa đạt.
- Đã thử upgrade history thật, restart, backup và restore trên môi trường giống VPS.
- Báo cáo kiểm thử phân biệt artifact build được với khả năng vận hành thật.

Sau khi triển khai, thao tác vận hành thường lệ dự kiến:

```bash
sudo webshop update --check
sudo webshop update
sudo webshop status
```
