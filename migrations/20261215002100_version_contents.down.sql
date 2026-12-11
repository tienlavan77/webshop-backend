-- Revert only when no historical versions would be lost.
-- Restoring the original unique key fails safely if multiple versions exist.
ALTER TABLE contents
    ADD UNIQUE KEY uq_contents_entity_language (entity_type, relation_id, language_code);

ALTER TABLE contents
    DROP FOREIGN KEY fk_contents_created_by,
    DROP CONSTRAINT chk_contents_version,
    DROP CONSTRAINT chk_contents_current,
    DROP INDEX uq_contents_version,
    DROP INDEX uq_contents_current,
    DROP COLUMN current_marker,
    DROP COLUMN version,
    DROP COLUMN is_current,
    DROP COLUMN created_by,
    DROP COLUMN change_note;
