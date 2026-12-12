# Release contract for the Webshop CLI updater

Hợp đồng artifact cho updater; xem [hướng dẫn VPS](../install.md). Chưa có CI
publish/sign hoặc bootstrap production. Không có private signing key trong repo.

## Signed manifest format 1

Một manifest và chữ ký Minisign riêng cho mỗi target, ký đúng bytes bằng khóa
phát hành. Public key được pin trong config cài đặt qua kênh tin cậy.

```json
{
  "format": 1,
  "repository": "tienlavan77/webshop-backend",
  "version": "1.2.0",
  "git_sha": "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
  "minimum_updater": "1.1.0",
  "target": "x86_64-unknown-linux-gnu",
  "minimum_glibc": "2.31",
  "artifact": {
    "name": "webshop-v1.2.0-x86_64-unknown-linux-gnu.tar.gz",
    "size": 123456,
    "sha256": "REPLACE_WITH_64_LOWERCASE_HEX_CHARACTERS"
  },
  "migrations": {
    "20261215003900": "REPLACE_WITH_96_LOWERCASE_HEX_SQLX_CHECKSUM"
  },
  "binaries": {
    "bin/webshop": "REPLACE_WITH_64_LOWERCASE_HEX_CHARACTERS",
    "bin/webshop-server": "REPLACE_WITH_64_LOWERCASE_HEX_CHARACTERS"
  }
}
```

Đây là minh họa contract, không phải manifest có thể sử dụng. `migrations` phải
liệt kê toàn bộ history baseline hỗ trợ và checksum, không chỉ migration cuối.
Không tự tạo checksum giả, bỏ migration retired hoặc sửa history production.

Archive chỉ có hai regular file trong `bin/`. Giới hạn archive 512 MiB, tổng file
giải nén 1.5 GiB. Không chấp nhận file phụ, duplicate, symlink/hardlink, path
traversal hoặc absolute path. Hash archive và binary đều SHA-256.

Asset names: `release-manifest-TARGET.json`,
`release-manifest-TARGET.json.minisig`, `webshop-vVERSION-TARGET.tar.gz`.
Updater lấy GitHub latest hoặc tag cụ thể; không dùng branch main hoặc release
notes làm lệnh thực thi. Gói phải chứa CLI và server build cùng commit/tag.

## Implementation boundary

Updater hiện hỗ trợ release cùng major và **không đổi migration history**.
Nâng schema bị chặn cho tới khi có backup/restore và migrator workflow được
kiểm thử. Lock/journal nằm tại install_root; installer tương lai dùng chung
`.operation.lock`. Recovery sau crash hiện cần người vận hành theo install.md.

Chưa được xem là production release chỉ vì code compile hoặc unit test pass.
Cần build target thật, ký/phát hành immutable, cài staging, chạy systemd upgrade,
thử downtime/reboot/readiness fail và kiểm tra quyền trên SSD mount thực tế.

## v1.1.1 tooling

`releases/package.py` đóng gói đúng commit sạch và tạo manifest/hash, đo yêu cầu
glibc thực tế từ binary. `examples/release_sign.rs` tạo key raw bên ngoài repo
với quyền 0600, ký và xác minh lại mỗi chữ ký; key raw được dùng lại cho release
sau, không sinh khóa mới mỗi lần ký. Không in hoặc commit key private.

GitHub Actions `Signed release` chạy thủ công với tag bất biến. Cần environment
`release`, secret `RELEASE_SIGNING_KEY_BASE64` (raw bytes base64) và variable
`RELEASE_PUBLIC_KEY` trùng khóa pin trong bootstrap. Workflow tạo draft để review.
Chưa cấu hình signing secrets trong GitHub bằng phiên làm việc này.

Config updater v1.1.1 chỉ cần install_root/public_key; site registry do installer
tạo. Legacy config một site còn được đọc để giữ tương thích. Hướng dẫn tải/cài
ở [install.md](../install.md); xem giới hạn nghiệm thu systemd/root tại đó.

## Một lệnh build và phát hành

Chạy tại root source checkout trên máy build (không phải VPS chạy binary):

```bash
cargo run --locked --bin webshop -- release --key /home/tienlavan/.config/webshop/release-v111.raw --public-key /home/tienlavan/.config/webshop/release-v111.pub --notes /duong/dan/release-notes.md --publish
```

Khi đã đăng ký CLI mới, dùng `webshop release` với các tham số tương tự.
`--source PATH` chọn checkout khác. Không chạy sudo. Máy build cần Rust/Cargo,
Python 3.11+, MariaDB tools (cho database test tạm), Git, GitHub CLI `gh` đã đăng
nhập và quyền push remote `origin` của repo `tienlavan77/webshop-backend`.

Trước khi chạy, cập nhật version trong Cargo.toml/Cargo.lock và commit toàn bộ
source thay đổi vào main. Lệnh không tự commit hoặc tăng version. Khóa ký giữ
ngoài repo; dùng khóa hiện có khớp public key pin của updater.

Pipeline: build 3 binary → build signer → package/sign source và binary →
preflight MariaDB/API/schema/bootstrap → xác nhận HEAD không đổi → tag → atomic
push main/tag → tạo draft và upload assets → publish GitHub Release. Mọi bước
phải thành công trước bước tiếp theo. Bỏ `--publish` để chỉ tạo gói local đã
kiểm tra. Không có tùy chọn bỏ qua preflight. Không tự deploy/update VPS.

Gói nằm ở `releases/dist/vVERSION/`. Gói/tag/release có sẵn bị từ chối, không
xóa hoặc ghi đè. Nếu upload lỗi sau push, tag có thể đã lên GitHub và draft
được giữ lại để kiểm tra; lệnh không tự xóa bằng chứng hoặc publish draft lỗi.
Preflight local không bao gồm full root/systemd end-to-end trên VPS staging.
