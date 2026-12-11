-- Historical coupon applications.
CREATE TABLE order_coupons (
 id BIGINT UNSIGNED NOT NULL AUTO_INCREMENT, order_id BIGINT UNSIGNED NOT NULL, coupon_code VARCHAR(255) NOT NULL,
 discount_amount DECIMAL(19,4) NOT NULL DEFAULT 0, discount_tax_amount DECIMAL(19,4) NOT NULL DEFAULT 0,
 PRIMARY KEY(id), KEY idx_order_coupons_order(order_id),
 CONSTRAINT fk_order_coupons_order FOREIGN KEY(order_id) REFERENCES orders(id) ON DELETE RESTRICT
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_unicode_ci;