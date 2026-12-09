-- Migration infrastructure: idempotent source-to-target identity mappings.
CREATE TABLE migration_entity_maps (
    id BIGINT UNSIGNED NOT NULL AUTO_INCREMENT,
    source_system VARCHAR(100) NOT NULL,
    source_entity_type VARCHAR(100) NOT NULL,
    source_entity_id VARCHAR(191) NOT NULL,
    target_entity_type VARCHAR(100) NOT NULL,
    target_entity_id BIGINT UNSIGNED NOT NULL,
    source_fingerprint CHAR(64) NOT NULL,
    run_id CHAR(36) NOT NULL,
    created_at TIMESTAMP(6) NOT NULL DEFAULT CURRENT_TIMESTAMP(6),
    updated_at TIMESTAMP(6) NOT NULL DEFAULT CURRENT_TIMESTAMP(6) ON UPDATE CURRENT_TIMESTAMP(6),
    PRIMARY KEY (id),
    UNIQUE KEY uq_migration_entity_map (source_system, source_entity_type, source_entity_id),
    KEY idx_migration_entity_target (target_entity_type, target_entity_id)
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_unicode_ci;
