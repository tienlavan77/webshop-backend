-- WordPress identity import: create wordpress import runs.
-- Forward-only schema migration; restore a verified backup instead of dropping imported data.

-- WordPress identity import tables.  The migration preserves the existing
-- Webshop users/roles schema and adds only source mapping and metadata data.

CREATE TABLE wordpress_import_runs (
    id CHAR(36) CHARACTER SET ascii COLLATE ascii_bin NOT NULL,
    source_system VARCHAR(100) CHARACTER SET ascii COLLATE ascii_bin NOT NULL,
    source_database VARCHAR(64) NOT NULL,
    source_identity CHAR(64) CHARACTER SET ascii COLLATE ascii_bin NOT NULL,
    selection_json JSON NOT NULL,
    role_registry_raw LONGTEXT NULL,
    user_count BIGINT UNSIGNED NOT NULL DEFAULT 0,
    metadata_count BIGINT UNSIGNED NOT NULL DEFAULT 0,
    created_at TIMESTAMP(6) NOT NULL DEFAULT CURRENT_TIMESTAMP(6),
    PRIMARY KEY (id)
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_unicode_ci;
