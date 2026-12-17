-- Remove the optional WordPress comparison field without touching identity mappings.
ALTER TABLE users
    DROP INDEX idx_users_wp_user_id,
    DROP COLUMN wp_user_id;
