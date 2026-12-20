-- B4 audit, idempotency and render invalidation records.
CREATE TABLE content_design_audits (
 id BIGINT UNSIGNED NOT NULL AUTO_INCREMENT,
 site_key VARCHAR(100) NOT NULL,
 actor_id BIGINT UNSIGNED NULL,
 action VARCHAR(40) NOT NULL,
 resource_type VARCHAR(40) NOT NULL,
 resource_id BIGINT UNSIGNED NULL,
 resource_version BIGINT UNSIGNED NULL,
 request_id VARCHAR(100) NULL,
 idempotency_key VARCHAR(100) NULL,
 details JSON NULL,
 created_at TIMESTAMP(6) NOT NULL DEFAULT CURRENT_TIMESTAMP(6),
 PRIMARY KEY(id), KEY idx_design_audit_resource(site_key,resource_type,resource_id), KEY idx_design_audit_created(site_key,created_at),
 UNIQUE KEY uq_design_audit_idempotency(site_key,idempotency_key),
 CONSTRAINT fk_design_audit_actor FOREIGN KEY(actor_id) REFERENCES users(id) ON DELETE SET NULL
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_unicode_ci;
CREATE TABLE content_render_invalidations (
 id BIGINT UNSIGNED NOT NULL AUTO_INCREMENT,
 site_key VARCHAR(100) NOT NULL,
 source_type VARCHAR(40) NOT NULL,
 source_id BIGINT UNSIGNED NOT NULL,
 source_version BIGINT UNSIGNED NULL,
 status VARCHAR(20) NOT NULL DEFAULT 'stale',
 fingerprint CHAR(64) NULL,
 created_at TIMESTAMP(6) NOT NULL DEFAULT CURRENT_TIMESTAMP(6),
 processed_at TIMESTAMP(6) NULL,
 PRIMARY KEY(id), KEY idx_render_invalidation(site_key,status,created_at),
 UNIQUE KEY uq_render_invalidation(site_key,source_type,source_id,source_version)
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_unicode_ci;
