# Hợp đồng xử lý trùng products và product_variants

Trạng thái: đặc tả bổ sung cho `docs/mapping-wp/plan.md`; chưa phải rule được importer tự động thực thi. Không sửa WordPress, không xóa bản ghi đích hoặc sửa SQLx history để vượt collision.

## Ánh xạ đang gây lỗi

| Trường đích | Quy tắc code hiện tại | Khóa kiểm tra |
|---|---|---|
| products.product_code | SKU trong wc_product_meta_lookup; nếu rỗng dùng `wp-<WP_ID>` | Unique product_code theo collation đích |
| products.slug | post_name; nếu rỗng dùng `wp-product-<WP_ID>` | Unique slug theo collation đích |
| product_variants.sku của variant mặc định | `<product_code>-default` | Unique sku theo collation đích |
| migration_entity_maps | `(source_system, products, WP_ID)` → products.id | Identity nguồn; không tra bằng code/slug để tự nhận bản ghi |

`unmapped destination code/slug/SKU collision` nghĩa là chưa có mapping products hợp lệ cho identity nguồn hiện tại, nhưng ít nhất một trong ba khóa trên đã có ở đích. Thông báo hiện chưa chỉ rõ khóa nào. Không thể kết luận sản phẩm nguồn ID 876 đã chuyển thành công chỉ từ lỗi này. SKU được kiểm tra ở đây là SKU mặc định được sinh, không nhất thiết là SKU variation trong WordPress.

## Bảng quyết định an toàn

| Điều kiện | Quyết định | Ghi dữ liệu |
|---|---|---|
| Có mapping đúng source/entity/ID; fingerprint không đổi; target tồn tại; trường sở hữu và các liên kết được đối soát đúng | `existing`; dùng lại ID đã map | Không tạo lại product/variant |
| Có mapping nhưng fingerprint nguồn đổi | `source_changed`; yêu cầu chế độ sync riêng | Không ghi đè |
| Có mapping nhưng sai target type, target mất, hoặc trường đích đã bị sửa | `mapping_conflict` / `dangling_target` / `target_changed` | Dừng transaction module, giữ bằng chứng |
| Chưa map; code, slug và SKU dự kiến đều trống chỗ; dữ liệu hợp lệ | `ready_to_insert` | Chỉ confirm mới tạo row và mapping trong cùng transaction |
| Chưa map; chỉ code trùng | Tạo bản sao với code ổn định `wp-product-<WP_ID>` | Giữ source code trong warning; không gộp product khác |
| Chưa map; chỉ slug trùng | Tạo bản sao với slug ổn định `wp-product-<WP_ID>` | Giữ slug nguồn trong warning; URL cũ không bị nhận nhầm |
| SKU mặc định trùng | Tạo SKU `wp-product-<WP_ID>-default` | Không dùng variant thuộc product khác |
| Code và slug trỏ cùng một product đích | Vẫn conflict khi chưa có bằng chứng provenance | Trùng khóa chưa chứng minh cùng entity |
| Code và slug trỏ hai product đích khác nhau | `ambiguous_identity`; dừng | Không chọn một bản ghi tùy ý |
| Khóa trùng thuộc entity có mapping nguồn/ID khác | `owned_by_other_source`; dừng | Không lấy quyền sở hữu hoặc sửa mapping cũ |
| Database nguồn đổi tên/host/prefix, bản sao có cùng WP_ID | `source_identity_changed`; cần đối soát continuity riêng | Không đổi identity/mapping ngầm |
| Cùng nguồn nhưng mapping bị mất trong khi product còn | Chỉ phục hồi qua quy trình recovery có bằng chứng | Không tạo mapping dựa riêng tên/slug/SKU |
| Hai bản ghi nguồn trùng khóa theo collation đích | `duplicate_source_key`; báo cả hai source ID | Không lấy dòng đầu/cuối; không INSERT IGNORE |
| Title/slug/SKU thiếu | Chỉ fallback ổn định đã khai báo; kiểm tra collision sau khi sinh | Không biến giá thiếu thành 0 hoặc bịa identity |
| Khóa quá dài hoặc fallback cũng trùng | Bỏ qua dòng, ghi warning/source ID và tiếp tục batch | Không cắt; chỉ dòng lỗi bị deferred, không dừng products batch |
| Preflight xong nhưng có tiến trình khác chiếm khóa trước INSERT | Unique constraint quyết định; báo conflict và rollback module | Không retry bằng khóa khác ngầm |

Mọi so sánh duplicate dùng collation thực tế của từng cột unique, gồm quy tắc hoa/thường, dấu và khoảng trắng. Bộ set Rust so sánh byte không thay thế kiểm tra này. Phải kiểm tra cả bản ghi nguồn đã map và chưa map để không bỏ sót duplicate nội bộ.

## Điều kiện phục hồi mapping khi đã nhập trước đó

Đây là luồng recovery cần triển khai riêng, không phải hành vi tự động của importer hiện tại:

1. Có bằng chứng nguồn: mapping/audit/backup tin cậy, nhận diện đúng site, WP_ID và snapshot gốc. Trùng mã, tên hoặc cùng WP_ID ở database khác không đủ.
2. Xác minh một ứng viên đích duy nhất, đúng loại và không có claim mâu thuẫn. Code, slug, loại sản phẩm, nội dung và các trường sở hữu phải khớp theo hợp đồng đã version hóa.
3. Xác minh variant thuộc đúng product, SKU/default/giá/tiền tệ và quan hệ meta/content/ảnh/terms; không nhận variant chỉ vì SKU trùng. Không dùng fingerprint legacy core làm bằng chứng cho toàn aggregate.
4. Nếu nguồn là bản sao đổi tên database, đối soát snapshot và provenance của toàn phạm vi cần nối; không dựa vào một product để gộp cả site.
5. Xuất report preflight liệt kê source identity/ID → target ID, bằng chứng, khác biệt và lý do cho từng candidate. Có bất kỳ khác biệt, nhiều candidate hoặc ownership không rõ thì giữ conflict.
6. Chỉ thao tác recovery được xác nhận riêng mới ghi mapping đã xác minh trong transaction và recheck khóa/ownership. Không sửa dữ liệu nguồn hoặc ghi đè dữ liệu đích. Không thay hàng loạt source_system ở các bảng provenance.
7. Chạy lại importer và đối soát số row/link; rerun không tạo thêm product, variant hoặc version content.

Nếu không chứng minh được provenance, tạo bản sao bằng identity namespace theo source ID thay vì auto-merge. Chỉ dừng dòng khi identity bản sao cũng trùng/không hợp lệ; không hạ thành auto-merge.

## Báo cáo collision cần bổ sung vào importer

| Trường báo cáo | Nội dung |
|---|---|
| code | identity_conflict, duplicate_source_key, ambiguous_identity hoặc mapping_conflict |
| source_system / source_id / rule | Identity hiện tại, WP ID, version rule |
| target_table / column | products.product_code, products.slug hoặc product_variants.sku |
| candidate_target_ids | Tất cả target ID khớp từng khóa, không chỉ EXISTS true/false |
| candidate_product_id | Owner của variant SKU trùng |
| mapping_owner | Source identity/entity/ID đã claim candidate nếu có |
| decision / reason | existing, blocked, recoverable_candidate; lý do cụ thể |
| redaction | Không ghi password, token hoặc toàn bộ body/meta nguồn vào log |

Báo đủ tất cả khóa collision và source ID trong preflight. `recoverable_candidate` không phải validation passed và không tự cấp quyền confirm. Preflight không ghi target/mapping; confirm lỗi rollback module; module trước đã commit được giữ.

## Tiêu chí kiểm chứng khi triển khai

- Test riêng code-only, slug-only, default-SKU-only, nhiều khóa cùng target và khác target.
- Test source copy identity khác; mapping thiếu, sai kiểu, target mất và target bị chỉnh sửa.
- Test duplicate theo collation và fallback trùng; nguồn đã map cũng tham gia duplicate check.
- Test recovery có bằng chứng/không đủ bằng chứng; bảo toàn mapping/fingerprint/provenance cũ.
- Test chạy lại không tăng row/link; collision xảy ra sau một INSERT rollback nguyên module.
