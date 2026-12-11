-- Refund line allocations.
CREATE TABLE refund_items (
 id BIGINT UNSIGNED NOT NULL AUTO_INCREMENT, refund_id BIGINT UNSIGNED NOT NULL, order_item_id BIGINT UNSIGNED NULL,
 shipment_id BIGINT UNSIGNED NULL, adjustment_id BIGINT UNSIGNED NULL, item_type VARCHAR(30) NOT NULL, item_name TEXT NULL,
 quantity DECIMAL(19,4) NULL, amount DECIMAL(19,4) NOT NULL DEFAULT 0, tax_amount DECIMAL(19,4) NOT NULL DEFAULT 0, tax_breakdown JSON NULL,
 PRIMARY KEY(id), KEY idx_refund_items_refund(refund_id),
 CONSTRAINT fk_refund_items_refund FOREIGN KEY(refund_id) REFERENCES refunds(id) ON DELETE RESTRICT,
 CONSTRAINT fk_refund_items_order_item FOREIGN KEY(order_item_id) REFERENCES order_items(id) ON DELETE SET NULL,
 CONSTRAINT fk_refund_items_shipment FOREIGN KEY(shipment_id) REFERENCES shipments(id) ON DELETE SET NULL,
 CONSTRAINT fk_refund_items_adjustment FOREIGN KEY(adjustment_id) REFERENCES order_adjustments(id) ON DELETE SET NULL
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_unicode_ci;