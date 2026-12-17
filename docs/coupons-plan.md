# Coupon catalog và lịch sử áp dụng

## Mục tiêu

Tách rõ mã giảm giá có thể sử dụng khỏi snapshot tài chính của đơn hàng:

- `coupons`: định nghĩa rule hiện hành.
- `coupon_usage`: một lần coupon được ghi nhận trên đơn, phục vụ giới hạn sử dụng và audit.
- `order_coupons`: snapshot bất biến của rule và số tiền giảm tại thời điểm áp dụng.

Không xóa hoặc tính lại dữ liệu lịch sử khi coupon được sửa, vô hiệu hóa hoặc hết hạn.

## Migration

Migration `20261215004500_create_coupon_catalog` tạo `coupons`, `coupon_usage`, và bổ sung cho `order_coupons`:

- `coupon_id` nullable để liên kết definition khi còn tồn tại.
- `discount_type`, `discount_value` để giữ snapshot rule.
- `created_at`.

`order_coupons.coupon_code`, `discount_amount` và `discount_tax_amount` vẫn là dữ liệu bắt buộc của snapshot. Coupon import lịch sử có thể để `coupon_id = NULL`.

## Quy tắc dữ liệu

- `code` duy nhất, không rỗng.
- `discount_type`: `fixed_cart`, `fixed_product`, `percent`.
- Tất cả số tiền là chuỗi DECIMAL không âm, tối đa 4 chữ số thập phân.
- Phần trăm từ 0 đến 100.
- `expires_at` không được trước `starts_at`.
- `status`: `active`, `disabled`, `expired`.
- Xóa API là disable mềm; không xóa definition đã có usage.
- Thay đổi definition không thay đổi snapshot của order đã đặt.

## API quản trị

| Method | Route | Mục đích |
|---|---|---|
| GET | `/api/admin/coupons?page=1&per_page=20` | Danh sách definition và `usage_count` |
| POST | `/api/admin/coupons` | Tạo definition |
| GET | `/api/admin/coupons/{id}` | Đọc definition |
| PATCH | `/api/admin/coupons/{id}` | Thay thế rule definition |
| DELETE | `/api/admin/coupons/{id}` | Disable mềm |

Payload tạo/cập nhật:

```json
{
  "code": "WELCOME10",
  "discount_type": "percent",
  "discount_value": "10",
  "minimum_order_amount": "0",
  "maximum_discount_amount": "100000",
  "usage_limit": 100,
  "usage_limit_per_customer": 1,
  "starts_at": null,
  "expires_at": null,
  "status": "active"
}
```

API order coupon tiếp tục dùng `/api/admin/orders/{id}/coupons` để ghi snapshot thủ công trên draft; route đó không tự động redeem coupon definition.

## CLI

CLI dùng database của site được chọn:

```bash
webshop coupons --site print list
webshop coupons --site print get 12
webshop coupons --site print create WELCOME10 percent 10
webshop coupons --site print disable 12
```

CLI không nhận password trong argv, không xóa cứng coupon và dùng cùng file `.env`/`webshop.env` của site.

## Migration WordPress

Importer `wp --module coupons --confirm` tạo definition từ `shop_coupon`. Các order coupon đã áp dụng vẫn được nhập vào `order_coupons` độc lập; không yêu cầu definition còn tồn tại và không chạy lại usage counter cho đơn lịch sử.
