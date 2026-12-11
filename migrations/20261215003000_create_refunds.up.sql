-- Historical refund headers.
CREATE TABLE refunds (
 id BIGINT UNSIGNED NOT NULL AUTO_INCREMENT, order_id BIGINT UNSIGNED NOT NULL, payment_id BIGINT UNSIGNED NULL,
 amount DECIMAL(19,4) NOT NULL DEFAULT 0, currency_code CHAR(3) NOT NULL, reason LONGTEXT NULL, status VARCHAR(30) NOT NULL DEFAULT 'recorded',
 transaction_id VARCHAR(255) NULL, created_by BIGINT UNSIGNED NULL, created_at DATETIME(6) NOT NULL,
 PRIMARY KEY(id), KEY idx_refunds_order(order_id),
 CONSTRAINT fk_refunds_order FOREIGN KEY(order_id) REFERENCES orders(id) ON DELETE RESTRICT,
 CONSTRAINT fk_refunds_payment FOREIGN KEY(payment_id) REFERENCES payments(id) ON DELETE SET NULL,
 CONSTRAINT fk_refunds_author FOREIGN KEY(created_by) REFERENCES users(id) ON DELETE SET NULL,
 CONSTRAINT chk_refunds_amount CHECK(amount>=0)
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_unicode_ci;