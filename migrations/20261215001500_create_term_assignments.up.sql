-- Schema follows docs/migrate-wordpress/thucong.
CREATE TABLE term_assignments (
    id BIGINT UNSIGNED NOT NULL AUTO_INCREMENT,
    term_id BIGINT UNSIGNED NOT NULL,
    entity_type VARCHAR(40) NOT NULL,
    entity_id BIGINT UNSIGNED NOT NULL,
    sort_order INT NOT NULL DEFAULT 0,
    source_system VARCHAR(100) NULL,
    source_object_id VARCHAR(191) NULL,
    source_taxonomy_id VARCHAR(191) NULL,
    created_at TIMESTAMP(6) NOT NULL DEFAULT CURRENT_TIMESTAMP(6),
    PRIMARY KEY (id),
    UNIQUE KEY uq_term_assignment (term_id, entity_type, entity_id),
    KEY idx_term_assignments_entity (entity_type, entity_id),
    KEY idx_term_assignments_term (term_id),
    CONSTRAINT fk_term_assignments_term
        FOREIGN KEY (term_id) REFERENCES terms(id) ON DELETE CASCADE
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_unicode_ci;
