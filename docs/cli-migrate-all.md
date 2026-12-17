# WordPress batch migration: `webshop migrate all`

Lệnh đọc kết nối WP_* và DATABASE_URL đích từ cùng file cấu hình với `migrate add` và `wp`. Không sửa `.env`, không tự chạy schema migration, không ghi vào database WordPress.

```bash
# Root dự án, dùng cấu hình .env/webshop.env đã lưu
./target/debug/webshop migrate all

# Chọn rõ file cấu hình khi cần
./target/debug/webshop migrate all --env-file /path/to/webshop.env

# Production: chạy tại install root có sites/print/webshop.env
./webshop migrate all --site print

# Chỉ lệnh có --confirm mới ghi dữ liệu
./webshop migrate all --site print --confirm
```

`webshop migrate` vẫn chỉ chạy SQL schema. `webshop migrate add` vẫn cấu hình nguồn. Các lệnh `webshop wp --module ...` tiếp tục hoạt động.

Lệnh đọc information_schema để liệt kê bảng thuộc đúng WP_TABLE_PREFIX; thống kê post_type và chọn module tương ứng. Thứ tự là users → media → taxonomy → cms → products → variants → attributes → orders → seo, chỉ chạy phần có nguồn tương ứng. Thiếu bảng mà importer cần sẽ dừng trước khi chạy bất kỳ module nào. Lệnh kiểm tra sự tồn tại các bảng đích và migration SQLx bị lỗi; kiểm tra này không thay thế kiểm tra từng cột/constraint trong importer.

- `users` gồm profile, địa chỉ, role customer; không gọi customers lần nữa.
- `orders` gồm order items, địa chỉ, điều chỉnh, lịch sử coupon, ghi chú, payment, shipment và refund; không gọi lại payment/shipping/refunds riêng.
- Không tự bật inventory: importer confirm chưa hoàn tất.
- Không import định nghĩa coupon, comment/review chung, site settings/options hoặc dữ liệu plugin chưa có importer. Options vẫn có thể được SEO đọc làm ngữ cảnh.
- Revision không chuyển. Post type khác được liệt kê với số dòng bị loại.
- `tables_without_importer` liệt kê bảng không nằm trong tập bảng mà các module đã chọn sử dụng. Bảng được sử dụng cũng không có nghĩa mọi row/key đều được chuyển; xem phạm vi từng importer.
- Có dữ liệu trong HPOS wc_orders thì dừng: importer hiện đọc legacy posts, chưa có đối soát HPOS/legacy đáng tin cậy.
- Media chuyển bản ghi và metadata theo importer hiện có; batch không bảo đảm copy/xác minh checksum file.
- Product importer chuyển thêm product_meta của sản phẩm cha, body/excerpt và liên kết ảnh/category/tag. Chưa bao phủ metadata riêng của variation và toàn bộ kế hoạch giá. `all` không có nghĩa toàn bộ dữ liệu WordPress đã được hỗ trợ.

Mặc định chỉ preflight. Preflight chạy lần lượt mọi module đã chọn, thu thập lỗi, trả exit code khác 0 nếu chưa đạt. Dữ liệu phụ thuộc được kiểm tra với mapping đang có tại đích; trên đích mới, thiếu mapping có thể khiến các module sau thất bại. Products preflight kiểm tra metadata/content, xung đột và mapping. Liên kết upsell/cross-sell tới sản phẩm mới trong cùng batch được ghi nhận ở product_dependencies_pending, chưa thể đối chiếu ID đích trước khi tạo sản phẩm. Không dùng báo cáo này như cam kết confirm chắc chắn thành công.

Thiếu mapping không chứng minh dữ liệu nguồn bị hỏng, cũng không được coi là đã kiểm tra thành công. Đối chiếu `source_system` và cấu hình nguồn nếu đã import trước đó. Với đích mới, kiểm tra rồi confirm từng module tiên quyết theo thứ tự ở trên; ví dụ `webshop wp --site print --module users`, sau khi kiểm tra kết quả mới dùng cùng lệnh có `--confirm`. Preflight users không tạo mapping cho CMS/orders. Khi prerequisites đã import, chạy lại preflight các module phụ thuộc. Không bỏ qua kiểm tra hoặc gán source ID trực tiếp làm target ID.

Sản phẩm WordPress có title/slug rỗng được tạo nhãn đích ổn định `WordPress product <ID>` / `wp-product-<ID>`, ghi rõ source ID trong `product_warnings`. Giá trị nguồn và fingerprint gốc được giữ nguyên, không sửa WordPress. Tên/slug có dữ liệu không bị cắt hoặc đổi; xung đột slug/code vẫn dừng nguyên module. Thông báo lỗi của từng module được in ra stderr ngay khi xảy ra, ngoài JSON report cuối batch, để log production chứa nguyên nhân cụ thể.

Mapping được ghi cùng transaction với bản ghi đích khi import thành công. Batch `--confirm` tạo mapping users/media/taxonomy trước khi chạy CMS/products, rồi tạo mapping variants trước attributes. Category/tag của sản phẩm dùng mapping `term_taxonomy` theo `term_taxonomy_id`, thống nhất với taxonomy importer; không dùng `term_id` làm ID đích.

Khi `--confirm`, mỗi module chạy preflight riêng trước khi import. Mỗi module có transaction riêng, **không có một transaction bao trùm cả batch**. Module lỗi thì dừng, các module đã commit được giữ nguyên. JSON giữ `results` cùng run_id, `failures`, `not_attempted`, `complete` và các giới hạn trong `notes`. Có thể chạy lại sau khi xử lý nguyên nhân; mapping/fingerprint hiện có sẽ kiểm tra dữ liệu đã chuyển, không tự ghi đè xung đột.

Giữ nguồn không bị chỉnh sửa trong quá trình chuyển và backup database đích trước confirm. Advisory lock ngăn hai lệnh `migrate all` chạy đồng thời trên cùng MariaDB server; không chặn các lệnh import riêng hoặc thao tác ứng dụng.

Build tại máy phát triển:

```bash
cargo build --locked --bin webshop
./target/debug/webshop migrate all --help
```

## Registry và phân loại lỗi mapping

CLI mới nhúng registry trong `mapping-wp/manifest.toml` và chính sách trong `mapping-wp/policies.toml`. Xem bằng `webshop migrate mapping`; kiểm tra inventory tên cột đích bằng `webshop migrate mapping --site print --check`. Đây chưa phải engine source-to-column hoàn chỉnh; report ghi `field_engine_complete=false`.

Kết quả batch có `validation`, `pending_prerequisites` và `failures` riêng. Thiếu mapping tiên quyết là pending, vẫn `complete=false`; không được coi là preflight passed. Mapping sai loại hoặc target đã bị xóa là invalid. Confirm dừng ở cả hai loại, giữ module trước đã commit.

`source_connection` và `mapping_sources` giúp xác định sai nguồn. Identity vẫn phụ thuộc host/port/database/prefix. Đổi database sang `in_test` được coi là nguồn khác; CLI không tự nhận tài khoản bằng username/email hoặc đổi provenance mapping cũ. Nếu không có mapping cho nguồn đang chọn nhưng có identity khác, report báo `source_identity_changed`.

Chi tiết phạm vi đã triển khai và còn thiếu: [mapping-wp/implementation.md](mapping-wp/implementation.md).
