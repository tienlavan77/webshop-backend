-- Schema follows docs/migrate-wordpress/thucong.
CREATE TABLE product_attributes (
    id BIGINT UNSIGNED NOT NULL AUTO_INCREMENT,
    code VARCHAR(200) NOT NULL,
    name VARCHAR(200) NOT NULL,
    input_type VARCHAR(20) NOT NULL DEFAULT 'select',
    sort_by VARCHAR(20) NOT NULL DEFAULT 'menu_order',
    is_public BOOLEAN NOT NULL DEFAULT FALSE,
    status VARCHAR(30) NOT NULL DEFAULT 'active',
    created_at TIMESTAMP(6) NOT NULL DEFAULT CURRENT_TIMESTAMP(6),
    updated_at TIMESTAMP(6) NOT NULL DEFAULT CURRENT_TIMESTAMP(6)
        ON UPDATE CURRENT_TIMESTAMP(6),
    PRIMARY KEY (id),
    UNIQUE KEY uq_product_attributes_code (code),
    CONSTRAINT chk_product_attributes_sort
        CHECK (sort_by IN ('menu_order', 'name', 'name_num', 'id')),
    CONSTRAINT chk_product_attributes_status
        CHECK (status IN ('active', 'inactive'))
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_unicode_ci;
