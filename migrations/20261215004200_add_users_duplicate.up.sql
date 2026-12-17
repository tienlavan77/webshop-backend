-- Identify the original Webshop user when an imported account is a duplicate copy.
-- Native and original accounts retain NULL; use the same integer type as users.id.
ALTER TABLE users
    ADD COLUMN duplicate BIGINT UNSIGNED NULL,
    ADD KEY idx_users_duplicate (duplicate);
