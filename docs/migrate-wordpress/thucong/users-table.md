# Kế hoạch schema và chuyển đổi user/customer WordPress

Tài liệu này thiết kế mô hình user mới cho Webshop và quy trình chuyển đổi an toàn từ WordPress/WooCommerce. Customer đã đăng ký được tích hợp vào `users` bằng role `customer`; không giữ bảng `customers` riêng. Guest checkout không tạo user.

## 1. Mô hình đích

```text
users
├── user_profiles       (0..1)
├── user_addresses      (0..n)
├── user_roles          (n..n roles)
└── refresh_tokens      (0..n)

guest
└── orders.customer_email + order_addresses
```

Phân chia trách nhiệm:

- `users`: identity, đăng nhập và trạng thái tài khoản.
- `user_profiles`: dữ liệu cá nhân/customer không dùng để xác thực.
- `roles`, `user_roles`: RBAC; role `customer` là role thông thường.
- `user_addresses`: địa chỉ đã lưu của user đăng ký.
- `refresh_tokens`: token đã băm, phục vụ refresh/logout/rotation.
- `orders` và `order_addresses`: snapshot của guest hoặc địa chỉ tại thời điểm đặt hàng.

Không tạo user cho guest và không join ngược snapshot order vào địa chỉ hiện tại của user.

## 2. Schema `users`

| Trường | Kiểu | Ý nghĩa |
|---|---|---|
| `id` | `BIGINT UNSIGNED` | ID Webshop |
| `username` | `VARCHAR(100)` | Tên đăng nhập duy nhất |
| `email` | `VARCHAR(191)` | Email liên hệ, cho phép trùng giữa các tài khoản |
| `password_hash` | `VARCHAR(255)` | Hash hiện tại; WordPress hash được giữ nguyên lúc import |
| `is_active` | `BOOLEAN` | Cho phép đăng nhập |
| `account_status` | `VARCHAR(30)` | `active`, `blocked`, `pending`, `deleted` |
| `created_at` | `TIMESTAMP(6)` | Thời gian tạo UTC |
| `updated_at` | `TIMESTAMP(6)` | Thời gian cập nhật UTC |

Schema đề xuất:

```sql
CREATE TABLE users (
    id BIGINT UNSIGNED NOT NULL AUTO_INCREMENT,
    username VARCHAR(100) NOT NULL,
    email VARCHAR(191) NOT NULL,
    password_hash VARCHAR(255) NOT NULL,
    is_active BOOLEAN NOT NULL DEFAULT TRUE,
    account_status VARCHAR(30) NOT NULL DEFAULT 'active',
    created_at TIMESTAMP(6) NOT NULL DEFAULT CURRENT_TIMESTAMP(6),
    updated_at TIMESTAMP(6) NOT NULL DEFAULT CURRENT_TIMESTAMP(6)
        ON UPDATE CURRENT_TIMESTAMP(6),
    PRIMARY KEY (id),
    UNIQUE KEY uq_users_username (username),
    KEY idx_users_email (email),
    KEY idx_users_status (account_status, is_active),
    CONSTRAINT chk_users_status
        CHECK (account_status IN ('active', 'blocked', 'pending', 'deleted'))
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_unicode_ci;
```

Không đổi WordPress password hash thành Argon2id khi chưa biết plaintext password. Auth service phải xác minh legacy hash có kiểm soát và rehash sau lần đăng nhập thành công.

## 3. Schema `user_profiles`

Một user có tối đa một profile. Các trường đều có thể NULL vì dữ liệu WordPress thường thiếu.

| Trường | Kiểu | Ý nghĩa |
|---|---|---|
| `user_id` | `BIGINT UNSIGNED` | PK và FK tới `users.id` |
| `first_name` | `VARCHAR(100)` | Tên |
| `last_name` | `VARCHAR(100)` | Họ |
| `full_name` | `VARCHAR(255)` | Tên đầy đủ/hiển thị |
| `phone` | `VARCHAR(40)` | Số điện thoại |
| `customer_code` | `VARCHAR(64)` | Mã customer duy nhất nếu có |
| `avatar_media_id` | `BIGINT UNSIGNED NULL` | FK tới `media_files.id` |
| `gender` | `VARCHAR(20) NULL` | Giới tính nếu nguồn có |
| `date_of_birth` | `DATE NULL` | Ngày sinh nếu nguồn có |
| `company_name` | `VARCHAR(255) NULL` | Tên công ty |
| `tax_number` | `VARCHAR(50) NULL` | Mã số thuế |
| `website` | `VARCHAR(255) NULL` | Website |
| `bio` | `TEXT NULL` | Giới thiệu |
| `locale` | `VARCHAR(20) NULL` | Ngôn ngữ |
| `timezone` | `VARCHAR(64) NULL` | Múi giờ |
| `created_at`, `updated_at` | `TIMESTAMP(6)` | Thời gian UTC |

```sql
CREATE TABLE user_profiles (
    user_id BIGINT UNSIGNED NOT NULL,
    first_name VARCHAR(100) NULL,
    last_name VARCHAR(100) NULL,
    full_name VARCHAR(255) NULL,
    phone VARCHAR(40) NULL,
    customer_code VARCHAR(64) NULL,
    avatar_media_id BIGINT UNSIGNED NULL,
    gender VARCHAR(20) NULL,
    date_of_birth DATE NULL,
    company_name VARCHAR(255) NULL,
    tax_number VARCHAR(50) NULL,
    website VARCHAR(255) NULL,
    bio TEXT NULL,
    locale VARCHAR(20) NULL,
    timezone VARCHAR(64) NULL,
    created_at TIMESTAMP(6) NOT NULL DEFAULT CURRENT_TIMESTAMP(6),
    updated_at TIMESTAMP(6) NOT NULL DEFAULT CURRENT_TIMESTAMP(6)
        ON UPDATE CURRENT_TIMESTAMP(6),
    PRIMARY KEY (user_id),
    UNIQUE KEY uq_user_profiles_customer_code (customer_code),
    KEY idx_user_profiles_phone (phone),
    CONSTRAINT fk_user_profiles_user
        FOREIGN KEY (user_id) REFERENCES users(id) ON DELETE CASCADE,
    CONSTRAINT fk_user_profiles_avatar
        FOREIGN KEY (avatar_media_id) REFERENCES media_files(id) ON DELETE SET NULL
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_unicode_ci;
```

`full_name` là giá trị tổng hợp/hiển thị. Khi có `first_name` hoặc `last_name`, không tự xóa dữ liệu `full_name` nguồn nếu không có policy chuẩn hóa được duyệt.

## 4. RBAC: `roles` và `user_roles`

Giữ schema RBAC hiện tại. Seed idempotent các role cần dùng:

```text
admin
user
customer
```

Mỗi user WordPress được chuyển thành customer phải có dòng trong `user_roles` trỏ tới `roles.role_key='customer'`. Không thêm cột `is_customer` vào `users`.

## 5. Schema `user_addresses`

Địa chỉ đã lưu của user đăng ký không nằm trong `user_profiles`.

```sql
CREATE TABLE user_addresses (
    id BIGINT UNSIGNED NOT NULL AUTO_INCREMENT,
    user_id BIGINT UNSIGNED NOT NULL,
    address_type VARCHAR(20) NOT NULL DEFAULT 'shipping',
    recipient_name VARCHAR(255) NOT NULL,
    phone VARCHAR(40) NOT NULL,
    address_line VARCHAR(500) NOT NULL,
    ward VARCHAR(150) NULL,
    district VARCHAR(150) NULL,
    province VARCHAR(150) NOT NULL,
    country_code CHAR(2) NOT NULL DEFAULT 'VN',
    postal_code VARCHAR(20) NULL,
    is_default BOOLEAN NOT NULL DEFAULT FALSE,
    created_at TIMESTAMP(6) NOT NULL DEFAULT CURRENT_TIMESTAMP(6),
    updated_at TIMESTAMP(6) NOT NULL DEFAULT CURRENT_TIMESTAMP(6)
        ON UPDATE CURRENT_TIMESTAMP(6),
    PRIMARY KEY (id),
    KEY idx_user_addresses_user (user_id),
    KEY idx_user_addresses_default (user_id, address_type, is_default),
    CONSTRAINT fk_user_addresses_user
        FOREIGN KEY (user_id) REFERENCES users(id) ON DELETE CASCADE,
    CONSTRAINT chk_user_addresses_type
        CHECK (address_type IN ('billing', 'shipping'))
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_unicode_ci;
```

Mỗi user có thể có nhiều địa chỉ. Nếu cần một địa chỉ mặc định cho mỗi loại, service phải bảo đảm chỉ một dòng `is_default=true` trong transaction.

## 6. Nguồn WordPress và mapping

| WordPress | Webshop |
|---|---|
| `shop_users.ID` | mapping → `users.id` |
| `user_login` | `users.username` |
| `user_email` | `users.email` |
| `user_pass` | `users.password_hash`, giữ nguyên legacy hash |
| `user_registered` | `users.created_at` sau parse UTC |
| `user_status` | `users.is_active`/`account_status` theo policy |
| `display_name` | `user_profiles.full_name` |
| `first_name` usermeta | `user_profiles.first_name` |
| `last_name` usermeta | `user_profiles.last_name` |
| `nickname` usermeta | `extra metadata` hoặc bỏ sau review |
| `description` usermeta | `user_profiles.bio` |
| `user_url` usermeta | `user_profiles.website` |
| `locale` usermeta | `user_profiles.locale` sau validate |
| `billing_phone`/`shipping_phone` | profile phone hoặc address snapshot theo policy |
| WordPress role `administrator` | Webshop role `admin` |
| WordPress role khác | role mapping bắt buộc; không tự cấp quyền |

Role `customer` được gán theo policy import user/customer đã duyệt. Không chuyển nguyên văn role WordPress thành quyền Webshop nếu không có `role-map`.

## 7. Extractor và transformer

Module migration phải đọc:

```text
shop_users
shop_usermeta
```

Extractor đọc user theo batch, usermeta theo batch hoặc query nhóm có giới hạn. Không dùng một query JOIN toàn bộ usermeta làm nhân bản user.

Transformer tạo:

```text
UserInput
    source_id, username, email, password_hash,
    is_active, account_status, created_at, updated_at

UserProfileInput
    source_user_id, first_name, last_name, full_name,
    phone, customer_code, avatar_source_id, locale, timezone, ...

UserRoleInput
    source_user_id, source_role, target_role

UserAddressInput
    source_user_id, address_type, recipient_name, phone,
    address_line, ward, district, province, country_code, postal_code
```

Parse `user_registered` theo DATETIME/TIMESTAMP thực tế của nguồn; chuẩn hóa UTC và báo lỗi nếu giá trị không hợp lệ. Không đọc DATETIME bằng Rust `String` khi SQL driver trả kiểu datetime.

## 8. Quy trình import an toàn

```text
1. Tạo/kiểm tra snapshot nguồn và quyền đọc.
2. Preflight schema, prefix, duplicate username và role mapping; cho phép email trùng.
3. Import users và ghi source entity mapping.
4. Import user_profiles sau khi user mapping tồn tại.
5. Seed/resolve roles rồi ghi user_roles.
6. Import user_addresses sau khi user mapping tồn tại.
7. Reconcile counts, foreign keys, uniqueness và fingerprints.
8. Commit một transaction đích; lỗi bắt buộc thì rollback toàn bộ run.
```

Không xóa hoặc ghi đè user đích khi fingerprint nguồn thay đổi. Lần chạy lại với fingerprint không đổi trả `existing`; conflict phải dừng và cần xử lý rõ ràng.

## 9. Xử lý duplicate và dữ liệu thiếu

- Username trùng: preflight fail, không tự gộp tài khoản. Email trùng được giữ nguyên cho từng user.
- Email khác chữ hoa/thường hoặc khoảng trắng: chuẩn hóa để kiểm tra nhưng giữ giá trị gốc trong báo cáo.
- Customer có `user_id` không tồn tại: lỗi mapping, không tạo liên kết giả.
- User không có email: chỉ cho phép nếu policy Webshop chấp nhận; không tự tạo email giả.
- Customer code trùng: conflict; không tự nối hai user.
- Usermeta lặp key: xác định rule ưu tiên và ghi cảnh báo; không lấy ngẫu nhiên.
- Role WordPress chưa có mapping: fail hoặc skip có lý do; không cấp `admin` mặc định.
- Password hash không hỗ trợ: giữ ở trạng thái legacy cần login rehash hoặc đánh dấu cần reset; không lưu plaintext.

## 10. Guest và order

Guest không đi qua `users`, `user_profiles` hoặc `user_addresses`:

```text
orders.user_id = NULL
orders.customer_email = email guest
order_addresses = snapshot billing/shipping
```

Đơn của user đăng nhập dùng `orders.user_id`. Snapshot địa chỉ order không thay đổi khi user sửa `user_addresses`.

## 11. Reconciliation và audit

Đối soát trước commit:

```text
source users = inserted + existing + explicitly skipped
source profiles = inserted + existing + explicitly skipped
source roles = mapped + explicitly skipped
source addresses = inserted + existing + explicitly skipped
```

Kiểm tra:

- mọi profile có user tồn tại;
- mọi address có user tồn tại;
- mọi user role có role tồn tại;
- username/customer_code không vi phạm unique; email được phép trùng;
- số user customer được gán role `customer` khớp báo cáo;
- password không xuất hiện trong log/report;
- mapping source ID và fingerprint có run ID/audit.

Chỉ báo commit thành công khi các lỗi bắt buộc bằng 0. Mọi skipped phải có mã lý do và source ID.

## 12. Migration schema và CLI

Khi database đã có dữ liệu, không sửa migration đã chạy. Tạo migration up/down riêng theo thứ tự:

```text
1. create/upgrade user_profiles
2. create user_addresses
3. add account_status/role customer nếu chưa có
4. migrate foreign keys orders/carts sang user_id khi module đó đã được rà soát
```

Không chạy migration consolidation cũ trên database mới nếu không có bảng `customers` nguồn đích để chuyển đổi. Sau khi schema mới được duyệt, CLI có thể dùng:

```bash
webshop wp --module users \
  --database=in_test --user=tinsinhphucer --prefix=shop_
```

Preflight không ghi dữ liệu. Chỉ chạy import sau khi báo cáo đạt:

```bash
webshop wp --module users \
  --database=in_test --user=tinsinhphucer --prefix=shop_ --confirm
```

Password database phải nhập qua cơ chế môi trường/secret hiện có, không ghi vào command history, log hoặc tài liệu.
