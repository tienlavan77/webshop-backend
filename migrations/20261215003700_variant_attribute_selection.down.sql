-- NOT NULL fails rather than discarding wildcard selections.
-- NOT NULL từ chối rollback nếu còn lựa chọn bất kỳ.
ALTER TABLE product_variant_attribute_values MODIFY attribute_value_id BIGINT UNSIGNED NOT NULL;
ALTER TABLE product_variant_attribute_values DROP FOREIGN KEY fk_variant_value_owner, DROP CONSTRAINT chk_variant_selection, DROP COLUMN selection_mode;
