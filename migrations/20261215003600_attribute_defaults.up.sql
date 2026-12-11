-- Keep at most one default value for each product attribute assignment.
-- Mỗi thuộc tính trên product có tối đa một lựa chọn mặc định.
ALTER TABLE product_attribute_value_assignments
    ADD COLUMN is_default BOOLEAN NOT NULL DEFAULT FALSE,
    ADD COLUMN default_marker TINYINT GENERATED ALWAYS AS (CASE WHEN is_default=1 THEN 1 ELSE NULL END) PERSISTENT,
    ADD CONSTRAINT chk_attribute_default CHECK (is_default IN (0,1)),
    ADD UNIQUE KEY uq_attribute_default (product_attribute_assignment_id,default_marker);
