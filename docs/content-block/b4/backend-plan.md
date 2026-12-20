# B4 Backend Plan — Theme, Template, Global Block và Pattern

Ngày cập nhật: 2026-12-19.

## 1. Mục tiêu và trạng thái

B4 ghép nội dung đã publish với theme, template, global block và pattern theo từng site. Backend phải giữ tách biệt draft/public, version bất biến, không cross-site reference và không render nhầm revision.

Nền hiện có gồm migration/schema B4, CRUD cơ bản, public composition cơ bản, dependency/invalidation schema và CLI nền tảng. Production gate còn thiếu cache worker thật, global reference/snapshot đầy đủ, cycle detection, audit/idempotency chuẩn hóa và HTTP E2E.

## 2. Contract dữ liệu

- **Theme**: `site_key`, `name`, `version`, `tokens`, `status`, actor và timestamps. Token chỉ nhận color, typography, spacing, radius, shadow, breakpoint, container width; không nhận CSS/JS tùy ý.
- **Template**: `site_key`, `content_type`, `name`, `version`, `document`, `theme_id`, `status`; document định nghĩa slot, allowed block, required slot và fallback.
- **Global block**: document/version/status và mode `reference` hoặc `snapshot`. Reference giữ global ID/version; snapshot lưu bản sao với ID mới và source metadata.
- **Pattern**: `site_key`, `content_type`, document/version/status. Apply luôn clone ID toàn cây và không sửa pattern nguồn.

## 3. B4.1 — Migration và recovery

1. Kiểm tra migration `20261215004700` và `20261215004800` trên đúng database site.
2. Không sửa SQLx history hoặc checksum đã phát hành.
3. Test fresh, resume sau từng checkpoint, existing B2 data, duplicate key và rollback transaction.
4. Kiểm tra unique theo site/entity/version và foreign key publication/dependency.

Gate: migration sạch và resume không tạo bảng/index/row trùng.

## 4. B4.2 — Theme service

- Validate token key/type/range/enum và renderer compatibility.
- Create/update/list/detail/publish/unpublish dùng transaction và `expected_version`.
- Publish theme hợp lệ theo site scope.
- Ghi audit và invalidation cho template/content phụ thuộc theme.

## 5. B4.3 — Template service

- Validate content type, slot, allowed block, required slot, depth và theme binding.
- Chặn theme khác site hoặc theme chưa publish khi publish template.
- Preview template không đổi public pointer.
- Publish/update ghi dependency tới theme và invalidation content liên quan.

## 6. B4.4 — Global reference/snapshot

- Reference chỉ resolve revision global đã publish.
- Snapshot độc lập sau khi apply; chỉnh global không đổi snapshot.
- Resolver giới hạn depth/node count và khóa theo site/id/version.
- Cycle detection dùng visited set theo global ID/version; cycle hoặc missing revision trả lỗi rõ ràng.
- Dependency lưu global revision tới content/template render.

## 7. B4.5 — Pattern apply

- Validate pattern trước apply.
- Kiểm tra content type và slot.
- Clone ID mới cho mọi block con.
- Apply trong transaction; lỗi một block rollback toàn bộ.
- Apply không tự publish; Save content mới tạo revision.

## 8. B4.6 — Renderer, fingerprint và cache

Render public theo thứ tự:

```text
published content → published template → published theme → global reference/snapshot → HTML
```

Cache key gồm site, entity, relation, language, content/template/theme version và dependency fingerprint. Mutation dependency phải ghi `content_render_invalidations`. Worker chỉ đánh dấu `processed` sau khi render/cache write thành công; lỗi giữ `stale` và retry có giới hạn.

## 9. B4.7 — API/OpenAPI

Các route phải có trong OpenAPI và UI proxy allowlist:

```text
/api/admin/content/themes
/api/admin/content/templates
/api/admin/global/blocks
/api/admin/content/patterns
/api/content/render/{entity_type}/{id}
```

Mutation contract gồm `expected_version`, `Idempotency-Key`, document/token tương ứng và `change_note`. Response có id/version/status/site scope và dependency summary khi cần.

## 10. B4.8 — Permission và audit

Đối chiếu permissions cho view/manage/publish/apply của theme, template, global block và pattern. Audit lưu actor, site, request ID, action, entity/version, result và fingerprint; không log token/password hoặc payload nhạy cảm.

## 11. B4.9 — Test bắt buộc

- Unit: token, slot, clone ID, reference/snapshot, cycle, depth, missing/stale version.
- MariaDB: fresh/resume, site isolation, rollback, publication pointer.
- HTTP thật: login, bearer token, 401/403/400/409, CRUD/publish/preview/apply.
- Public composition: draft không lộ, unpublish có hiệu lực, đúng version.
- Cache: dependency update tạo invalidation; worker success/failure/retry.
- Idempotency: retry cùng key không tạo revision/operation trùng.

## 12. B4.10 — CLI và gate

```text
webshop content dependencies --site <site> --entity-type <type> --relation-id <id>
webshop content rebuild-invalidations --site <site> --limit <n> --check
webshop content pattern apply --site <site> --id <pattern> --entity-type <type> --relation-id <id> --check
```

CLI phải dùng đúng site/env, không bypass validator/permission và hỗ trợ `--check` cho mutation.

## 13. Definition of done

B4 chỉ đạt khi migration/recovery, resolver reference/snapshot/cycle, renderer composition, cache worker, dependency invalidation, audit/idempotency, OpenAPI, CLI và HTTP E2E đều có bằng chứng pass. Build thành công một mình không đóng gate.
