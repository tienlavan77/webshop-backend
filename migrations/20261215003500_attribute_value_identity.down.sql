-- Remove only after dependent composite foreign keys have been rolled back.
-- Chỉ gỡ sau khi rollback khóa ngoại kép phụ thuộc.
ALTER TABLE product_attribute_values DROP INDEX uq_attribute_value_identity;
