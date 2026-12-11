-- Distinguish exact and wildcard selections and enforce value ownership.
-- Phân biệt lựa chọn cụ thể/bất kỳ và bảo đảm value thuộc attribute.
ALTER TABLE product_variant_attribute_values
    MODIFY attribute_value_id BIGINT UNSIGNED NULL,
    ADD COLUMN selection_mode VARCHAR(10) NOT NULL DEFAULT 'exact',
    ADD CONSTRAINT chk_variant_selection CHECK ((selection_mode='exact' AND attribute_value_id IS NOT NULL) OR (selection_mode='any' AND attribute_value_id IS NULL)),
    ADD CONSTRAINT fk_variant_value_owner FOREIGN KEY (attribute_id,attribute_value_id) REFERENCES product_attribute_values(attribute_id,id) ON DELETE RESTRICT;
