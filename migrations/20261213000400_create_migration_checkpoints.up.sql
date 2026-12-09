-- Migration infrastructure: resumable module cursors.
CREATE TABLE migration_checkpoints (
    id BIGINT UNSIGNED NOT NULL AUTO_INCREMENT,
    run_id CHAR(36) NOT NULL,
    module VARCHAR(40) NOT NULL,
    cursor_value VARCHAR(191) NOT NULL,
    processed_count BIGINT UNSIGNED NOT NULL DEFAULT 0,
    committed_at TIMESTAMP(6) NOT NULL DEFAULT CURRENT_TIMESTAMP(6),
    PRIMARY KEY (id),
    UNIQUE KEY uq_migration_checkpoint (run_id, module)
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_unicode_ci;
