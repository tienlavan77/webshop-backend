# Kế hoạch frontend content block

Trạng thái: thiết kế, chưa triển khai. Dùng [backend-plan.md](backend-plan.md) làm hợp đồng tích hợp; [plan.md](plan.md) là tài liệu tổng.

## 1. Contract và khung editor

Nhận document/schema mẫu từ backend bước 1. Chốt rich-text editor, template slots, tokens/responsive và cách dùng renderer. Có thể dựng editor state bằng fixture đúng contract trong lúc backend hoàn thiện; fixture không thay thế kiểm thử API thật.

Phân lớp API client, document state, command/undo stack, registry controls và preview. Không tự tạo field ngoài schema. Dùng cơ chế session của UI backend; không chuyển token bí mật vào document hoặc browser storage.

## 2. API client và registry

Tạo client registry/content/validate/preview/draft/versions/publish theo OpenAPI đã chốt. Cache registry theo version/ETag, không chỉ version document. Xử lý lỗi theo block_id/path, permission, 409, unavailable và schema không hỗ trợ.

UI backend phải allowlist đủ method/path và giữ query/status an toàn. Kiểm tra request thực tế qua proxy.

Điều kiện hoàn tất: tải được registry và document thật; draft/public cùng language được phân biệt rõ.

## 3. Editor state và thao tác cơ bản

Tạo BlockCanvas, BlockTree, BlockPalette, BlockInspector, BlockValidationSummary. Command hỗ trợ insert/edit/move/nest/duplicate/delete/undo/redo.

Block ID giữ ổn định khi sửa/move, clone cấp ID mới cho toàn cây con. Kiểm tra children policy và chống di chuyển node vào chính cây con của nó. Không yêu cầu supports_children để sửa/xóa block lá; chỉ kiểm tra policy này khi lồng con.

Unknown block hiển thị read-only và được giữ nguyên. UI không tự bỏ props chưa hiểu khi round trip.

## 4. Field controls và block nền tảng

Triển khai paragraph, heading, image, list, button, section, columns theo registry backend. Tạo control text/rich text/select/number/token/responsive và MediaPicker/LinkPicker.

Không giả định JSON Schema tự đủ để chọn mọi widget: dùng UI hints do registry công bố. Validate client giúp phản hồi nhanh; backend vẫn quyết định tính hợp lệ. Draft chưa đủ nội dung có thể hiển thị placeholder; không tạo media/product giả để vượt validation.

## 5. Preview và vòng lưu đầu tiên

Kết nối backend bước 4–5: đọc → sửa → validate → preview → save draft. Preview dùng renderer/backend và dữ liệu thật; cách ly HTML bằng cơ chế phù hợp, không chạy script tùy ý.

Gửi expected_version, hiển thị dirty/saving/saved/error và cảnh báo rời trang chưa lưu. Autosave debounce, tuần tự hóa request để response cũ không ghi đè state mới. Sau save cập nhật version từ server.

409 hiển thị compare/reload, giữ bản local; không retry ghi đè tự động.

## 6. Publish, lịch sử và cộng tác

Tách rõ revision đang sửa với revision public. Hiển thị version history, diff theo block_id và preview revision cụ thể. Publish chọn revision đã lưu, kiểm tra warning/blocker và quyền; restore chọn revision đã tồn tại làm current, cập nhật editor ngay từ response và không tự publish; Save sau restore mới tạo revision mới.

Unpublish cần thông báo ảnh hưởng. Soft lock/presence chỉ hỗ trợ UX, expected_version vẫn là cơ chế chống ghi đè. Thống nhất chính sách autosave/retention với backend trước khi thêm cộng tác thời gian thực.

Điều kiện hoàn tất MVP: sửa article/page/landing page cơ bản, lưu draft, preview, publish, restore; reload không mất block hoặc nội dung.

## 7. Template, theme, responsive và global block

Tích hợp backend bước 6. Template picker và token controls giữ layout nhất quán. Preview desktop/tablet/mobile, keyboard thao tác được.

Global block hiện rõ reference hay snapshot, revision và phạm vi ảnh hưởng. Chỉnh sửa reference toàn site là flow riêng theo quyền; không làm người dùng tưởng chỉ sửa trang đang mở. Pattern/template áp dụng tạo revision mới với diff.

## 8. Block nghiệp vụ và tương tác

Sau backend bước 7, thêm ProductPicker/PostPicker/TermPicker, product_grid/post_grid manual/query. Hiển thị dependency missing/stale/unavailable.

Form editor chỉ bật submit thật khi API submission có sẵn. Tabs/accordion phải hỗ trợ keyboard/focus. CTA/tracking dùng event contract, không đưa tracking script vào block.

## 9. SEO panel và agent

Sau backend index/SEO, hiển thị issues theo block_id, score, analyzed_version/hash và stale status. Click issue chọn block/field liên quan. Phân biệt nhận xét tự động với lỗi validation bắt buộc.

Agent trả operation plan; UI hiển thị before/after, scope và warning. Accept/reject từng operation phải tạo lại plan hợp lệ trên version hiện tại, xử lý dependency giữa operations; không đơn giản xóa một operation rồi chạy phần còn lại.

Validate/preview trước tạo draft revision. Publish theo flow quyền/xác nhận đã thống nhất. Không tự áp dụng chỉ vì SEO score tăng.

## 10. Import/export và phục hồi

Export/import document package theo backend contract, hiển thị remap media/product/term thiếu. Import dry-run trước lưu, không ghi nửa document. Duplicate page cấp ID block mới và xử lý reference/global mode rõ ràng.

Local recovery nếu có phải tách site/user/entity/language, có thời hạn và không lưu secret; logout xử lý dữ liệu nhạy cảm. Local recovery không thay thế server revision.

## 11. Kiểm thử

Registry/props, round trip unknown fields, drag/drop lồng, clone IDs, undo/redo, accessibility, responsive, autosave races, 409, draft/public separation, preview/public tương thích, global reference impact, import/export và agent partial acceptance.

Kiểm thử end-to-end qua UI backend proxy với database thực. Kiểm tra trạng thái loading/empty/saving/failed/stale/unavailable, không chỉ happy path.

## 12. Các mốc phối hợp

| Mốc | Backend bàn giao | Frontend thực hiện |
|---|---|---|
| A | Schema/registry contract và fixtures | Editor state, palette, controls |
| B | Revision, validate, preview và content API | Tích hợp save/preview/version |
| C | Publication và permissions | Publish/restore, MVP end-to-end |
| D | Template/theme/global APIs | Layout, tokens và reusable blocks |
| E | Query/form dependencies | Block động và tương tác |
| F | Index/SEO/MCP | SEO panel, agent diff và review |

Không cần đợi MCP/SEO hoàn tất mới phát hành editor MVP. Contract template/token phải chốt từ đầu dù giao diện quản trị nâng cao thực hiện sau.

## 13. Checklist triển khai theo thứ tự

### F0 — Chuẩn bị

- [ ] Đọc backend contract, registry fixture, OpenAPI và `agents.md`.
- [ ] Xác định route UI proxy, session/cookie, site profile và permission hiện hành.
- [ ] Chuẩn bị fixture article/page/landing page/product, unknown block, lỗi validation và 409.

**Đầu ra:** API client boundary, state model và fixture catalog.

**Frontend chỉ được coi là sẵn sàng B1 khi:**

- [ ] Inspector dựng form từ `props_schema`, `required_fields`, enum, min/max và nullable.
- [ ] UI không tạo field ngoài allowlist `additionalProperties` của registry.
- [ ] UI hiển thị `template_slots`, `design_tokens`, responsive fields và `editable_fields`.
- [ ] Product/article/page/landing_page palette lọc đúng theo `allowed_for`.
- [ ] Permission block được lọc theo contract nhưng vẫn để backend authorization quyết định.
- [ ] Unknown block hiển thị read-only/warning và không bị mất khi serialize.
- [ ] Operation plan hỗ trợ insert, replace_props, move, delete, duplicate và expected_version.
- [ ] UI hiển thị conflict 409 và không tự ghi đè operation plan cũ.
- [ ] Contract fixture được kiểm tra không lệch registry backend.

### F1 — API client và registry cache

- [ ] Implement client schema/document/validate/preview/draft/versions/publish.
- [ ] Cache registry theo schema version/ETag; invalidate khi backend contract đổi.
- [ ] Chuẩn hóa error path, 401/403/404/409/422/5xx và stale state.
- [ ] Test request qua UI backend proxy, không chỉ gọi cổng Webshop trực tiếp.

### F2 — Editor state và canvas

- [ ] Implement immutable document state, command stack và undo/redo.
- [ ] Implement BlockCanvas/Tree/Palette/Inspector/ValidationSummary.
- [ ] Insert/move/nest/duplicate/delete giữ ID và children policy.
- [ ] Unknown block read-only, giữ nguyên props chưa hiểu.

**Gate:** round trip document không mất block/field.

### F3 — Controls và block nền tảng

- [ ] Implement paragraph/heading/image/list/button/section/columns.
- [ ] Implement text/rich-text/select/number/token/responsive/media/link controls.
- [ ] Dựng form từ schema + UI hints; client validation chỉ hỗ trợ phản hồi nhanh.
- [ ] Test alt text, link policy, media picker và lỗi theo JSON path.

### F4 — Preview, draft và conflict

- [ ] Kết nối validate/preview backend với data thật.
- [ ] Hiển thị dirty/saving/saved/error và autosave debounce tuần tự.
- [ ] Gửi expected_version, xử lý 409 bằng compare/reload, không ghi đè tự động.
- [ ] Không chạy script/HTML nguy hiểm trong preview.

**Gate:** editor sửa → preview → draft qua proxy thành công.

### F5 — Revision, publish và restore

- [ ] Hiển thị history/diff theo block ID/props.
- [ ] Publish revision cụ thể với quyền và xác nhận.
- [ ] Restore chọn revision đã tồn tại làm current và cập nhật editor/history ngay; Save sau restore mới tạo revision mới; unpublish có cảnh báo.
- [ ] Tách draft/public; autosave không publish.

### F6 — Template/theme/global/pattern

- [ ] Template picker và slots theo content type.
- [ ] Token inspector và responsive desktop/tablet/mobile.
- [ ] Global block reference/snapshot hiển thị phạm vi ảnh hưởng.
- [ ] Pattern/template apply có preview và diff trước khi tạo revision.

### F7 — Block động và tương tác

- [ ] ProductPicker/PostPicker/TermPicker và manual/query mode.
- [ ] Hiển thị dependency missing/stale/unavailable.
- [ ] Chỉ bật form khi submission API đã sẵn sàng.
- [ ] Tabs/accordion/CTA hỗ trợ keyboard và event allowlist.

### F8 — SEO và index

- [ ] Hiển thị index status/version/hash và stale state.
- [ ] SEO panel theo issue path, score, warning/blocker và recommendation.
- [ ] Click issue mở đúng block/field; không coi score là validation publish.
- [ ] Re-analyze sau revision; không hiển thị audit của version cũ như hiện tại.

### F9 — Agent operation plan

- [ ] Nhận operation plan, hiển thị before/after, scope và dependency.
- [ ] Cho accept/reject từng operation nhưng validate lại toàn plan sau mỗi thay đổi.
- [ ] Tạo draft revision sau xác nhận; publish là flow riêng.
- [ ] Hiển thị actor/request ID và lỗi version conflict.

### F10 — Import/export, accessibility và release gate

- [ ] Import dry-run, dependency remap và lỗi theo path.
- [ ] Export loại secret/private data; duplicate cấp ID mới.
- [ ] Test keyboard/focus/labels/alt/contrast, responsive và loading/error/stale.
- [ ] Test end-to-end qua UI proxy với database thật, rồi cập nhật UI release.

## 14. Definition of done theo mốc

| Mốc | Điều kiện đạt |
|---|---|
| Editor MVP | F0–F5: sửa, validate, preview, draft, publish, restore cho block nền tảng |
| Layout release | F6: template, tokens, responsive, global/pattern |
| Commerce/content release | F7: dynamic/reference blocks và dependency states |
| SEO/agent release | F8–F9: index, SEO audit, operation plan có review |
| Production release | F10: import/export, accessibility, proxy E2E, regression và rollback |
