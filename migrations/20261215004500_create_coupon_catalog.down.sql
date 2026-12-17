ALTER TABLE order_coupons
    DROP FOREIGN KEY fk_order_coupons_coupon,
    DROP INDEX idx_order_coupons_coupon,
    DROP COLUMN coupon_id,
    DROP COLUMN discount_type,
    DROP COLUMN discount_value,
    DROP COLUMN created_at;
DROP TABLE IF EXISTS coupon_usage;
DROP TABLE IF EXISTS coupons;
