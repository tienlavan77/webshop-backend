DROP TABLE IF EXISTS content_publications;

ALTER TABLE contents
    DROP INDEX idx_contents_blocks_schema_version,
    DROP INDEX idx_contents_format,
    DROP COLUMN rendered_at,
    DROP COLUMN blocks_schema_version,
    DROP COLUMN blocks;
