-- Normalize unified attribute child descriptions so the API never emits NULL.
UPDATE product_attributes
SET description = ''
WHERE parent_id IS NOT NULL AND description IS NULL;
