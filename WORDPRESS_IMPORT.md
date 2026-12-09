# WordPress migration CLI

Giao diện hiện tại là `webshop wp`. Lệnh dài cũ và các tùy chọn import legacy đã được gỡ.

```bash
webshop wp --module users --database in_test --user tinsinhphucer --prefix shop_
webshop wp --help
```

Host mặc định `127.0.0.1`, port mặc định `3306`. Mật khẩu lấy từ `WP_PASSWORD` hoặc nhập ẩn khi được yêu cầu.

Hiện command chỉ chạy preflight: kiểm tra bảng nguồn và đếm dòng, không import hay ghi dữ liệu đích. Không dùng kết quả này để kết luận migration đã hoàn thành. Các importer theo module, checkpoint/resume và đối soát đầy đủ vẫn cần triển khai theo [migration-plan.md](docs/migrate-wordpress/migration-plan.md).

Các importer cũ dùng `legacy_id_mappings`, `wordpress_import_runs` và `content_items` đã được gỡ khỏi CLI. Không có đường fallback sang schema legacy.
