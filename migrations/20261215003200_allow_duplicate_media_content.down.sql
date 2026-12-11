-- Refuse rollback when duplicate hashes exist; do not discard metadata.
-- Từ chối rollback khi có checksum trùng, không xóa dữ liệu.
ALTER TABLE media_metadata ADD UNIQUE KEY uq_media_checksum (checksum_sha256),
    DROP INDEX idx_media_checksum;
