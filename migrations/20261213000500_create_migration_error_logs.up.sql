-- Migration infrastructure: redacted per-source-row errors.
CREATE TABLE migration_error_logs (
    id BIGINT UNSIGNED NOT NULL AUTO_INCREMENT,
    run_id CHAR(36) NOT NULL,
    module VARCHAR(40) NOT NULL,
    source_entity_id VARCHAR(191) NULL,
    error_code VARCHAR(64) NULL,
    message VARCHAR(1000) NOT NULL,
    retryable BOOLEAN NOT NULL DEFAULT FALSE,
    created_at TIMESTAMP(6) NOT NULL DEFAULT CURRENT_TIMESTAMP(6),
    PRIMARY KEY (id),
    KEY idx_migration_errors_run (run_id, module)
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_unicode_ci;
