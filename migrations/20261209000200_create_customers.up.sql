-- EC-001: customer profiles for the single-store Webshop.
-- EC-001: hồ sơ khách hàng cho Webshop single-store.

CREATE TABLE customers (
    id BIGINT UNSIGNED NOT NULL AUTO_INCREMENT,
    user_id BIGINT UNSIGNED NULL,
    customer_code VARCHAR(64) NOT NULL,
    full_name VARCHAR(255) NOT NULL,
    email VARCHAR(191) NULL,
    phone VARCHAR(40) NULL,
    status VARCHAR(30) NOT NULL DEFAULT 'active',
    created_at TIMESTAMP(6) NOT NULL DEFAULT CURRENT_TIMESTAMP(6),
    updated_at TIMESTAMP(6) NOT NULL DEFAULT CURRENT_TIMESTAMP(6)
        ON UPDATE CURRENT_TIMESTAMP(6),

    PRIMARY KEY (id),
    UNIQUE KEY uq_customers_customer_code (customer_code),
    UNIQUE KEY uq_customers_user_id (user_id),
    KEY idx_customers_email (email),
    KEY idx_customers_phone (phone),
    KEY idx_customers_status (status),
    CONSTRAINT fk_customers_user
        FOREIGN KEY (user_id) REFERENCES users(id) ON DELETE SET NULL
) ENGINE=InnoDB
  DEFAULT CHARSET=utf8mb4
  COLLATE=utf8mb4_unicode_ci;
