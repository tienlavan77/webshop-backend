# Ánh xạ identity WordPress sang Webshop

Tài liệu vận hành cho schema/CLI của backend này. Không phải xác nhận cutover
production. Trước cutover cần rehearsal trên bản sao database, backup đã thử restore,
kiểm tra phiên bản/collation và chốt policy xung đột thực tế.

## Migration schema

`webshop migrate` chạy SQLx migration ở `migrations/`. Các migration hiện hữu của
`users`, `roles`, `user_roles`, `refresh_tokens` được giữ nguyên checksum. Các
migration cũ của `app_settings` và `projects` đã được loại bỏ vì thuộc hệ thống
legacy, không còn là boundary của Webshop. Migration cấp admin/reset password cá nhân và worker được loại
khỏi bộ chạy mới; xem [migration-history](migration-history/README.md).

Sáu migration mới, mỗi file một DDL để giảm phạm vi lỗi DDL MariaDB:

1. `wordpress_import_runs`: receipt, định danh nguồn, lựa chọn bảng, registry role.
2. `users.legacy_status`: giữ trạng thái gốc; không suy ra email đã xác minh.
3. `user_profiles`: thông tin hiển thị, tên, website, locale.
4. `user_metadata`: raw key/value, NULL, dòng trùng, umeta_id và provenance.
5. `user_capabilities`: quyền boolean trực tiếp (bao gồm false).
6. `legacy_id_mappings`: ID nguồn -> ID đích, fingerprint, receipt.

WP-006 thêm migration `content_items` và `content_metadata`, cùng CLI
`webshop wordpress-articles` để nhập riêng WordPress posts/pages. CLI chỉ nhận
`post_type IN ('post','page')`, resolve author qua `legacy_id_mappings` của WP-005,
resolve parent sau khi tạo toàn bộ mapping, và giữ raw `postmeta` theo `meta_id`.

Không có down migration phá hủy dữ liệu cho sáu bước mới. DDL MariaDB không phải
một transaction hoàn chỉnh: nếu migration lỗi, dừng, backup và kiểm tra schema/dirty
version trước khi phục hồi. Không xóa `_sqlx_migrations` hay đổi checksum. Từ thư mục
repo, dùng CLI Webshop để migration; `sqlx migrate run` trực tiếp không có cơ chế
xác minh lịch sử đã retire của Webshop.

## Lệnh

Dùng binary vừa build; không nhầm với CLI `forgerust` đã cài ở hệ thống.
Target lấy từ `DATABASE_URL` của môi trường/`.env` theo `Settings::from_env()`.
Kiểm tra đúng target trước khi chạy migration. CLI có thể đọc fallback
`~/.config/webshop/.env` nếu thiếu cấu hình.

```bash
cargo run --bin webshop -- migrate
cargo run --bin webshop -- wordpress-import \
  --host 127.0.0.1 --port 3306 \
  --database in_test --user tinsinhphucer --prefix shop_ \
  --source-system wordpress_in_test \
  --map 'shop_users:users->users' \
  --map 'shop_usermeta:usermeta->user_metadata' \
  --map 'shop_options:roles->roles' \
  --role-map 'administrator=admin' \
  --batch-size 500 --dry-run
```

Ví dụ role-map phải khớp registry/source thật, không phải seed role mặc định.
Chỉ role được khai báo bằng `--role-map` mới được chuyển sang role Webshop.
Role WordPress khác vẫn được giữ trong raw metadata/registry nhưng không được cấp
quyền Webshop. Dùng `ROLE=-` để ghi rõ một role không được cấp quyền.
Không tự nâng `administrator`, custom role hoặc capability thành admin. Ánh xạ
`roles` đọc **duy nhất** option `<prefix>user_roles`, không import toàn bộ options.
Capability kế thừa từ role WP không tự biến thành quyền Webshop. Middleware hiện
chỉ thực thi RBAC Webshop; bảng direct capabilities được bảo tồn cho policy sau.

Password nguồn nhập ẩn; automation có thể cung cấp `WP_PASSWORD`. Không đưa
password vào tham số, git hoặc log. Nguồn chỉ cần SELECT trên các bảng đã chọn.
Đích cần quyền migration khi tạo schema và SELECT/INSERT/UPDATE khi import.
Dùng TLS được kiểm chứng khi kết nối remote; nếu môi trường yêu cầu tùy chọn TLS
riêng chưa được CLI này hỗ trợ, chạy qua endpoint/tunnel đã kiểm chứng trước.

`--dry-run` và `--confirm` loại trừ nhau. Sau rehearsal và đối soát, thay
`--dry-run` bằng `--confirm` để ghi. Cả hai dùng cùng phép ánh xạ và constraint.
Dry-run **thực thi SQL trên target trong transaction rồi rollback**: không giữ
user/metadata/receipt; AUTO_INCREMENT có thể có khoảng trống, cần write privileges
và có thể giữ row lock. Không dùng dry-run thay cho một database staging riêng.
Target có trigger bị từ chối để tránh side effect ngoài phép ánh xạ chuẩn.

Chỉ import users:

```bash
cargo run --bin webshop -- wordpress-import \
  --database in_test --user tinsinhphucer --prefix shop_ \
  --source-system wordpress_in_test \
  --map 'shop_users:users->users' --dry-run
```

## Import articles/pages (WP-006)

Sau khi WP-005 đã commit và đã chạy `webshop migrate`, chạy rehearsal:

```bash
WP_PASSWORD='mat_khau_wp' webshop wordpress-articles \
  --host 127.0.0.1 --port 3306 \
  --database in_test --user tinsinhphucer --prefix shop_ \
  --source-system wordpress_in_test \
  --source-users shop_users \
  --posts-table shop_posts \
  --postmeta-table shop_postmeta \
  --batch-size 500 --dry-run
```

`--source-users` phải đúng tên bảng đã dùng ở mapping WP-005; không dùng ID
WordPress trực tiếp. Chỉ đổi `--dry-run` thành `--confirm` sau khi kiểm tra số
post/page, author, parent và metadata trong report. Import tự loại custom post type,
attachment và revision; không rewrite HTML, shortcode, GUID hoặc URL.

Import metadata sau khi đã có user mappings:

```bash
cargo run --bin webshop -- wordpress-import \
  --database in_test --user tinsinhphucer --prefix shop_ \
  --source-system wordpress_in_test --source-users-table shop_users \
  --map 'shop_usermeta:usermeta->user_metadata' \
  --map 'shop_options:roles->roles' \
  --role-map 'administrator=admin' --dry-run
```

Bảng chưa chọn không được import. Target tên khác ngoài schema cho phép bị từ chối,
không tạo tùy tiện một bảng không có contract của Rust backend.

## Bảo toàn và khôi phục

- Chỉ nhận InnoDB: source snapshot REPEATABLE READ + READ ONLY. Không đổi source.
- Đọc theo khóa tăng dần, tối đa 5000 dòng mỗi trang. **Mọi trang dùng chung một
  transaction đích**, không commit dở dang. Cần dự trù undo/lock cho toàn bộ identity
  dataset; rehearsal dung lượng/thời gian trước khi chạy trên site lớn.
- Named lock chặn hai importer cùng target. Dừng ghi identity trên Webshop trong
  cửa sổ import/cutover; lock này không chặn ứng dụng khác tự ghi database.
- Khi lỗi, rollback mọi thay đổi của lần chạy. Thông báo chỉ chứa loại lỗi/ID nguồn,
  không chứa hash/email/private metadata. Sửa nguyên nhân trên clone/quy tắc rồi
  chạy lại. Không có checkpoint đã commit giữa các trang; retry chạy lại từ đầu.
- COMMIT mất kết nối có thể chưa biết kết quả: chạy lại cùng selection/source-system.
  Mapping/fingerprint ngăn nhân đôi và ghi đè source đã thay đổi.
- Sau commit, không chạy SQL down để rollback. Restore backup target trước cutover;
  khi đã nhận write mới phải có kế hoạch phục hồi riêng để không mất write đó.
- Registry, metadata và source fingerprints giữ nguồn gốc; giới hạn quyền truy cập
  vì raw metadata có thể chứa token/session hoặc thông tin riêng. Token WP giữ như
  dữ liệu legacy, không dùng để xác thực hay làm refresh token Webshop.

Mỗi receipt `wordpress_import_runs` chứa run ID và counts. CLI trả counts inserted/
existing và số duplicate profile keys. Mọi source user/meta được kiểm tra trước
commit; hash/dữ liệu raw so sánh trong bộ nhớ, không in ra. User IDs được cấp mới,
không giả định ID WordPress bằng ID Webshop.

Các dữ liệu xung đột (email/username trùng theo collation target, email rỗng, zero
registration date, orphan metadata, dữ liệu quá dài, hash không hỗ trợ, serialized
capabilities hỏng) làm cả lần chạy thất bại. Không tự đổi email, merge tài khoản,
đặt password mới, cắt chuỗi hay bỏ dòng. Usermeta trùng vẫn lưu đủ; profile/capability
promotion chọn `umeta_id` nhỏ nhất. PHP object/reference không được thực thi; plugin
payload chưa phân loại được giữ raw. Multisite/capabilities khác prefix bị chặn,
cần thiết kế site-scoped riêng trước khi tiếp tục.

Source-system gắn với server/database cụ thể. Không đổi namespace để bỏ qua lỗi
source drift, cũng không dùng lại namespace cho site khác. Đổi role-map/prefix sau
khi đã import metadata bị từ chối qua transform fingerprint; đó là một thay đổi
phân quyền cần quy trình riêng, không phải retry migration.

## Authentication và cutover

Hash WP được giữ nguyên: PHPass `$P$`/`$H$`, bcrypt `$2a$`/`$2b$`/`$2y$`, WordPress
6.8 `$wp$2y$`, và Argon2id có giới hạn tài nguyên. Plaintext, MD5/plugin format chưa
hỗ trợ bị chặn; cần policy compatibility/reset riêng. Sau login đúng, hash legacy
được nâng lên Argon2id bằng UPDATE so sánh hash cũ, không ghi đè password change
đồng thời. Không thể chuyển hash sang Argon2id nếu không có password đúng.

**Tài khoản nhập mới mặc định inactive.** Import không tự cutover hay kích hoạt
đăng nhập. Sau đối soát dữ liệu/role và kiểm thử auth trên staging, mới kích hoạt
những user thuộc run users đã kiểm tra, theo policy `legacy_status` đã chốt.
Ví dụ SQL để reviewer xem trước (không tự chạy):

```sql
SELECT u.id, u.username, u.legacy_status, u.is_active
FROM users u JOIN legacy_id_mappings m
  ON m.target_table='users' AND m.target_id=u.id
WHERE m.import_run_id = '<reviewed-users-run-id>';
```

WordPress ghi tiếp sau snapshot sẽ không được đồng bộ tự động. Cutover cần tạm dừng
identity writes ở nguồn và đích, rehearsal/final import theo kế hoạch được đối soát.
Đổi source data sau import được coi là drift và bị chặn, không phải live sync.

## Kiểm thử

Không dùng `.env` production cho suite này. Integration tests cần một MariaDB riêng
với account admin được chỉ định bằng biến test; fixtures tự tạo/xóa database riêng.

```bash
cargo fmt --check
cargo check --all-targets
cargo test --lib
WEBSHOP_IMPORT_TEST_ADMIN_URL='mysql://root@127.0.0.1:33367/mysql' \
  cargo test --lib mariadb_ -- --ignored --test-threads=1
```

`#[ignore]` mặc định bảo vệ môi trường không có database thử nghiệm; phải chạy suite
ignored riêng và ghi kết quả thực tế trước khi đưa lên site. Chưa có dữ liệu audit
của database production trong report này; không suy ra production đã được migrate.
