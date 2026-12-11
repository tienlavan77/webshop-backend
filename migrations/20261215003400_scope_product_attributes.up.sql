-- Scope local attributes to a single product; retain global codes and existing rows.
-- Giới hạn thuộc tính riêng theo product; giữ code toàn cục và dữ liệu đã có.
ALTER TABLE product_attributes ADD COLUMN scope_product_id BIGINT UNSIGNED NULL,
    ADD CONSTRAINT fk_attribute_scope FOREIGN KEY (scope_product_id) REFERENCES products(id) ON DELETE RESTRICT;
