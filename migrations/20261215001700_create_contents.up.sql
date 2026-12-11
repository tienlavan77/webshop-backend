-- Schema follows docs/migrate-wordpress/thucong.
CREATE TABLE contents (
    id BIGINT UNSIGNED NOT NULL AUTO_INCREMENT,
    entity_type VARCHAR(40) NOT NULL,
    relation_id BIGINT UNSIGNED NOT NULL,
    language_code VARCHAR(10) NOT NULL DEFAULT 'vi',
    excerpt TEXT NULL,
    body LONGTEXT NULL,
    body_format VARCHAR(30) NOT NULL DEFAULT 'html',
    content_hash CHAR(64) NULL,
    word_count INT UNSIGNED NULL,
    reading_time_seconds INT UNSIGNED NULL,
    created_at TIMESTAMP(6) NOT NULL DEFAULT CURRENT_TIMESTAMP(6),
    updated_at TIMESTAMP(6) NOT NULL DEFAULT CURRENT_TIMESTAMP(6)
        ON UPDATE CURRENT_TIMESTAMP(6),
    PRIMARY KEY (id),
    UNIQUE KEY uq_contents_entity_language (entity_type, relation_id, language_code),
    KEY idx_contents_entity (entity_type, relation_id),
    KEY idx_contents_hash (content_hash)
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_unicode_ci;
