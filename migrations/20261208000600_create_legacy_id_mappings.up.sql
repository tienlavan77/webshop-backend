-- WordPress identity import: create legacy id mappings.
-- Forward-only schema migration; restore a verified backup instead of dropping imported data.

CREATE TABLE legacy_id_mappings (
    id BIGINT UNSIGNED NOT NULL AUTO_INCREMENT,
    source_system VARCHAR(100) CHARACTER SET ascii COLLATE ascii_bin NOT NULL,
    source_table VARCHAR(100) CHARACTER SET ascii COLLATE ascii_bin NOT NULL,
    source_id VARCHAR(191) CHARACTER SET ascii COLLATE ascii_bin NOT NULL,
    target_table VARCHAR(100) NOT NULL,
    target_id BIGINT UNSIGNED NOT NULL,
    source_fingerprint CHAR(64) CHARACTER SET ascii COLLATE ascii_bin NOT NULL,
    import_run_id CHAR(36) CHARACTER SET ascii COLLATE ascii_bin NOT NULL,
    migrated_at TIMESTAMP(6) NOT NULL DEFAULT CURRENT_TIMESTAMP(6),
    PRIMARY KEY (id),
    UNIQUE KEY uq_legacy_source (source_system, source_table, source_id),
    KEY idx_legacy_target (target_table, target_id),
    CONSTRAINT fk_mapping_import_run FOREIGN KEY (import_run_id) REFERENCES wordpress_import_runs(id) ON DELETE RESTRICT
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_unicode_ci;
