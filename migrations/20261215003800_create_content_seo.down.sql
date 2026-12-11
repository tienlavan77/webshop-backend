-- Explicit rollback removes the SEO table; export content before applying down in production.
-- Rollback tường minh xóa bảng SEO; xuất dữ liệu trước khi chạy down trên production.
DROP TABLE content_seo;
