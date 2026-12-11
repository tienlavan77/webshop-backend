-- Store current content and immutable historical versions in contents.
ALTER TABLE contents
    ADD COLUMN version BIGINT UNSIGNED NOT NULL DEFAULT 1,
    ADD COLUMN is_current BOOLEAN NOT NULL DEFAULT TRUE,
    ADD COLUMN current_marker TINYINT GENERATED ALWAYS AS
        (CASE WHEN is_current = 1 THEN 1 ELSE NULL END) PERSISTENT,
    ADD COLUMN created_by BIGINT UNSIGNED NULL,
    ADD COLUMN change_note VARCHAR(500) NULL,
    ADD UNIQUE KEY uq_contents_version (entity_type, relation_id, language_code, version),
    ADD UNIQUE KEY uq_contents_current (entity_type, relation_id, language_code, current_marker),
    ADD CONSTRAINT chk_contents_version CHECK (version > 0),
    ADD CONSTRAINT chk_contents_current CHECK (is_current IN (0, 1)),
    ADD CONSTRAINT fk_contents_created_by FOREIGN KEY (created_by)
        REFERENCES users(id) ON DELETE SET NULL,
    DROP INDEX uq_contents_entity_language;
