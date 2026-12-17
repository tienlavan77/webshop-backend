-- Preserve the original WordPress user ID for direct comparison; native users stay NULL.
-- IDs can repeat across WordPress sources, so this lookup index is not unique.
ALTER TABLE users
    ADD COLUMN wp_user_id BIGINT UNSIGNED NULL,
    ADD KEY idx_users_wp_user_id (wp_user_id);
