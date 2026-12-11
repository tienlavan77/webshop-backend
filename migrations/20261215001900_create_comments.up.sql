-- Schema follows docs/migrate-wordpress/thucong.
CREATE TABLE comments (
    id BIGINT UNSIGNED NOT NULL AUTO_INCREMENT,
    entity_type VARCHAR(40) NOT NULL,
    relation_id BIGINT UNSIGNED NOT NULL,
    author_id BIGINT UNSIGNED NULL,
    author_name VARCHAR(255) NOT NULL,
    author_email VARCHAR(320) NULL,
    author_url VARCHAR(512) NULL,
    author_ip VARBINARY(16) NULL,
    user_agent VARCHAR(512) NULL,
    parent_id BIGINT UNSIGNED NULL,
    content TEXT NOT NULL,
    comment_type VARCHAR(30) NOT NULL DEFAULT 'comment',
    status VARCHAR(30) NOT NULL DEFAULT 'pending',
    created_at DATETIME(3) NOT NULL,
    updated_at DATETIME(3) NOT NULL,
    source_system VARCHAR(100) NULL,
    source_id VARCHAR(191) NULL,
    PRIMARY KEY (id),
    UNIQUE KEY uq_comments_source (source_system, source_id),
    KEY idx_comments_entity_status (entity_type, relation_id, status),
    KEY idx_comments_author (author_id),
    KEY idx_comments_parent (parent_id),
    KEY idx_comments_created (created_at),
    CONSTRAINT fk_comments_author
        FOREIGN KEY (author_id) REFERENCES users(id) ON DELETE SET NULL,
    CONSTRAINT fk_comments_parent
        FOREIGN KEY (parent_id) REFERENCES comments(id) ON DELETE SET NULL
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_unicode_ci;
