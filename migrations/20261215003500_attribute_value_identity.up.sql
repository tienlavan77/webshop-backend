-- Provide a composite referenced key to enforce attribute/value ownership.
-- Tạo khóa kép để kiểm tra value thuộc đúng attribute.
ALTER TABLE product_attribute_values ADD UNIQUE KEY uq_attribute_value_identity (attribute_id,id);
