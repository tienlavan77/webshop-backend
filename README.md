# Webshop Backend

Backend Rust cho website blog và bán hàng, dùng Axum, Tokio và MariaDB/MySQL. Ba executable: `webshop-server`, `webshop` và `webshop-bootstrap`.

- [Tài liệu kỹ thuật](docs/backend-technical.md)
- [API CRUD và nghiệp vụ](docs/api-crud.md)
- [Cài đặt binary trên VPS](docs/install-binary.md)
- [Release và update](releases/README.md)
- [Kế hoạch mapping WordPress](docs/mapping-wp/plan.md)

Chạy server tại source root sau khi cấu hình `.env` và migration database:

```bash
cargo run --locked --bin webshop-server
```

Cổng mặc định là `3300`; `.env` dev hiện tại đặt `3400`, truy cập `http://127.0.0.1:3400/api/health/ready`. Host/cổng cấu hình bằng `APP_HOST` và `APP_PORT`.

Đăng ký CLI cho user:

```bash
cargo run --locked --bin webshop -- install-bin
webshop --version
```

Binary user ở `~/.local/bin/webshop`; thêm `~/.local/bin` vào PATH nếu cần. Khi đăng ký lại từ source, dùng `install-bin --force`. Production nâng cấp theo cơ chế release/update của bản cài.
