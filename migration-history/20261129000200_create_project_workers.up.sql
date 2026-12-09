CREATE TABLE project_workers (
    id BIGINT UNSIGNED NOT NULL AUTO_INCREMENT,

    project_id BIGINT UNSIGNED NOT NULL,
    process_id BIGINT UNSIGNED NULL,
    status VARCHAR(32) NOT NULL DEFAULT 'starting',

    started_at DATETIME(6) NULL,
    stopped_at DATETIME(6) NULL,
    last_heartbeat_at DATETIME(6) NULL,
    error_message TEXT NULL,

    created_at TIMESTAMP(6) NOT NULL DEFAULT CURRENT_TIMESTAMP(6),
    updated_at TIMESTAMP(6) NOT NULL DEFAULT CURRENT_TIMESTAMP(6)
        ON UPDATE CURRENT_TIMESTAMP(6),

    PRIMARY KEY (id),

    CONSTRAINT uq_project_workers_project_id UNIQUE (project_id),
    CONSTRAINT fk_project_workers_project
        FOREIGN KEY (project_id)
        REFERENCES projects(id)
        ON DELETE CASCADE,

    INDEX idx_project_workers_status (status),
    INDEX idx_project_workers_process_id (process_id),
    INDEX idx_project_workers_heartbeat (last_heartbeat_at)

) ENGINE=InnoDB
  DEFAULT CHARSET=utf8mb4
  COLLATE=utf8mb4_unicode_ci;
