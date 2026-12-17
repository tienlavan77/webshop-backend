-- Reverse the staged merge only before any new catalog writes; otherwise restore a backup.
ALTER TABLE product_attribute_value_assignments
    DROP FOREIGN KEY fk_pava_value_unified;
ALTER TABLE product_variant_attribute_values
    DROP FOREIGN KEY fk_pvav_value_parent_unified,
    DROP FOREIGN KEY fk_pvav_value_unified;

UPDATE product_attribute_value_assignments a
JOIN product_attribute_node_migration l ON l.new_node_id = a.attribute_value_id
SET a.attribute_value_id = l.old_value_id;
UPDATE product_variant_attribute_values a
JOIN product_attribute_node_migration l ON l.new_node_id = a.attribute_value_id
SET a.attribute_value_id = l.old_value_id;

ALTER TABLE product_attribute_value_assignments
    ADD CONSTRAINT fk_pava_value
        FOREIGN KEY (attribute_value_id) REFERENCES product_attribute_values(id) ON DELETE RESTRICT;
ALTER TABLE product_variant_attribute_values
    ADD CONSTRAINT fk_pvav_value
        FOREIGN KEY (attribute_value_id) REFERENCES product_attribute_values(id) ON DELETE RESTRICT;
ALTER TABLE product_variant_attribute_values ADD CONSTRAINT fk_variant_value_owner FOREIGN KEY(attribute_id,attribute_value_id) REFERENCES product_attribute_values(attribute_id,id);

ALTER TABLE product_attributes
    DROP KEY uq_product_attributes_parent_id;
UPDATE migration_entity_maps m JOIN product_attribute_node_migration l ON l.new_node_id=m.target_entity_id
SET m.target_entity_id=l.old_value_id,m.target_entity_type='product_attribute_values'
WHERE m.target_entity_type='product_attributes' AND m.source_entity_type IN ('wc_attribute_value','wc_local_value');
DROP TABLE product_attribute_node_migration;
DELETE FROM product_attributes WHERE parent_id IS NOT NULL;
DROP TABLE product_attribute_node_checkpoint;
ALTER TABLE product_attributes
    DROP FOREIGN KEY fk_product_attributes_parent,
    DROP KEY idx_product_attributes_parent,
    DROP KEY uq_product_attributes_child_slug,
    DROP COLUMN parent_id,
    DROP COLUMN slug,
    DROP COLUMN description,
    DROP COLUMN sort_order,
    DROP COLUMN is_variation;
