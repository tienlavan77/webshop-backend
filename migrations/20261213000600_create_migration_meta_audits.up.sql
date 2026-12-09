-- Migration infrastructure: disposition for every source metadata key.
CREATE TABLE migration_meta_audits (
    id BIGINT UNSIGNED NOT NULL AUTO_INCREMENT,
    source_system VARCHAR(100) NOT NULL,
    source_table VARCHAR(191) NOT NULL,
    meta_key VARCHAR(255) NOT NULL,
    source_count BIGINT UNSIGNED NOT NULL DEFAULT 0,
    disposition VARCHAR(20) NOT NULL,
    target_table VARCHAR(191) NULL,
    transform_rule VARCHAR(500) NULL,
    reason VARCHAR(1000) NULL,
    created_at TIMESTAMP(6) NOT NULL DEFAULT CURRENT_TIMESTAMP(6),
    updated_at TIMESTAMP(6) NOT NULL DEFAULT CURRENT_TIMESTAMP(6) ON UPDATE CURRENT_TIMESTAMP(6),
    PRIMARY KEY (id),
    UNIQUE KEY uq_migration_meta_audit (source_system, source_table, meta_key)
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_unicode_ci;
