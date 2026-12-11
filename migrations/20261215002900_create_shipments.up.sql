-- Historical shipment records.
CREATE TABLE shipments (
 id BIGINT UNSIGNED NOT NULL AUTO_INCREMENT, order_id BIGINT UNSIGNED NOT NULL, method_code VARCHAR(100) NULL,
 method_title TEXT NULL, method_instance_id VARCHAR(100) NULL, carrier VARCHAR(150) NULL, tracking_number VARCHAR(255) NULL,
 status VARCHAR(30) NOT NULL DEFAULT 'unknown', shipping_amount DECIMAL(19,4) NOT NULL DEFAULT 0, tax_amount DECIMAL(19,4) NOT NULL DEFAULT 0,
 tax_breakdown JSON NULL, shipped_at DATETIME(6) NULL, delivered_at DATETIME(6) NULL,
 PRIMARY KEY(id), KEY idx_shipments_order(order_id),
 CONSTRAINT fk_shipments_order FOREIGN KEY(order_id) REFERENCES orders(id) ON DELETE RESTRICT
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_unicode_ci;