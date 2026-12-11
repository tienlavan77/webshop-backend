-- Immutable order line snapshots.
CREATE TABLE order_items (
 id BIGINT UNSIGNED NOT NULL AUTO_INCREMENT, order_id BIGINT UNSIGNED NOT NULL,
 product_id BIGINT UNSIGNED NULL, product_variant_id BIGINT UNSIGNED NULL, product_name TEXT NOT NULL, sku VARCHAR(100) NULL,
 selected_attributes JSON NULL, quantity DECIMAL(19,4) NOT NULL, unit_price DECIMAL(19,4) NULL,
 subtotal_amount DECIMAL(19,4) NOT NULL DEFAULT 0, discount_amount DECIMAL(19,4) NOT NULL DEFAULT 0,
 tax_amount DECIMAL(19,4) NOT NULL DEFAULT 0, subtotal_tax_amount DECIMAL(19,4) NOT NULL DEFAULT 0,
 line_total DECIMAL(19,4) NOT NULL DEFAULT 0, tax_breakdown JSON NULL, extra_data JSON NULL, sort_order INT NOT NULL DEFAULT 0,
 PRIMARY KEY(id), KEY idx_order_items_order(order_id,sort_order),
 CONSTRAINT fk_order_items_order FOREIGN KEY(order_id) REFERENCES orders(id) ON DELETE RESTRICT,
 CONSTRAINT fk_order_items_product FOREIGN KEY(product_id) REFERENCES products(id) ON DELETE SET NULL,
 CONSTRAINT fk_order_items_variant FOREIGN KEY(product_variant_id) REFERENCES product_variants(id) ON DELETE SET NULL,
 CONSTRAINT chk_order_items_quantity CHECK(quantity>0)
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_unicode_ci;