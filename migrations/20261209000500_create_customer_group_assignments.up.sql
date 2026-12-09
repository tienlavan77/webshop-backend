-- EC-001: many-to-many customer/group assignments.
-- EC-001: liên kết nhiều-nhiều giữa khách hàng và nhóm.

CREATE TABLE customer_group_assignments (
    customer_id BIGINT UNSIGNED NOT NULL,
    group_id BIGINT UNSIGNED NOT NULL,
    created_at TIMESTAMP(6) NOT NULL DEFAULT CURRENT_TIMESTAMP(6),

    PRIMARY KEY (customer_id, group_id),
    KEY idx_customer_group_assignments_group (group_id),
    CONSTRAINT fk_customer_group_assignments_customer
        FOREIGN KEY (customer_id) REFERENCES customers(id) ON DELETE CASCADE,
    CONSTRAINT fk_customer_group_assignments_group
        FOREIGN KEY (group_id) REFERENCES customer_groups(id) ON DELETE CASCADE
) ENGINE=InnoDB
  DEFAULT CHARSET=utf8mb4
  COLLATE=utf8mb4_unicode_ci;
