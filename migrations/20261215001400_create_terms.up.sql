-- Schema follows docs/migrate-wordpress/thucong.
CREATE TABLE terms (
    id BIGINT UNSIGNED NOT NULL AUTO_INCREMENT,
    term_type VARCHAR(40) NOT NULL,
    name VARCHAR(200) NOT NULL,
    slug VARCHAR(200) NOT NULL,
    parent_id BIGINT UNSIGNED NULL,
    featured_image_id BIGINT UNSIGNED NULL,
    status VARCHAR(30) NOT NULL DEFAULT 'active',
    source_system VARCHAR(100) NULL,
    source_id VARCHAR(191) NULL,
    source_taxonomy VARCHAR(100) NULL,
    created_at TIMESTAMP(6) NOT NULL DEFAULT CURRENT_TIMESTAMP(6),
    updated_at TIMESTAMP(6) NOT NULL DEFAULT CURRENT_TIMESTAMP(6)
        ON UPDATE CURRENT_TIMESTAMP(6),
    PRIMARY KEY (id),
    UNIQUE KEY uq_terms_source (source_system, source_id, source_taxonomy),
    UNIQUE KEY uq_terms_type_slug (term_type, slug),
    KEY idx_terms_parent (parent_id),
    KEY idx_terms_featured_image (featured_image_id),
    KEY idx_terms_type_status (term_type, status),
    CONSTRAINT fk_terms_parent
        FOREIGN KEY (parent_id) REFERENCES terms(id) ON DELETE SET NULL,
    CONSTRAINT fk_terms_featured_image
        FOREIGN KEY (featured_image_id) REFERENCES media_files(id) ON DELETE SET NULL
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_unicode_ci;
