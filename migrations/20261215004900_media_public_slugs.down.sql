DROP INDEX idx_media_public_slug ON media_metadata;
ALTER TABLE media_metadata DROP COLUMN public_slug;
