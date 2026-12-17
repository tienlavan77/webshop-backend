-- Remove the optional duplicate reference without deleting any user records.
ALTER TABLE users
    DROP INDEX idx_users_duplicate,
    DROP COLUMN duplicate;
