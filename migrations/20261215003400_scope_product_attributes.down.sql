-- Refuse loss of local attribute scope during rollback.
-- Chặn mất scope thuộc tính riêng khi rollback.
ALTER TABLE product_attributes ADD CONSTRAINT rollback_global_only CHECK (scope_product_id IS NULL);
ALTER TABLE product_attributes DROP CONSTRAINT rollback_global_only, DROP FOREIGN KEY fk_attribute_scope, DROP COLUMN scope_product_id;
