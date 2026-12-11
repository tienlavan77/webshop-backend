-- Schema follows docs/migrate-wordpress/thucong.
CREATE TABLE posts (
    id BIGINT UNSIGNED NOT NULL AUTO_INCREMENT,
    content_type VARCHAR(30) NOT NULL,
    author_id BIGINT UNSIGNED NULL,
    parent_id BIGINT UNSIGNED NULL,
    title VARCHAR(255) NOT NULL,
    slug VARCHAR(255) NOT NULL,
    featured_image_id BIGINT UNSIGNED NULL,
    status VARCHAR(30) NOT NULL DEFAULT 'draft',
    visibility VARCHAR(30) NOT NULL DEFAULT 'public',
    published_at DATETIME(3) NULL,
    created_at TIMESTAMP(6) NOT NULL DEFAULT CURRENT_TIMESTAMP(6),
    updated_at TIMESTAMP(6) NOT NULL DEFAULT CURRENT_TIMESTAMP(6)
        ON UPDATE CURRENT_TIMESTAMP(6),
    deleted_at DATETIME(3) NULL,
    source_system VARCHAR(100) NULL,
    source_id VARCHAR(191) NULL,
    PRIMARY KEY (id),
    UNIQUE KEY uq_posts_slug (slug),
    UNIQUE KEY uq_posts_source (source_system, source_id),
    KEY idx_posts_type_status (content_type, status),
    KEY idx_posts_author (author_id),
    KEY idx_posts_parent (parent_id),
    KEY idx_posts_featured_image (featured_image_id),
    CONSTRAINT fk_posts_author FOREIGN KEY (author_id) REFERENCES users(id) ON DELETE SET NULL,
    CONSTRAINT fk_posts_parent FOREIGN KEY (parent_id) REFERENCES posts(id) ON DELETE SET NULL,
    CONSTRAINT fk_posts_featured_image FOREIGN KEY (featured_image_id) REFERENCES media_files(id) ON DELETE SET NULL
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_unicode_ci;
