-- Fee and adjustment snapshots.
CREATE TABLE order_adjustments (
 id BIGINT UNSIGNED NOT NULL AUTO_INCREMENT, order_id BIGINT UNSIGNED NOT NULL, adjustment_type VARCHAR(30) NOT NULL,
 name TEXT NOT NULL, amount DECIMAL(19,4) NOT NULL DEFAULT 0, tax_amount DECIMAL(19,4) NOT NULL DEFAULT 0, tax_breakdown JSON NULL,
 PRIMARY KEY(id), KEY idx_order_adjustments_order(order_id),
 CONSTRAINT fk_order_adjustments_order FOREIGN KEY(order_id) REFERENCES orders(id) ON DELETE RESTRICT
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_unicode_ci;