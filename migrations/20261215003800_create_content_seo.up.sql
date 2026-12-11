-- Consolidated SEO for posts/products/terms with source metadata preserved for review.
-- SEO gom cho post/product/term, giữ metadata nguồn để đối soát key/plugin chưa hỗ trợ.
CREATE TABLE content_seo (
 id BIGINT UNSIGNED NOT NULL AUTO_INCREMENT,
 entity_type VARCHAR(40) NOT NULL,
 relation_id BIGINT UNSIGNED NOT NULL,
 language_code VARCHAR(10) NOT NULL DEFAULT 'vi',
 meta_title TEXT NULL, meta_description TEXT NULL, focus_keywords JSON NULL,
 canonical_url TEXT NULL, robots JSON NULL, advanced_robots JSON NULL,
 og_title TEXT NULL, og_description TEXT NULL,
 og_image_id BIGINT UNSIGNED NULL, og_image_url TEXT NULL,
 twitter_card VARCHAR(30) NULL, twitter_title TEXT NULL, twitter_description TEXT NULL,
 twitter_image_id BIGINT UNSIGNED NULL, twitter_image_url TEXT NULL,
 schema_data JSON NULL,
 source_metadata JSON NULL,
 source_system VARCHAR(100) NULL, source_entity_id VARCHAR(191) NULL,
 created_at TIMESTAMP(6) NOT NULL DEFAULT CURRENT_TIMESTAMP(6),
 updated_at TIMESTAMP(6) NOT NULL DEFAULT CURRENT_TIMESTAMP(6) ON UPDATE CURRENT_TIMESTAMP(6),
 PRIMARY KEY(id),
 UNIQUE KEY uq_content_seo_entity_language(entity_type,relation_id,language_code),
 UNIQUE KEY uq_content_seo_source(source_system,entity_type,source_entity_id),
 KEY idx_content_seo_og_image(og_image_id), KEY idx_content_seo_twitter_image(twitter_image_id),
 CONSTRAINT fk_content_seo_og_image FOREIGN KEY(og_image_id) REFERENCES media_files(id) ON DELETE SET NULL,
 CONSTRAINT fk_content_seo_twitter_image FOREIGN KEY(twitter_image_id) REFERENCES media_files(id) ON DELETE SET NULL,
 CONSTRAINT chk_content_seo_entity CHECK(entity_type IN ('post','product','term'))
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_unicode_ci;
