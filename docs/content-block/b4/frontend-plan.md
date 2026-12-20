# B4 Frontend Plan — Theme, Template, Global Block và Pattern

Ngày cập nhật: 2026-12-19.

## 1. Mục tiêu

Frontend cung cấp UI quản lý theme, template, global block, pattern và tích hợp chúng vào article/page/landing page/product editor. UI luôn phân biệt draft, current và public; không tự publish sau Save, Apply hoặc Restore.

## 2. F4.0 — Chuẩn bị contract

1. Đọc OpenAPI, `ui-contract.json` và B4 backend plan.
2. Tạo API client cho list/detail/create/update/preview/publish/unpublish/apply/dependencies.
3. Chuẩn hóa lỗi `401/403/404/409/422/5xx`, request ID và trạng thái loading/empty/stale/unavailable.
4. Cache registry/theme metadata theo contract version; invalidate khi ETag/schema đổi.

## 3. F4.1 — Theme manager

- Danh sách theme theo status/version.
- Tạo draft theme.
- Token editor theo color, typography, spacing, radius, shadow, breakpoint.
- Validation inline, không cho nhập CSS/JS tùy ý.
- Preview desktop/tablet/mobile.
- Diff version và publish/unpublish có xác nhận.

Save chỉ cập nhật draft. Publish hiển thị template/content bị ảnh hưởng nếu backend trả dependency summary.

## 4. F4.2 — Template manager

- Chọn content type và theme binding.
- Hiển thị slot tree, required/optional slot, allowed block và fallback.
- Kéo block vào slot chỉ khi registry cho phép.
- Preview với content fixture thật và trạng thái missing slot.
- Update dùng `expected_version`; `409` mở compare/reload, không ghi đè.
- Publish template không tự publish content.

## 5. F4.3 — Global block manager

- List/detail/history của global block.
- Editor reference/snapshot rõ ràng bằng badge và source revision.
- Hiển thị content/template bị ảnh hưởng trước publish.
- Chặn cycle theo lỗi backend và hiển thị path vòng lặp.
- Snapshot hiển thị bản copy độc lập; reference hiển thị theo revision public.

## 6. F4.4 — Pattern library

- List/filter pattern theo content type/status.
- Create/edit/preview/publish pattern.
- Preview diff trước Apply.
- Apply clone block ID mới; UI không giữ ID của pattern.
- Apply lỗi phải khôi phục document local và không báo thành công.
- Apply không tự publish; Save content mới tạo revision.

## 7. F4.5 — Public composition preview

Luồng preview:

```text
content draft/current → validate → template draft/published → theme → global reference/snapshot → preview
```

UI phải ghi rõ preview là draft hay public. Public render chỉ gọi endpoint public sau khi content/template/theme/global đã publish. Không render draft bằng cache public.

## 8. F4.6 — Dependency và invalidation UI

- Hiển thị dependency summary và affected pages.
- Badge `fresh/stale/processing/failed` cho invalidation.
- Nút rebuild/invalidate chỉ hiện với quyền phù hợp.
- Poll worker có backoff; không tự báo processed khi backend chưa xác nhận.
- Khi theme/template/global đổi, cảnh báo nội dung có thể thay đổi.

## 9. F4.7 — State và optimistic concurrency

Mỗi màn hình có state `loading`, `dirty`, `saving`, `saved`, `conflict`, `error`, `published`, `stale`.

Sau mutation thành công, cập nhật từ response ngay:

- Save: cập nhật version/document/history.
- Restore: chọn revision hiện có, cập nhật editor; không thêm revision mới.
- Delete: xóa item khỏi history nếu backend cho phép.
- Publish: cập nhật status/publication indicator.

`Idempotency-Key` giữ ổn định trong một lần retry, đổi key khi người dùng tạo thao tác mới.

## 10. F4.8 — Accessibility và responsive

- Keyboard navigation cho slot tree, token controls và pattern picker.
- Focus giữ nguyên sau preview/save/validation.
- Dialog publish/apply có focus trap và thông báo rõ.
- Preview desktop/tablet/mobile dùng cùng document, chỉ đổi viewport/theme tokens.

## 11. F4.9 — Test qua UI proxy

- Theme create/update/publish/unpublish.
- Template bind theme, slot validation, publish conflict.
- Global reference/snapshot, cycle error, affected dependency list.
- Pattern apply clone ID và Save tạo revision.
- Draft không lộ public; public render đúng composition.
- Invalidation fresh → stale → processing → processed/failed.
- Retry idempotency không nhân đôi.
- Role không quyền nhận 403; mất session nhận 401.

## 12. Thứ tự giao diện

```text
API client/contract
→ Theme manager
→ Template manager
→ Global block manager
→ Pattern library/apply
→ Composition preview
→ Dependency/invalidation panel
→ E2E proxy/release gate
```

## 13. Definition of done

Frontend B4 đạt khi coder UI có thể tạo/sửa/preview/publish theme, template, global block, pattern; apply pattern/reference/snapshot vào editor; xem affected dependencies; xử lý conflict/error; và xác nhận public composition qua proxy với database thật.
