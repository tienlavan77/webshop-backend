# Báo cáo tiến độ B4 — Design system

Trạng thái: đã bổ sung nhiều phần B4 backend và build pass; chưa tuyên bố production-complete vì disposable DB/HTTP E2E/cache worker đầy đủ chưa chạy đạt.

## Đã thay đổi

- Migration `20261215004700_content_design_system` tạo theme, template, global block, pattern và dependency table; catalog có 59 migration.
- Mount module `design_system` trong router backend.
- Thêm list/create/detail/update cho bốn resource; thêm publish cho theme/template/global block.
- Detail chỉ truy vấn cột tồn tại trên từng bảng.
- Update yêu cầu `expected_version`, giữ nguyên tên/content type, tạo dòng revision mới trong transaction. Revision cũ giữ nguyên; stale update trả 409.
- `site_key` phải bằng tên database hiện tại do server xác định. List/detail/publish lọc theo database hiện tại. Không nhận scope tenant tùy ý từ client.
- Theme nhận token có kiểu: colors (hex), spacing/radius/font_sizes/container_width/breakpoints (pixel nguyên 0–4096). Chưa hỗ trợ CSS hoặc shadow/typography tùy ý.
- Template/global/pattern dùng validator document hiện có; tokens không được dùng để bỏ qua kiểm tra document.
- Publish kiểm tra expected version và chuyển lựa chọn published trong transaction.

## Kiểm chứng

Đang chạy test riêng cho B4 trên MariaDB disposable: create/detail/update cho cả bốn bảng, revision cũ bất biến, stale update và site guard. Kết quả cuối cùng phải được cập nhật sau khi test kết thúc.

Các test content_blocks từ B3 không thay thế test B4 và không chứng minh template/global resolver hoạt động.

## Đã bổ sung trong đợt triển khai này

- Preview admin cho theme/template/global block/pattern.
- Restore thành revision draft mới, archive mềm qua DELETE và unpublish.
- Public render chỉ đọc publication pointer, không đọc draft.
- Publish nhận `Idempotency-Key` và trả kết quả cũ khi key đã xử lý.
- Cycle guard cho `global_block_id` trong document.
- Publish pattern và OpenAPI cho các route mới.
- CLI `content invalidations` và `content process-invalidations`.
- Unit test cho typed theme token và cycle guard; disposable test kiểm tra migration `20261215004800` khi có MariaDB test socket.

## Còn thiếu để đạt B4

- Schema và validator template slots, theme binding.
- Global block reference/snapshot resolver, cycle detection.
- Pattern apply vào draft và sinh ID block mới.
- Dependency persistence, fingerprint, invalidation và public cache.
- Public renderer tích hợp theme/template/global revision.
- Archive/delete policy và pagination theo chuẩn API.
- Permission riêng, audit và idempotency.
- CLI, OpenAPI, contract/frontend examples.
- HTTP integration/auth/proxy, publication concurrency và recovery matrix cho migration mới.
- B3 còn các điểm chưa đạt gate; không coi nền B3 đã hoàn thiện chỉ vì build pass.

Chưa commit/push hoặc chạy migration lên database site đang sử dụng.

## Cập nhật phần mở rộng

Đã bổ sung thêm:

- pattern apply tạo document revision mới, sinh lại block ID bằng UUID;
- kiểm tra `expected_version` khi apply pattern;
- ghi dependency `pattern_apply` vào `content_block_dependencies`;
- endpoint xem dependency global block;
- theme token validation theo nhóm và kiểu dữ liệu;
- OpenAPI inventory cho các route design-system;
- integration fixture disposable cho resource revision và site guard.

Integration fixture ban đầu phát hiện MariaDB trả JSON_OBJECT dưới dạng LONGBLOB; truy vấn đã đổi sang decode bytes JSON. Test runtime đầy đủ vẫn cần chạy lại sau khi migration B4 được nạp trên fixture sạch.

## Ma trận kiểm thử B4 còn thiếu

Các route trả dữ liệu chỉ chứng minh module đã mount và truy vấn được database. Gate B4 phải kiểm tra thêm các hành vi dưới đây trên database disposable, không chạy thử nghiệm phá dữ liệu trên site đang sử dụng.

### 1. Global block reference và snapshot

Tạo global block revision `v1`, tham chiếu từ một content document, publish document, rồi tạo revision `v2`. Khi render lại bản document cũ, kết quả phải vẫn dùng snapshot `v1`; bản mới mới dùng `v2`. Kiểm tra đồng thời `content_block_dependencies` và `content_render_invalidations`.

### 2. Cycle detection

Tạo các vòng A → B → A, A → A và template A → template B → A. Request phải trả `409 Conflict`, không tạo revision mới, không để lại dependency hoặc invalidation dở dang, và transaction phải rollback hoàn toàn.

### 3. Public renderer

Fixture phải có published theme, template, content revision và global block. Public render phải ghép đủ content, template wrapper, theme tokens và global block; không được đọc draft/archived revision. Cần có test fallback hoặc lỗi rõ ràng khi thiếu từng thành phần.

### 4. Cache và invalidation

Render lần đầu phải là cache miss, lần hai là cache hit. Sau khi publish theme/template/global block, phải có invalidation `pending`, cache cũ bị loại bỏ, lần render tiếp theo tạo output mới và worker chuyển invalidation sang `processed`. Chỉ có bảng invalidation mà chưa có cache backend/worker thì chưa đạt phần này.

### 5. Idempotency key

Gửi cùng một mutation hai lần với header `Idempotency-Key`. Lần hai phải trả lại cùng resource/kết quả và không tạo revision hoặc audit trùng. Cùng key nhưng payload khác phải trả `409 Conflict`. Cần kiểm tra riêng từng handler create/update/publish/apply.

### 6. HTTP login thật qua middleware

Test phải tạo database disposable, chạy migration, seed role/user, gọi `/api/auth/login`, lấy bearer token rồi gọi các route B4. Phải assert: không token `401`, thiếu quyền `403`, payload sai `400`, cycle/conflict `409`, mutation hợp lệ ghi đúng database. `tests/design_system_http.rs` hiện vẫn là skeleton `#[ignore]`, nên chưa phải bằng chứng E2E.

### 7. Recovery migration `20261215004800`

Trên database disposable, kiểm tra migration sạch, chạy lặp lại, resume sau gián đoạn, rollback khi lỗi và bảo toàn SQLx history/dữ liệu cũ. Xác nhận `success = 1` trong `_sqlx_migrations` và hai bảng `content_design_audits`, `content_render_invalidations` tồn tại đúng. Không sửa thủ công SQLx history và không chạy recovery test trên production.

## Lệnh kiểm thử

```bash
cargo fmt --check
cargo check --all-targets
cargo test --all-targets --no-fail-fast -- --test-threads=1
cargo test --lib modules::design_system -- --nocapture
cargo test --test design_system_http -- --ignored --nocapture
```

Kết quả phải báo riêng `passed`, `failed` và `ignored`. Cho tới khi HTTP fixture login thật, public composition, cache worker, idempotency handler và recovery matrix có test chạy đạt, B4 vẫn giữ trạng thái chưa đạt production gate.
