-- WordPress identity import: add users legacy status.
-- Forward-only schema migration; restore a verified backup instead of dropping imported data.

ALTER TABLE users
    ADD COLUMN legacy_status INT NOT NULL DEFAULT 0 AFTER is_active;
