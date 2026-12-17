-- Merge attribute definitions and values into product_attributes using parent_id.
-- Phase A is resumable: legacy product_attribute_values remains read-only until the cleanup release.
CREATE TABLE product_attribute_node_migration (
    old_value_id BIGINT UNSIGNED NOT NULL,
    new_node_id BIGINT UNSIGNED NOT NULL,
    source_fingerprint CHAR(64) NOT NULL,
    created_at TIMESTAMP(6) NOT NULL DEFAULT CURRENT_TIMESTAMP(6),
    PRIMARY KEY (old_value_id),
    UNIQUE KEY uq_attribute_node_migration_target (new_node_id),
    CONSTRAINT fk_attribute_node_migration_old
        FOREIGN KEY (old_value_id) REFERENCES product_attribute_values(id) ON DELETE RESTRICT,
    CONSTRAINT fk_attribute_node_migration_new
        FOREIGN KEY (new_node_id) REFERENCES product_attributes(id) ON DELETE RESTRICT
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_unicode_ci;

ALTER TABLE product_attributes
    ADD COLUMN parent_id BIGINT UNSIGNED NULL,
    ADD COLUMN slug VARCHAR(200) NULL,
    ADD COLUMN description LONGTEXT NULL,
    ADD COLUMN sort_order INT NOT NULL DEFAULT 0,
    ADD COLUMN is_variation BOOLEAN NOT NULL DEFAULT FALSE,
    ADD CONSTRAINT fk_product_attributes_parent
        FOREIGN KEY (parent_id) REFERENCES product_attributes(id) ON DELETE RESTRICT,
    ADD KEY idx_product_attributes_parent (parent_id);

-- Drop old value foreign keys before the atomic ID conversion.
ALTER TABLE product_attribute_value_assignments DROP FOREIGN KEY fk_pava_value;
ALTER TABLE product_variant_attribute_values DROP FOREIGN KEY fk_pvav_value;
ALTER TABLE product_variant_attribute_values DROP FOREIGN KEY fk_variant_value_owner;

CREATE TABLE product_attribute_node_checkpoint (
    id TINYINT UNSIGNED NOT NULL PRIMARY KEY,
    completed_at TIMESTAMP(6) NOT NULL DEFAULT CURRENT_TIMESTAMP(6)
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_unicode_ci;

-- All copies, ID remaps and the completion marker commit together. On replay,
-- the marker prevents numeric old/new ID overlaps from remapping rows twice.
START TRANSACTION;
UPDATE product_attributes SET slug=code
WHERE parent_id IS NULL AND slug IS NULL
AND NOT EXISTS (SELECT 1 FROM product_attribute_node_checkpoint WHERE id=1);
INSERT INTO product_attributes
    (parent_id,code,name,slug,description,sort_order,is_public,is_variation,
     status,scope_product_id,input_type,sort_by,created_at,updated_at)
SELECT v.attribute_id,CONCAT('upgrade-value-',v.id),v.name,v.slug,v.description,
       v.sort_order,FALSE,FALSE,v.status,NULL,'select','menu_order',v.created_at,v.updated_at
FROM product_attribute_values v
WHERE NOT EXISTS (SELECT 1 FROM product_attribute_node_checkpoint WHERE id=1);
INSERT INTO product_attribute_node_migration(old_value_id,new_node_id,source_fingerprint)
SELECT v.id,n.id,SHA2(CONCAT('product_attribute_value:',v.id,':',v.attribute_id,':',v.slug),256)
FROM product_attribute_values v JOIN product_attributes n
ON n.parent_id=v.attribute_id AND n.slug=v.slug
WHERE NOT EXISTS (SELECT 1 FROM product_attribute_node_checkpoint WHERE id=1);
-- Stage references above every existing ID first. Old value IDs and new node IDs
-- may overlap numerically; direct remap can collide with the composite PK.
SET @attribute_remap_offset = (
    SELECT GREATEST(
        COALESCE((SELECT MAX(id) FROM product_attributes),0),
        COALESCE((SELECT MAX(id) FROM product_attribute_values),0)
    ) * 2 + 1
);
UPDATE product_attribute_value_assignments a
JOIN product_attribute_node_migration l ON l.old_value_id=a.attribute_value_id
SET a.attribute_value_id=l.new_node_id + @attribute_remap_offset
WHERE NOT EXISTS (SELECT 1 FROM product_attribute_node_checkpoint WHERE id=1);
UPDATE product_variant_attribute_values a
JOIN product_attribute_node_migration l ON l.old_value_id=a.attribute_value_id
SET a.attribute_value_id=l.new_node_id + @attribute_remap_offset
WHERE NOT EXISTS (SELECT 1 FROM product_attribute_node_checkpoint WHERE id=1);
UPDATE product_attribute_value_assignments
SET attribute_value_id=attribute_value_id-@attribute_remap_offset
WHERE attribute_value_id >= @attribute_remap_offset
AND NOT EXISTS (SELECT 1 FROM product_attribute_node_checkpoint WHERE id=1);
UPDATE product_variant_attribute_values
SET attribute_value_id=attribute_value_id-@attribute_remap_offset
WHERE attribute_value_id >= @attribute_remap_offset
AND NOT EXISTS (SELECT 1 FROM product_attribute_node_checkpoint WHERE id=1);
UPDATE migration_entity_maps m
JOIN product_attribute_node_migration l ON l.old_value_id=m.target_entity_id
SET m.target_entity_id=l.new_node_id,m.target_entity_type='product_attributes'
WHERE m.target_entity_type='product_attribute_values'
AND NOT EXISTS (SELECT 1 FROM product_attribute_node_checkpoint WHERE id=1);
INSERT INTO product_attribute_node_checkpoint(id)
SELECT 1 WHERE NOT EXISTS (SELECT 1 FROM product_attribute_node_checkpoint WHERE id=1);
COMMIT;

ALTER TABLE product_attribute_value_assignments
    ADD CONSTRAINT fk_pava_value_unified
        FOREIGN KEY (attribute_value_id) REFERENCES product_attributes(id) ON DELETE RESTRICT;
ALTER TABLE product_attributes
    ADD UNIQUE KEY uq_product_attributes_parent_id (parent_id,id),
    ADD UNIQUE KEY uq_product_attributes_child_slug (parent_id,slug);
ALTER TABLE product_variant_attribute_values
    ADD CONSTRAINT fk_pvav_value_unified
        FOREIGN KEY (attribute_value_id) REFERENCES product_attributes(id) ON DELETE RESTRICT,
    ADD CONSTRAINT fk_pvav_value_parent_unified
        FOREIGN KEY (attribute_id,attribute_value_id)
        REFERENCES product_attributes(parent_id,id) ON DELETE RESTRICT;

-- Keep the legacy table and old IDs during the compatibility window. The cleanup
-- migration will drop it only after all binaries/services use the unified table.
