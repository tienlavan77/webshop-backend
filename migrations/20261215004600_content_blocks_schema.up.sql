-- B2 content block storage: preserve legacy HTML and separate public revision selection.
ALTER TABLE contents
    ADD COLUMN blocks JSON NULL,
    ADD COLUMN blocks_schema_version SMALLINT UNSIGNED NULL,
    ADD COLUMN rendered_at DATETIME(3) NULL,
    ADD KEY idx_contents_blocks_schema_version (blocks_schema_version),
    ADD KEY idx_contents_format (entity_type, relation_id, language_code, body_format);

CREATE TABLE content_publications (
    id BIGINT UNSIGNED NOT NULL AUTO_INCREMENT,
    entity_type VARCHAR(40) NOT NULL,
    relation_id BIGINT UNSIGNED NOT NULL,
    language_code VARCHAR(10) NOT NULL,
    content_id BIGINT UNSIGNED NOT NULL,
    published_version BIGINT UNSIGNED NOT NULL,
    published_at DATETIME(3) NOT NULL,
    published_by BIGINT UNSIGNED NULL,
    created_at TIMESTAMP(6) NOT NULL DEFAULT CURRENT_TIMESTAMP(6),
    updated_at TIMESTAMP(6) NOT NULL DEFAULT CURRENT_TIMESTAMP(6) ON UPDATE CURRENT_TIMESTAMP(6),
    PRIMARY KEY (id),
    UNIQUE KEY uq_content_publication_entity (entity_type, relation_id, language_code),
    UNIQUE KEY uq_content_publication_version (content_id, language_code, published_version),
    KEY idx_content_publications_content (content_id, language_code),
    CONSTRAINT fk_content_publications_content FOREIGN KEY (content_id) REFERENCES contents(id) ON DELETE RESTRICT,
    CONSTRAINT fk_content_publications_user FOREIGN KEY (published_by) REFERENCES users(id) ON DELETE SET NULL,
    CONSTRAINT chk_content_publications_version CHECK (published_version > 0)
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_unicode_ci;
