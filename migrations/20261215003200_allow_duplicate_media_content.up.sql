-- Distinct attachments may have identical file bytes.
-- Cho phép attachment khác nhau chứa nội dung file giống nhau.
ALTER TABLE media_metadata DROP INDEX uq_media_checksum,
    ADD KEY idx_media_checksum (checksum_sha256);
