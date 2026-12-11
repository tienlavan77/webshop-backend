-- Explicit rollback removes settings; export configuration before production rollback.
-- Rollback xóa bảng settings; xuất cấu hình trước khi rollback production.
DROP TABLE settings;
