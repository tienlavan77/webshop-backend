-- Coupon definitions, usage audit, and immutable order-application snapshots.
CREATE TABLE coupons (
    id BIGINT UNSIGNED NOT NULL AUTO_INCREMENT,
    code VARCHAR(100) NOT NULL,
    discount_type VARCHAR(30) NOT NULL,
    discount_value DECIMAL(19,4) NOT NULL DEFAULT 0,
    minimum_order_amount DECIMAL(19,4) NOT NULL DEFAULT 0,
    maximum_discount_amount DECIMAL(19,4) NULL,
    usage_limit INT UNSIGNED NULL,
    usage_limit_per_customer INT UNSIGNED NULL,
    starts_at DATETIME(3) NULL,
    expires_at DATETIME(3) NULL,
    status VARCHAR(30) NOT NULL DEFAULT 'active',
    created_at TIMESTAMP(6) NOT NULL DEFAULT CURRENT_TIMESTAMP(6),
    updated_at TIMESTAMP(6) NOT NULL DEFAULT CURRENT_TIMESTAMP(6) ON UPDATE CURRENT_TIMESTAMP(6),
    PRIMARY KEY (id),
    UNIQUE KEY uq_coupons_code (code),
    KEY idx_coupons_status_window (status, starts_at, expires_at),
    CONSTRAINT chk_coupons_discount_type CHECK (discount_type IN ('fixed_cart','fixed_product','percent')),
    CONSTRAINT chk_coupons_status CHECK (status IN ('active','disabled','expired')),
    CONSTRAINT chk_coupons_amounts CHECK (discount_value >= 0 AND minimum_order_amount >= 0 AND (maximum_discount_amount IS NULL OR maximum_discount_amount >= 0)),
    CONSTRAINT chk_coupons_window CHECK (expires_at IS NULL OR starts_at IS NULL OR expires_at >= starts_at)
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_unicode_ci;

CREATE TABLE coupon_usage (
    id BIGINT UNSIGNED NOT NULL AUTO_INCREMENT,
    coupon_id BIGINT UNSIGNED NOT NULL,
    order_id BIGINT UNSIGNED NOT NULL,
    user_id BIGINT UNSIGNED NULL,
    discount_amount DECIMAL(19,4) NOT NULL DEFAULT 0,
    created_at TIMESTAMP(6) NOT NULL DEFAULT CURRENT_TIMESTAMP(6),
    PRIMARY KEY (id),
    UNIQUE KEY uq_coupon_usage_order (coupon_id, order_id),
    KEY idx_coupon_usage_user (coupon_id, user_id),
    CONSTRAINT fk_coupon_usage_coupon FOREIGN KEY (coupon_id) REFERENCES coupons(id) ON DELETE RESTRICT,
    CONSTRAINT fk_coupon_usage_order FOREIGN KEY (order_id) REFERENCES orders(id) ON DELETE RESTRICT,
    CONSTRAINT fk_coupon_usage_user FOREIGN KEY (user_id) REFERENCES users(id) ON DELETE SET NULL,
    CONSTRAINT chk_coupon_usage_amount CHECK (discount_amount >= 0)
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_unicode_ci;

ALTER TABLE order_coupons
    ADD COLUMN coupon_id BIGINT UNSIGNED NULL,
    ADD COLUMN discount_type VARCHAR(30) NULL,
    ADD COLUMN discount_value DECIMAL(19,4) NULL,
    ADD COLUMN created_at TIMESTAMP(6) NOT NULL DEFAULT CURRENT_TIMESTAMP(6),
    ADD KEY idx_order_coupons_coupon (coupon_id),
    ADD CONSTRAINT fk_order_coupons_coupon FOREIGN KEY (coupon_id) REFERENCES coupons(id) ON DELETE SET NULL;
