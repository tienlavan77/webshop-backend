# Lộ trình triển khai backend Content Block tiếp theo

Ngày cập nhật: 2026-12-18

## Trạng thái hiện tại

Backend đã có nền content block B1–B3, migration và module design system B4, các route CRUD cơ bản cho theme, template, global block và pattern, OpenAPI inventory, CLI list/status/validate và audit/invalidation schema.

B4 chưa đạt production gate. Bước tiếp theo là hoàn tất B4 trước khi chuyển sang B5–B10.

## 1. Hoàn tất B4 revision/content service

Triển khai và kiểm thử đầy đủ:

- get;
- validate;
- preview;
- save draft;
- compare;
- restore;
- publish/unpublish;
- kiểm tra `expected_version`;
- bảo đảm draft không lộ ra public;
- renderer cho paragraph, heading, image, list, button, section và columns.

## 2. Hoàn thiện design system B4

- Template slots và theme binding.
- Global block reference/snapshot.
- Cycle detection đầy đủ.
- Dependency persistence và fingerprint.
- Cache invalidation thực thi.
- Public renderer ghép content, template, theme và global block.
- Pattern apply tạo revision và block ID mới.
- Archive/delete/restore/pagination.
- Permission riêng cho B4.
- Audit đầy đủ.
- Idempotency key cho create/update/publish/apply.
- CLI publish/apply/dependency/invalidation.
- HTTP E2E test login thật qua middleware.
- Recovery test riêng cho migration `20261215004800`.

## 3. B5 — API, OpenAPI và UI proxy

- Đồng bộ toàn bộ route với `src/server/openapi.json`.
- Kiểm tra pagination, filter, status và các lỗi `400/401/403/404/409/422/500`.
- Test trực tiếp backend và qua UI backend proxy.
- Xác nhận response không lộ dữ liệu nhạy cảm.

## 4. B7 — Block động và tương tác

- Implement `product_grid` và `post_grid`.
- Dependency tới product, post, term và media.
- Allowlist query.
- Event contract.
- Chỉ bật form submission khi module lưu dữ liệu và chống spam đã sẵn sàng.

## 5. B8 — Index và SEO

- Index theo content revision và hash.
- Worker idempotent, retry và stale detection.
- SEO analyzer theo version.
- API và CLI `status`, `rebuild`, `check`.
- Giữ public isolation giữa các site và revision.

## 6. B9 — MCP và agent

- Read-only tools: schema, get, search, validate, preview và SEO.
- Agent operation plan.
- Chỉ tạo revision sau khi người dùng xác nhận.
- Publish bằng confirmation token ràng buộc site, revision, hash, actor và thời hạn.
- Audit đầy đủ mọi MCP request.
- Không cho phép SQL tùy ý và không trả secret.

## 7. B10 — Import/export và release gate

- Export/import package.
- Dependency manifest và remap ID.
- Dry-run import, rollback và báo reference bị thiếu.
- Integration test MariaDB.
- HTTP/API proxy test.
- Security test.
- Migration recovery test.
- Cập nhật release notes, OpenAPI, tài liệu và binary trước khi phát hành.

## Thứ tự thực hiện

```text
B4 hoàn chỉnh
  → B5 API/OpenAPI/proxy
  → B7 block động
  → B8 index/SEO
  → B9 MCP/agent
  → B10 import/export/release gate
```

Không chuyển sang B7 hoặc B8 khi B4 chưa có public renderer, global reference/snapshot, cycle detection, cache invalidation, idempotency và HTTP integration test đạt.

## Tiêu chí chuyển sang UI production

Backend phải cung cấp contract ổn định cho:

- revision và expected version;
- validate và preview;
- save draft và restore;
- publish/unpublish;
- template/theme/global block/pattern;
- dependency và invalidation;
- permission, audit và lỗi `409`.

UI có thể dựng canvas, tree, palette, inspector và validation bằng contract/fixture trước; nhưng các luồng save, preview, publish và public render chỉ được đánh dấu production sau khi B4 backend hoàn tất.
