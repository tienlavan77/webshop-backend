-- Refuse to discard configured defaults.
-- Không âm thầm xóa lựa chọn mặc định.
ALTER TABLE product_attribute_value_assignments ADD CONSTRAINT rollback_no_defaults CHECK (is_default=0);
ALTER TABLE product_attribute_value_assignments DROP CONSTRAINT rollback_no_defaults, DROP CONSTRAINT chk_attribute_default,
    DROP INDEX uq_attribute_default, DROP COLUMN default_marker, DROP COLUMN is_default;
