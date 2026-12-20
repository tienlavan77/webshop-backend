-- B4 design system: site-scoped themes, templates, global blocks and reusable patterns.
CREATE TABLE content_themes (
    id BIGINT UNSIGNED NOT NULL AUTO_INCREMENT,
    site_key VARCHAR(100) NOT NULL,
    name VARCHAR(120) NOT NULL,
    version BIGINT UNSIGNED NOT NULL,
    tokens JSON NOT NULL,
    status VARCHAR(20) NOT NULL DEFAULT 'draft',
    created_by BIGINT UNSIGNED NULL,
    created_at TIMESTAMP(6) NOT NULL DEFAULT CURRENT_TIMESTAMP(6),
    updated_at TIMESTAMP(6) NOT NULL DEFAULT CURRENT_TIMESTAMP(6) ON UPDATE CURRENT_TIMESTAMP(6),
    PRIMARY KEY (id),
    UNIQUE KEY uq_content_theme_version (site_key, name, version),
    KEY idx_content_themes_site_status (site_key, status),
    CONSTRAINT fk_content_themes_user FOREIGN KEY (created_by) REFERENCES users(id) ON DELETE SET NULL,
    CONSTRAINT chk_content_themes_status CHECK (status IN ('draft','published','archived'))
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_unicode_ci;

CREATE TABLE content_templates (
    id BIGINT UNSIGNED NOT NULL AUTO_INCREMENT,
    site_key VARCHAR(100) NOT NULL,
    content_type VARCHAR(40) NOT NULL,
    name VARCHAR(120) NOT NULL,
    version BIGINT UNSIGNED NOT NULL,
    document JSON NOT NULL,
    theme_id BIGINT UNSIGNED NULL,
    status VARCHAR(20) NOT NULL DEFAULT 'draft',
    created_by BIGINT UNSIGNED NULL,
    created_at TIMESTAMP(6) NOT NULL DEFAULT CURRENT_TIMESTAMP(6),
    updated_at TIMESTAMP(6) NOT NULL DEFAULT CURRENT_TIMESTAMP(6) ON UPDATE CURRENT_TIMESTAMP(6),
    PRIMARY KEY (id),
    UNIQUE KEY uq_content_template_version (site_key, name, version),
    KEY idx_content_templates_lookup (site_key, content_type, status),
    CONSTRAINT fk_content_templates_theme FOREIGN KEY (theme_id) REFERENCES content_themes(id) ON DELETE SET NULL,
    CONSTRAINT fk_content_templates_user FOREIGN KEY (created_by) REFERENCES users(id) ON DELETE SET NULL,
    CONSTRAINT chk_content_templates_status CHECK (status IN ('draft','published','archived'))
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_unicode_ci;

CREATE TABLE content_global_blocks (
    id BIGINT UNSIGNED NOT NULL AUTO_INCREMENT,
    site_key VARCHAR(100) NOT NULL,
    name VARCHAR(120) NOT NULL,
    document JSON NOT NULL,
    version BIGINT UNSIGNED NOT NULL DEFAULT 1,
    status VARCHAR(20) NOT NULL DEFAULT 'draft',
    created_by BIGINT UNSIGNED NULL,
    created_at TIMESTAMP(6) NOT NULL DEFAULT CURRENT_TIMESTAMP(6),
    updated_at TIMESTAMP(6) NOT NULL DEFAULT CURRENT_TIMESTAMP(6) ON UPDATE CURRENT_TIMESTAMP(6),
    PRIMARY KEY (id),
    UNIQUE KEY uq_content_global_block_version (site_key, name, version),
    KEY idx_content_global_blocks_status (site_key, status),
    CONSTRAINT fk_content_global_blocks_user FOREIGN KEY (created_by) REFERENCES users(id) ON DELETE SET NULL,
    CONSTRAINT chk_content_global_blocks_status CHECK (status IN ('draft','published','archived'))
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_unicode_ci;

CREATE TABLE content_patterns (
    id BIGINT UNSIGNED NOT NULL AUTO_INCREMENT,
    site_key VARCHAR(100) NOT NULL,
    name VARCHAR(120) NOT NULL,
    content_type VARCHAR(40) NOT NULL,
    document JSON NOT NULL,
    version BIGINT UNSIGNED NOT NULL DEFAULT 1,
    status VARCHAR(20) NOT NULL DEFAULT 'draft',
    created_by BIGINT UNSIGNED NULL,
    created_at TIMESTAMP(6) NOT NULL DEFAULT CURRENT_TIMESTAMP(6),
    updated_at TIMESTAMP(6) NOT NULL DEFAULT CURRENT_TIMESTAMP(6) ON UPDATE CURRENT_TIMESTAMP(6),
    PRIMARY KEY (id),
    UNIQUE KEY uq_content_pattern_version (site_key, name, version),
    KEY idx_content_patterns_lookup (site_key, content_type, status),
    CONSTRAINT fk_content_patterns_user FOREIGN KEY (created_by) REFERENCES users(id) ON DELETE SET NULL,
    CONSTRAINT chk_content_patterns_status CHECK (status IN ('draft','published','archived'))
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_unicode_ci;

CREATE TABLE content_block_dependencies (
    id BIGINT UNSIGNED NOT NULL AUTO_INCREMENT,
    site_key VARCHAR(100) NOT NULL,
    source_type VARCHAR(40) NOT NULL,
    source_id BIGINT UNSIGNED NOT NULL,
    source_version BIGINT UNSIGNED NOT NULL,
    target_type VARCHAR(40) NOT NULL,
    target_id BIGINT UNSIGNED NOT NULL,
    target_version BIGINT UNSIGNED NULL,
    relation_type VARCHAR(40) NOT NULL,
    created_at TIMESTAMP(6) NOT NULL DEFAULT CURRENT_TIMESTAMP(6),
    PRIMARY KEY (id),
    UNIQUE KEY uq_content_dependency (site_key, source_type, source_id, source_version, target_type, target_id, relation_type),
    KEY idx_content_dependency_target (site_key, target_type, target_id),
    CONSTRAINT chk_content_dependency_versions CHECK (source_version > 0 AND (target_version IS NULL OR target_version > 0))
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_unicode_ci;
