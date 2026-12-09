-- Migration infrastructure: one auditable execution per requested migration.
CREATE TABLE migration_runs (
    id CHAR(36) NOT NULL,
    source_id BIGINT UNSIGNED NOT NULL,
    module VARCHAR(40) NOT NULL,
    status VARCHAR(20) NOT NULL DEFAULT 'running',
    dry_run BOOLEAN NOT NULL DEFAULT TRUE,
    checked_count BIGINT UNSIGNED NOT NULL DEFAULT 0,
    inserted_count BIGINT UNSIGNED NOT NULL DEFAULT 0,
    existing_count BIGINT UNSIGNED NOT NULL DEFAULT 0,
    error_count BIGINT UNSIGNED NOT NULL DEFAULT 0,
    started_at TIMESTAMP(6) NOT NULL DEFAULT CURRENT_TIMESTAMP(6),
    finished_at TIMESTAMP(6) NULL,
    PRIMARY KEY (id),
    CONSTRAINT fk_migration_runs_source FOREIGN KEY (source_id) REFERENCES migration_sources(id) ON DELETE RESTRICT,
    KEY idx_migration_runs_module_status (module, status)
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_unicode_ci;
