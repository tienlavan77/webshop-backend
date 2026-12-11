-- Schema follows docs/migrate-wordpress/thucong.
CREATE TABLE user_profiles (
    user_id BIGINT UNSIGNED NOT NULL,
    first_name VARCHAR(100) NULL,
    last_name VARCHAR(100) NULL,
    full_name VARCHAR(255) NULL,
    phone VARCHAR(40) NULL,
    customer_code VARCHAR(64) NULL,
    avatar_media_id BIGINT UNSIGNED NULL,
    gender VARCHAR(20) NULL,
    date_of_birth DATE NULL,
    company_name VARCHAR(255) NULL,
    tax_number VARCHAR(50) NULL,
    website VARCHAR(255) NULL,
    bio TEXT NULL,
    locale VARCHAR(20) NULL,
    timezone VARCHAR(64) NULL,
    created_at TIMESTAMP(6) NOT NULL DEFAULT CURRENT_TIMESTAMP(6),
    updated_at TIMESTAMP(6) NOT NULL DEFAULT CURRENT_TIMESTAMP(6)
        ON UPDATE CURRENT_TIMESTAMP(6),
    PRIMARY KEY (user_id),
    UNIQUE KEY uq_user_profiles_customer_code (customer_code),
    KEY idx_user_profiles_phone (phone),
    CONSTRAINT fk_user_profiles_user
        FOREIGN KEY (user_id) REFERENCES users(id) ON DELETE CASCADE,
    CONSTRAINT fk_user_profiles_avatar
        FOREIGN KEY (avatar_media_id) REFERENCES media_files(id) ON DELETE SET NULL
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_unicode_ci;
