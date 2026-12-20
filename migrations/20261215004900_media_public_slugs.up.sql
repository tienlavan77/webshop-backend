-- Friendly public media URLs; storage_path remains private filesystem metadata.
ALTER TABLE media_metadata
    ADD COLUMN public_slug VARCHAR(255) NULL;

UPDATE media_metadata m
JOIN media_files f ON f.id=m.media_file_id
SET m.public_slug = LOWER(REPLACE(REPLACE(REPLACE(f.file_name, ' ', '-'), '_', '-'), '/', '-'))
WHERE m.public_slug IS NULL AND f.file_name <> '';

CREATE INDEX idx_media_public_slug ON media_metadata(public_slug);
