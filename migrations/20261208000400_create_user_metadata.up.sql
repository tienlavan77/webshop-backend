-- WordPress identity import: create user metadata.
-- Forward-only schema migration; restore a verified backup instead of dropping imported data.

CREATE TABLE user_metadata (
    id BIGINT UNSIGNED NOT NULL AUTO_INCREMENT,
    user_id BIGINT UNSIGNED NOT NULL,
    meta_key VARCHAR(255) NULL,
    meta_value LONGTEXT NULL,
    value_format VARCHAR(30) NOT NULL DEFAULT 'plain',
    source_system VARCHAR(100) CHARACTER SET ascii COLLATE ascii_bin NOT NULL,
    source_table VARCHAR(100) CHARACTER SET ascii COLLATE ascii_bin NOT NULL,
    source_meta_id BIGINT UNSIGNED NOT NULL,
    transform_fingerprint CHAR(64) CHARACTER SET ascii COLLATE ascii_bin NOT NULL,
    import_run_id CHAR(36) CHARACTER SET ascii COLLATE ascii_bin NOT NULL,
    created_at TIMESTAMP(6) NOT NULL DEFAULT CURRENT_TIMESTAMP(6),
    updated_at TIMESTAMP(6) NOT NULL DEFAULT CURRENT_TIMESTAMP(6)
        ON UPDATE CURRENT_TIMESTAMP(6),
    PRIMARY KEY (id),
    UNIQUE KEY uq_user_metadata_source
        (source_system, source_table, source_meta_id),
    KEY idx_user_metadata_user_key (user_id, meta_key),
    CONSTRAINT fk_metadata_import_run FOREIGN KEY (import_run_id) REFERENCES wordpress_import_runs(id) ON DELETE RESTRICT,
    CONSTRAINT fk_user_metadata_user
        FOREIGN KEY (user_id) REFERENCES users(id) ON DELETE CASCADE
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_unicode_ci;
