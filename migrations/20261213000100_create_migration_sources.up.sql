-- Migration infrastructure: registered read-only source databases.
CREATE TABLE migration_sources (
    id BIGINT UNSIGNED NOT NULL AUTO_INCREMENT,
    source_system VARCHAR(100) NOT NULL,
    database_name VARCHAR(191) NOT NULL,
    source_identity CHAR(64) NOT NULL,
    table_prefix VARCHAR(48) NOT NULL,
    created_at TIMESTAMP(6) NOT NULL DEFAULT CURRENT_TIMESTAMP(6),
    PRIMARY KEY (id),
    UNIQUE KEY uq_migration_source (source_system, source_identity)
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_unicode_ci;
