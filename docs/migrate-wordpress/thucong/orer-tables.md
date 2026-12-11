# Schema và kế hoạch chuyển đổi đơn hàng WooCommerce

Tài liệu kế hoạch, chưa tạo SQL migration hoặc triển khai importer theo schema này. Tên file giữ đúng yêu cầu: orer-tables.md.

## 1. Phạm vi và nguồn

Các bảng đích là nghiệp vụ bán hàng chung của Webshop, không dành riêng cho WordPress. Không chuyển cart/session, không tạo user cho guest.

Đã kiểm tra .forgerust/tmp/wp-schema.sql: có shop_posts, shop_postmeta, shop_woocommerce_order_items, shop_woocommerce_order_itemmeta, shop_wc_order_stats. Không tìm thấy CREATE TABLE shop_wc_orders hoặc shop_wc_order_addresses trong dump schema đã kiểm tra. Nguồn mặc định cho dump này là legacy; khi đọc database khác phải phát hiện lại HPOS và cấu hình nguồn chính, không import hai storage trùng nhau.

| Nguồn | Vai trò |
|---|---|
| posts: shop_order | Đơn hàng, trạng thái, thời gian |
| postmeta của order | Customer user ID, email, billing/shipping, tiền, currency, payment |
| woocommerce_order_items | Dòng line_item, shipping, fee, coupon, tax |
| woocommerce_order_itemmeta | Số lượng, giá, thuế, product/variation, lựa chọn của dòng |
| comments với comment_type=order_note | Ghi chú đơn hàng, không nhập như comment CMS |
| commentmeta | Cờ ghi chú gửi khách và metadata cần thiết |
| posts: shop_order_refund + metadata/items | Hoàn tiền và các dòng hoàn |
| wc_order_stats và các lookup | Chỉ đối soát; không dùng làm nguồn đầy đủ |

Mọi ID nguồn đi qua migration_entity_maps theo source identity (site/database/prefix), loại entity và source ID. Không đồng nhất wc_customer_lookup.customer_id với users.ID.

## 2. Các bảng cơ bản

| Bảng | Trách nhiệm |
|---|---|
| orders | Header, user/email, trạng thái, currency, tổng tiền và thời gian |
| order_items | Snapshot hàng đã mua và phân bổ thuế |
| order_addresses | Snapshot billing/shipping của đơn |
| order_adjustments | Phí bổ sung và dữ liệu điều chỉnh |
| order_coupons | Mã coupon và số tiền giảm của đơn |
| order_notes | Ghi chú, quyền hiển thị và tác giả |
| payments | Bản ghi thanh toán lịch sử |
| shipments | Bản ghi phương thức giao hàng/tracking nếu có |
| refunds | Header hoàn tiền, phương thức hoàn và trạng thái |
| refund_items | Các dòng sản phẩm/phí/shipping được hoàn |

Không tạo order_status_history khi nguồn chưa có lịch sử đáng tin cậy; không suy diễn lịch sử từ trạng thái cuối.

## 3. Quy ước schema

- Tiền dùng DECIMAL(19,4); quantity dùng DECIMAL(19,4). Transformer dùng decimal chính xác, không f64.
- Mọi thời gian DATETIME(6) là UTC. Không giả định ngày local của WordPress là UTC.
- FK user/product/variant có thể NULL để giữ lịch sử khi tài khoản/sản phẩm không tồn tại. Xóa order mặc định bị RESTRICT ở bảng con: chỉ xóa qua quy trình nghiệp vụ được kiểm soát.
- Dữ liệu source ID, fingerprint, run ID đặt trong hạ tầng migration_* thay vì ép ID WordPress làm khóa nghiệp vụ.
- created_at/updated_at có thể dùng giá trị nguồn. Chỉ định thời gian import ở audit.
- Các CHECK status phải được chốt theo tập trạng thái thực tế trước khi tạo migration; status lạ không tự đổi thành pending.
- Snapshot được bảo toàn khi sửa user, product, giá hoặc địa chỉ hiện tại.

## 4. Schema SQL đề xuất

### 4.1. orders

Các nhóm cột: định danh; chủ đơn; trạng thái; currency; tổng tiền trước/sau giảm; thuế/phí/shipping; thời gian.

```sql
CREATE TABLE orders (
    id BIGINT UNSIGNED NOT NULL AUTO_INCREMENT,
    order_number VARCHAR(100) NOT NULL,
    user_id BIGINT UNSIGNED NULL,
    customer_email VARCHAR(320) NULL,
    currency_code CHAR(3) NOT NULL,
    order_status VARCHAR(40) NOT NULL,
    payment_status VARCHAR(30) NOT NULL DEFAULT 'unknown',
    prices_include_tax BOOLEAN NOT NULL DEFAULT FALSE,
    subtotal_amount DECIMAL(19,4) NOT NULL,
    discount_amount DECIMAL(19,4) NOT NULL DEFAULT 0,
    shipping_amount DECIMAL(19,4) NOT NULL DEFAULT 0,
    fee_amount DECIMAL(19,4) NOT NULL DEFAULT 0,
    tax_amount DECIMAL(19,4) NOT NULL DEFAULT 0,
    total_amount DECIMAL(19,4) NOT NULL,
    refunded_amount DECIMAL(19,4) NOT NULL DEFAULT 0,
    customer_note TEXT NULL,
    placed_at DATETIME(6) NOT NULL,
    paid_at DATETIME(6) NULL,
    completed_at DATETIME(6) NULL,
    created_at DATETIME(6) NOT NULL,
    updated_at DATETIME(6) NOT NULL,
    PRIMARY KEY (id),
    UNIQUE KEY uq_orders_number (order_number),
    KEY idx_orders_user_date (user_id, placed_at),
    KEY idx_orders_status_date (order_status, placed_at),
    CONSTRAINT fk_orders_user FOREIGN KEY (user_id)
        REFERENCES users(id) ON DELETE SET NULL
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_unicode_ci;
```

Tiền subtotal/discount/shipping/fee dùng số không gồm thuế; tax_amount gom các thành phần thuế. total_amount là giá trị nguồn trước khi trừ refund. refunded_amount không được trừ lần nữa khỏi total_amount.

Email guest cần giữ nguyên nếu có. Đơn lịch sử không có email được NULL kèm cảnh báo; không tạo email giả. Đơn mới áp dụng validation checkout riêng.

### 4.2. order_items

```sql
CREATE TABLE order_items (
    id BIGINT UNSIGNED NOT NULL AUTO_INCREMENT,
    order_id BIGINT UNSIGNED NOT NULL,
    product_id BIGINT UNSIGNED NULL,
    product_variant_id BIGINT UNSIGNED NULL,
    product_name TEXT NOT NULL,
    sku VARCHAR(100) NULL,
    selected_attributes JSON NULL,
    quantity DECIMAL(19,4) NOT NULL,
    unit_price DECIMAL(19,4) NULL,
    subtotal_amount DECIMAL(19,4) NOT NULL,
    discount_amount DECIMAL(19,4) NOT NULL DEFAULT 0,
    tax_amount DECIMAL(19,4) NOT NULL DEFAULT 0,
    subtotal_tax_amount DECIMAL(19,4) NOT NULL DEFAULT 0,
    line_total DECIMAL(19,4) NOT NULL,
    tax_breakdown JSON NULL,
    extra_data JSON NULL,
    sort_order INT NOT NULL DEFAULT 0,
    PRIMARY KEY (id),
    KEY idx_order_items_order (order_id, sort_order),
    CONSTRAINT fk_order_items_order FOREIGN KEY (order_id) REFERENCES orders(id) ON DELETE RESTRICT,
    CONSTRAINT fk_order_items_product FOREIGN KEY (product_id) REFERENCES products(id) ON DELETE SET NULL,
    CONSTRAINT fk_order_items_variant FOREIGN KEY (product_variant_id) REFERENCES product_variants(id) ON DELETE SET NULL,
    CONSTRAINT chk_order_items_quantity CHECK (quantity > 0)
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_unicode_ci;
```

line_total là tổng dòng sau giảm, chưa thuế. Giữ nguyên subtotal và line_total nguồn; unit_price có thể là giá dẫn xuất subtotal/quantity, không dùng phép nhân làm tròn để ghi đè tổng gốc. Snapshot SKU chỉ lấy từ metadata lịch sử nếu có; không giả định SKU hiện tại là SKU tại thời điểm đặt hàng. extra_data chỉ chứa custom line data đã review, không secrets.

### 4.3. order_addresses

```sql
CREATE TABLE order_addresses (
    id BIGINT UNSIGNED NOT NULL AUTO_INCREMENT,
    order_id BIGINT UNSIGNED NOT NULL,
    address_type VARCHAR(20) NOT NULL,
    first_name VARCHAR(100) NULL,
    last_name VARCHAR(100) NULL,
    recipient_name VARCHAR(255) NULL,
    company_name VARCHAR(255) NULL,
    email VARCHAR(320) NULL,
    phone VARCHAR(40) NULL,
    address_line VARCHAR(500) NULL,
    address_line_2 VARCHAR(500) NULL,
    ward VARCHAR(150) NULL,
    district VARCHAR(150) NULL,
    city VARCHAR(150) NULL,
    province VARCHAR(150) NULL,
    country_code CHAR(2) NULL,
    postal_code VARCHAR(30) NULL,
    PRIMARY KEY (id),
    UNIQUE KEY uq_order_addresses_type (order_id, address_type),
    CONSTRAINT fk_order_addresses_order FOREIGN KEY (order_id) REFERENCES orders(id) ON DELETE RESTRICT,
    CONSTRAINT chk_order_addresses_type CHECK (address_type IN ('billing', 'shipping'))
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_unicode_ci;
```

Không FK sang user_addresses; địa chỉ thiếu dữ liệu trong đơn cũ không được bổ sung bằng địa chỉ user hiện tại. Chỉ fallback billing → shipping nếu semantics nguồn xác nhận và ghi audit.

### 4.4. order_adjustments

```sql
CREATE TABLE order_adjustments (
    id BIGINT UNSIGNED NOT NULL AUTO_INCREMENT,
    order_id BIGINT UNSIGNED NOT NULL,
    adjustment_type VARCHAR(30) NOT NULL,
    name TEXT NOT NULL,
    amount DECIMAL(19,4) NOT NULL,
    tax_amount DECIMAL(19,4) NOT NULL DEFAULT 0,
    tax_breakdown JSON NULL,
    PRIMARY KEY (id),
    KEY idx_order_adjustments_order (order_id),
    CONSTRAINT fk_order_adjustments_order FOREIGN KEY (order_id) REFERENCES orders(id) ON DELETE RESTRICT
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_unicode_ci;
```

Dòng fee có thể âm. Không dùng bảng này để tạo khoản bù sai lệch tiền không có trong nguồn. Coupon đã phân bổ vào line_total không trừ lại thành adjustment.

### 4.5. order_coupons

```sql
CREATE TABLE order_coupons (
    id BIGINT UNSIGNED NOT NULL AUTO_INCREMENT,
    order_id BIGINT UNSIGNED NOT NULL,
    coupon_code VARCHAR(255) NOT NULL,
    discount_amount DECIMAL(19,4) NOT NULL,
    discount_tax_amount DECIMAL(19,4) NOT NULL DEFAULT 0,
    PRIMARY KEY (id),
    KEY idx_order_coupons_order (order_id),
    CONSTRAINT fk_order_coupons_order FOREIGN KEY (order_id) REFERENCES orders(id) ON DELETE RESTRICT
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_unicode_ci;
```

Lưu snapshot coupon, không bắt buộc coupon còn tồn tại trong cấu hình hiện tại; không gọi logic redeem hoặc tăng usage khi import lịch sử.

### 4.6. order_notes

```sql
CREATE TABLE order_notes (
    id BIGINT UNSIGNED NOT NULL AUTO_INCREMENT,
    order_id BIGINT UNSIGNED NOT NULL,
    author_id BIGINT UNSIGNED NULL,
    author_name VARCHAR(255) NULL,
    content LONGTEXT NOT NULL,
    is_customer_visible BOOLEAN NOT NULL DEFAULT FALSE,
    created_at DATETIME(6) NOT NULL,
    PRIMARY KEY (id),
    KEY idx_order_notes_order (order_id, created_at),
    CONSTRAINT fk_order_notes_order FOREIGN KEY (order_id) REFERENCES orders(id) ON DELETE RESTRICT,
    CONSTRAINT fk_order_notes_author FOREIGN KEY (author_id) REFERENCES users(id) ON DELETE SET NULL
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_unicode_ci;
```

Ghi chú hệ thống không tạo user giả. Đọc cờ is_customer_note từ commentmeta; không gửi lại email ghi chú cũ.

### 4.7. payments

```sql
CREATE TABLE payments (
    id BIGINT UNSIGNED NOT NULL AUTO_INCREMENT,
    order_id BIGINT UNSIGNED NOT NULL,
    method_code VARCHAR(100) NULL,
    method_title VARCHAR(255) NULL,
    transaction_id VARCHAR(255) NULL,
    amount DECIMAL(19,4) NULL,
    currency_code CHAR(3) NOT NULL,
    status VARCHAR(30) NOT NULL DEFAULT 'unknown',
    paid_at DATETIME(6) NULL,
    created_at DATETIME(6) NOT NULL,
    PRIMARY KEY (id),
    KEY idx_payments_order (order_id),
    KEY idx_payments_transaction (method_code, transaction_id),
    CONSTRAINT fk_payments_order FOREIGN KEY (order_id) REFERENCES orders(id) ON DELETE RESTRICT
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_unicode_ci;
```

Method code/title là snapshot; không cần tạo payment_methods mới chỉ để import lịch sử. Có method/transaction ID không tự chứng minh paid. Nếu chỉ biết tổng đơn, không tự coi là số tiền đã capture; amount có thể NULL, status unknown. Metadata gateway hoặc date_paid đáng tin cậy mới cho phép ánh xạ thành paid. Không gọi gateway thật.

### 4.8. shipments

```sql
CREATE TABLE shipments (
    id BIGINT UNSIGNED NOT NULL AUTO_INCREMENT,
    order_id BIGINT UNSIGNED NOT NULL,
    method_code VARCHAR(100) NULL,
    method_title TEXT NULL,
    method_instance_id VARCHAR(100) NULL,
    carrier VARCHAR(150) NULL,
    tracking_number VARCHAR(255) NULL,
    status VARCHAR(30) NOT NULL DEFAULT 'unknown',
    shipping_amount DECIMAL(19,4) NOT NULL DEFAULT 0,
    tax_amount DECIMAL(19,4) NOT NULL DEFAULT 0,
    tax_breakdown JSON NULL,
    shipped_at DATETIME(6) NULL,
    delivered_at DATETIME(6) NULL,
    PRIMARY KEY (id),
    KEY idx_shipments_order (order_id),
    CONSTRAINT fk_shipments_order FOREIGN KEY (order_id) REFERENCES orders(id) ON DELETE RESTRICT
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_unicode_ci;
```

Import từng shipping line thành bản ghi phương thức giao hàng lịch sử với status unknown nếu chưa có tracking/event đáng tin cậy. Không suy diễn delivered từ order completed. Cấu hình shipping zones/methods mới là phạm vi khác.

### 4.9. refunds và refund_items

```sql
CREATE TABLE refunds (
    id BIGINT UNSIGNED NOT NULL AUTO_INCREMENT,
    order_id BIGINT UNSIGNED NOT NULL,
    payment_id BIGINT UNSIGNED NULL,
    amount DECIMAL(19,4) NOT NULL,
    currency_code CHAR(3) NOT NULL,
    reason LONGTEXT NULL,
    status VARCHAR(30) NOT NULL DEFAULT 'recorded',
    transaction_id VARCHAR(255) NULL,
    created_by BIGINT UNSIGNED NULL,
    created_at DATETIME(6) NOT NULL,
    PRIMARY KEY (id),
    KEY idx_refunds_order (order_id),
    CONSTRAINT fk_refunds_order FOREIGN KEY (order_id) REFERENCES orders(id) ON DELETE RESTRICT,
    CONSTRAINT fk_refunds_payment FOREIGN KEY (payment_id) REFERENCES payments(id) ON DELETE SET NULL,
    CONSTRAINT fk_refunds_author FOREIGN KEY (created_by) REFERENCES users(id) ON DELETE SET NULL,
    CONSTRAINT chk_refunds_amount CHECK (amount >= 0)
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_unicode_ci;

CREATE TABLE refund_items (
    id BIGINT UNSIGNED NOT NULL AUTO_INCREMENT,
    refund_id BIGINT UNSIGNED NOT NULL,
    order_item_id BIGINT UNSIGNED NULL,
    shipment_id BIGINT UNSIGNED NULL,
    adjustment_id BIGINT UNSIGNED NULL,
    item_type VARCHAR(30) NOT NULL,
    item_name TEXT NULL,
    quantity DECIMAL(19,4) NULL,
    amount DECIMAL(19,4) NOT NULL,
    tax_amount DECIMAL(19,4) NOT NULL DEFAULT 0,
    tax_breakdown JSON NULL,
    PRIMARY KEY (id),
    KEY idx_refund_items_refund (refund_id),
    CONSTRAINT fk_refund_items_refund FOREIGN KEY (refund_id) REFERENCES refunds(id) ON DELETE RESTRICT,
    CONSTRAINT fk_refund_items_order_item FOREIGN KEY (order_item_id) REFERENCES order_items(id) ON DELETE SET NULL,
    CONSTRAINT fk_refund_items_shipment FOREIGN KEY (shipment_id) REFERENCES shipments(id) ON DELETE SET NULL,
    CONSTRAINT fk_refund_items_adjustment FOREIGN KEY (adjustment_id) REFERENCES order_adjustments(id) ON DELETE SET NULL
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_unicode_ci;
```

Chuẩn hóa refund âm của WooCommerce sang magnitude dương, giữ dấu/raw data trong audit. Không ép mọi refund phải có line detail hoặc payment_id: nguồn có thể chỉ ghi hoàn tiền tổng. Không gọi hoàn tiền thật hoặc cộng lại tồn kho.

## 5. Mapping nguồn chi tiết

| Nguồn legacy | Đích |
|---|---|
| posts.ID | Mapping orders, không dùng trực tiếp làm ID đích |
| post_status | orders.order_status theo bảng mapping được review |
| _customer_user | Mapping user; 0/rỗng là guest |
| _billing_email | orders.customer_email + billing snapshot |
| _order_currency | currency_code |
| _order_total | total_amount |
| _order_tax + _order_shipping_tax | tax_amount |
| _cart_discount | discount_amount chưa thuế |
| _cart_discount_tax | Audit/đối soát phần thuế được giảm |
| _prices_include_tax | prices_include_tax |
| _billing_*, _shipping_* | order_addresses, key plugin ward/district cần đối chiếu |
| post_excerpt của order | customer_note |
| _payment_method, _payment_method_title | payments method snapshot |
| _transaction_id, _date_paid, _paid_date | Payment evidence; parse theo kiểu thực tế |
| line_item: _product_id, _variation_id | Mapping product/variant, nullable khi thực sự đã xóa |
| line_item: _qty | quantity |
| _line_subtotal, _line_total | subtotal_amount, line_total |
| _line_subtotal_tax, _line_tax, _line_tax_data | Thuế dòng và breakdown |
| item type shipping | shipments: method/title/instance, cost, taxes |
| item type fee | order_adjustments |
| item type coupon | order_coupons |
| item type tax | Đối soát tax/rate snapshot; không cộng thuế hai lần |
| order_note comments + is_customer_note | order_notes |
| refund post_parent | Mapping order cha |
| _refund_amount, _refund_reason | refunds.amount, reason |
| _refunded_item_id trên refund line | Liên kết dòng gốc qua mapping |

Phân biệt product đã xóa trong nguồn (cho phép giữ snapshot) với product có trong phạm vi nhưng chưa import (dependency error). Không tự NULL mọi mapping thiếu.

Sản phẩm đơn dùng mapping biến thể mặc định đã thống nhất trong products.md. Lựa chọn thuộc tính trong order item giữ nguyên snapshot, không sửa theo cấu hình sản phẩm hiện tại.

## 6. Kế hoạch code trong module migration

| Thành phần | Công việc |
|---|---|
| source | Phát hiện legacy/HPOS, mở kết nối read-only, nhận diện nguồn |
| extractor | Đọc order theo keyset ID, metadata và items theo batch; tránh JOIN nhân bản |
| transformer | OrderInput, ItemInput, AddressInput, PaymentInput, ShippingInput, RefundInput |
| mapping | Resolve user/product/variant/order/item; source identity và fingerprint ổn định |
| importer | Transaction ghi order cùng các thành phần, không gọi business side effects |
| validator | Kiểm tra schema, duplicate, decimal, currency, trạng thái, FK và tổng tiền |
| report | Counter từng loại, conflict/skip lý do, tổng tiền theo currency, run ID |

Phân công dự kiến:

- importer/orders.rs: header, items, addresses, adjustments, coupon snapshots, notes.
- importer/payments.rs: payment history từ evidence nguồn.
- importer/shipping.rs: shipping lines/tracking lịch sử; không nhập zone configuration thay cho giao hàng của đơn.
- importer/refunds.rs: refund header và refund lines.
- Các file trên đã tồn tại nhưng cần viết lại theo thiết kế này. Không xem importer hiện tại là đã hoàn tất chỉ vì build thành công.

Pseudo-code điều phối:

```text
snapshot = source.open_consistent_snapshot()
plan = extract_and_transform(snapshot, selected_orders)
validate_source_and_target(plan)             # Không ghi khi preflight
if not confirm: return preflight_report

for order in plan:
    tx = target.begin()
    lock_source_identity_and_order_mapping(tx)
    compare_fingerprint_and_target_snapshot(tx)
    if unchanged: verify_all_children_and_report_existing()
    else if conflict: fail_without_overwrite()
    else:
        insert_order_header(tx)
        insert_items_addresses_fees_coupons_notes(tx)
        insert_payment_shipping_history(tx)
        insert_refunds_and_link_original_lines(tx)
        save_maps_audit_and_checkpoint(tx)
        reconcile_one_order(tx)
    tx.commit()
reconcile_entire_run_by_currency_and_entity()
```

Transaction theo từng đơn là đơn vị nguyên tử để chạy lại/resume. Không tuyên bố toàn run atomically nếu dùng nhiều transaction. Lỗi giữa run: đơn đã commit vẫn tồn tại, đơn lỗi rollback; report ghi rõ và cho resume idempotent. Nếu muốn all-or-nothing toàn run phải dùng một transaction chung và kiểm tra giới hạn tài nguyên trước.

Khóa idempotency dùng unique của migration mapping + lock ổn định theo source identity/module/order; hai tiến trình import cùng đơn không tạo trùng. Fingerprint bao gồm header, mọi metadata được chọn, items, notes, payments, shipping và refunds theo thứ tự ổn định. Kiểm tra dữ liệu đích chưa bị sửa, không chỉ so fingerprint nguồn.

## 7. Preflight và reconciliation

Preflight không chỉ đếm posts. Phải kiểm tra:

- Schema thực tế, phạm vi source ID và cutoff nguồn không bị sửa.
- Trùng mã đơn theo collation đích; mã plugin lấy từ key được xác nhận, không mặc định post_title là mã.
- Currency, decimal, timestamps hợp lệ; không biến lỗi decode thành 0.
- User mapping, product/variant/default variant, parent refund, dòng gốc refund.
- Trạng thái chuẩn WooCommerce: pending, processing, on-hold, completed, cancelled, failed, refunded; custom status cần bảng mapping riêng.
- Metadata lặp có giá trị xung đột; serialized chỉ parse dữ liệu, không thực thi.
- Custom checkout/order item fields và tracking plugin được thống kê để review.
- Không tự tạo user, email giả, payment paid hoặc lịch sử giao hàng thiếu chứng cứ.

Công thức đối soát dùng các dòng chưa thuế:

```text
subtotal_amount = SUM(product line subtotal)
discount_amount = SUM(product subtotal - product line total)
shipping_amount = SUM(shipping line amount)
fee_amount      = SUM(fee amount)
tax_amount      = SUM(product line tax + shipping tax + fee tax)
total_amount    = subtotal_amount - discount_amount
                  + shipping_amount + fee_amount + tax_amount
```

Đối chiếu đồng thời header metadata với tổng dòng; coupon là breakdown của giảm giá, không trừ thêm lần nữa. Khoản giảm shipping/plugin đặc biệt phải có adapter chứng minh công thức; không thêm adjustment để che sai lệch.

Sai số cho phép phải khai báo theo currency precision và cấu hình làm tròn nguồn. Vượt ngưỡng thì fail; không dùng tolerance tùy ý. Refund total phải bằng nguồn; chỉ so tổng refund lines khi nguồn có breakdown đầy đủ. Refund vượt tổng đơn phải review, không âm thầm clamp.

Báo cáo riêng số orders/items/addresses/notes/coupons/payments/shipments/refunds/refund_items; inserted + existing + skipped có lý do bằng số nguồn trong phạm vi. Đối soát totals theo currency, không cộng VND với tiền tệ khác.

## 8. Migration, thứ tự và an toàn vận hành

Mỗi bảng một cặp up/down riêng. Thứ tự:

1. orders
2. order_items
3. order_addresses
4. order_adjustments
5. order_coupons
6. order_notes
7. payments
8. shipments
9. refunds
10. refund_items

Down theo thứ tự ngược, chỉ dùng trên schema thử nghiệm hoặc theo quy trình khôi phục đã review. Không dùng DROP TABLE để undo một run import trên production. Rollback dữ liệu import cần xác định rows theo run/mapping, kiểm tra dữ liệu chưa bị sửa và không có quan hệ phát sinh; backup là phương án phục hồi bắt buộc trước cutover.

Importer không gửi email/webhook, gọi thanh toán/refund, reserve/trừ/cộng kho hoặc tạo vận đơn. Chỉ ghi lịch sử.

## 9. CLI dự kiến

```bash
webshop wp --module orders --database=in_test --user=tinsinhphucer --prefix=shop_
webshop wp --module orders --database=in_test --user=tinsinhphucer --prefix=shop_ --confirm
```

Cần cập nhật orchestrator để orders aggregate gọi đầy đủ các importer con trong ranh giới transaction của từng đơn. Khi chạy riêng payments/shipping/refunds, phải kiểm tra order mapping, dùng cùng fingerprint/quy tắc và không tạo dữ liệu trùng. Đây là hành vi cần triển khai, chưa phải cam kết của CLI hiện tại.

Password lấy qua cơ chế secret hiện có; không ghi credentials, payment tokens, hash mật khẩu hoặc PII vào log. Report chỉ chứa source ID, error code và số liệu cần review.

## 10. Kiểm thử bắt buộc trước chạy chính thức

- Đơn guest/user, sản phẩm đơn/biến thể/sản phẩm đã xóa.
- Coupon, fee âm/dương, shipping và thuế có cấu hình rounding khác nhau.
- Payment thiếu evidence không bị tự chuyển paid.
- Refund tổng không có lines và refund theo từng dòng.
- Thiếu mapping, duplicate metadata, timestamp/decimal lỗi đều fail rõ.
- Chạy lại không tăng số dòng, source hoặc target bị sửa báo conflict.
- Lỗi một dòng rollback toàn bộ đơn và mapping của đơn đó.
- Không phát sinh email, gateway requests hoặc biến động kho.
- Đối soát fixture và một bản restore nguồn trong database thử nghiệm trước cutover.


### Trạng thái đơn nháp WordPress/WooCommerce

`wc-auto-draft`, `auto-draft`, `wc-checkout-draft`, `checkout-draft`, `draft`
được ánh xạ sang `orders.order_status='draft'`. Không chuyển thành pending,
processing hoặc completed; trạng thái nháp không phải bằng chứng thanh toán.
Các kiểm tra tiền, currency, mapping và đối soát vẫn chạy, không bỏ đơn âm thầm.
Fingerprint giữ trạng thái nguồn, không thay đổi WordPress. Trạng thái không
nhận diện vẫn chặn và báo rõ giá trị để review. Dump có order 271 là wc-auto-draft.


## Rà soát toàn bộ order dump và chính sách tham chiếu lịch sử

Importer đọc tồn tại user nguồn trong cùng snapshot với orders/notes/refunds.
ID `_customer_user`, note.user_id hoặc `_refunded_by` khác 0 nhưng user đã bị
xóa thì FK user đích NULL; dữ liệu khách trong orders.customer_email,
order_addresses và author_name/reason vẫn giữ nguyên. Không tạo guest customer,
không gán admin thay thế, không sửa nguồn. ID nguồn vẫn nằm trong fingerprint
và cảnh báo `order_warnings`; confirm lưu migration_error_logs với mã
ORDER_LEGACY_REFERENCE trong cùng transaction, chạy lại không tạo audit trùng.

Nếu user vẫn có trong source mà chưa có mapping cho source identity hiện tại,
importer dừng và hướng dẫn kiểm tra users cùng WP_HOST/WP_DATABASE/prefix.
Không đoán identity theo ID đích, tên hiển thị hoặc email. Mapping có target
user/product/variant đã mất bị chặn, không được coi existing hợp lệ.

Preflight quét mọi order, gom lỗi có order source ID rồi báo tổng số thất bại;
không dừng ngay ở đơn đầu và không ghi dữ liệu. Confirm vẫn rollback toàn bộ
nếu bất kỳ order lỗi. Nguồn dump và nguồn live có thể khác ID: dump order 486
trỏ customer 8, lỗi người dùng cung cấp trỏ 1; không hard-code xử lý riêng 486.

Refund có thể có dòng `tax` tổng hợp ngoài line_item/shipping/fee. Dòng này
được kiểm tra amount thuế không dương và giữ trong refund_items với
item_type='tax_summary', amount=0, tax_amount=0, tax_breakdown là metadata JSON.
Không cộng tổng hợp thuế lần thứ hai vì đã có tax_amount ở các dòng refund.
Fingerprint nguồn vẫn bao gồm toàn bộ dòng thuế, đối soát target bao gồm tax_summary.

Kiểm thử snapshot `.forgerust/tmp/wp-in_test-has-has-data.sql` trong MariaDB
tạm: 838 đơn, trạng thái gồm 811 completed, 13 processing, 11 on-hold,
2 cancelled và 1 auto-draft. Kiểm tra ngày/tổng tiền/thuế/refund thành công sau
khi hỗ trợ tax_summary. Test import đầy đủ và retry dùng dependency fixtures
với source-to-target mapping, không chứng nhận mapping live đã đúng.

```bash
# Database tạm wp_snapshot chứa các bảng nguồn được trích từ dump:
ORDER_DUMP_TEST_PORT=<port-test> cargo test --lib audit_dump_orders -- --ignored --nocapture
ORDER_DUMP_TEST_PORT=<port-test> cargo test --lib full_dump_order_import -- --ignored --nocapture

# Tại root dự án, sau build CLI:
webshop wp --module orders
# Chỉ khi preflight không còn lỗi:
webshop wp --module orders --confirm
```
