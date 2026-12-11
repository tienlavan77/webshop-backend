-- Historical payment records; import never calls a gateway.
CREATE TABLE payments (
 id BIGINT UNSIGNED NOT NULL AUTO_INCREMENT, order_id BIGINT UNSIGNED NOT NULL, method_code VARCHAR(100) NULL,
 method_title VARCHAR(255) NULL, transaction_id VARCHAR(255) NULL, amount DECIMAL(19,4) NULL, currency_code CHAR(3) NOT NULL,
 status VARCHAR(30) NOT NULL DEFAULT 'unknown', paid_at DATETIME(6) NULL, created_at DATETIME(6) NOT NULL,
 PRIMARY KEY(id), KEY idx_payments_order(order_id), KEY idx_payments_transaction(method_code,transaction_id),
 CONSTRAINT fk_payments_order FOREIGN KEY(order_id) REFERENCES orders(id) ON DELETE RESTRICT
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_unicode_ci;