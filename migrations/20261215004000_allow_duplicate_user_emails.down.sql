-- Restore unique email only when existing data satisfies the old constraint.
-- A duplicate email makes this ALTER fail without deleting user records.
ALTER TABLE users
    DROP INDEX idx_users_email,
    ADD UNIQUE KEY uq_users_email (email);
