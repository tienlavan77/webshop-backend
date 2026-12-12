-- Email is a contact field; username remains the unique account identity.
-- Preserve all existing users and add a non-unique email lookup index.
ALTER TABLE users
    DROP INDEX uq_users_email,
    ADD KEY idx_users_email (email);
