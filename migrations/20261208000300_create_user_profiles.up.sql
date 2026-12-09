-- WordPress identity import: create user profiles.
-- Forward-only schema migration; restore a verified backup instead of dropping imported data.

CREATE TABLE user_profiles (
    user_id BIGINT UNSIGNED NOT NULL,
    display_name VARCHAR(250) NULL,
    nickname VARCHAR(250) NULL,
    first_name VARCHAR(100) NULL,
    last_name VARCHAR(100) NULL,
    user_nicename VARCHAR(200) NULL,
    biography LONGTEXT NULL,
    website_url VARCHAR(500) NULL,
    locale VARCHAR(20) NULL,
    created_at TIMESTAMP(6) NOT NULL DEFAULT CURRENT_TIMESTAMP(6),
    updated_at TIMESTAMP(6) NOT NULL DEFAULT CURRENT_TIMESTAMP(6)
        ON UPDATE CURRENT_TIMESTAMP(6),
    PRIMARY KEY (user_id),
    CONSTRAINT fk_user_profiles_user
        FOREIGN KEY (user_id) REFERENCES users(id) ON DELETE CASCADE
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_unicode_ci;
