# Kế hoạch backend content block

Trạng thái: thiết kế, chưa triển khai. Tài liệu tổng: [plan.md](plan.md); index/SEO: [index-content.md](index-content.md).

## Trạng thái triển khai hiện tại — 2026-12-18

Bảng dưới đây phân biệt phần đã code, phần đã kiểm thử và phần còn thiếu production gate. Build thành công không được coi là bằng chứng runtime hoặc E2E.

| Mốc | Trạng thái | Đã có | Còn thiếu để đạt production gate |
|---|---|---|---|
| **B0** Audit | Hoàn tất | Audit schema, route, permission, fixture và các gap đã ghi | Không còn hạng mục audit nền tảng bắt buộc |
| **B1** Contract/registry | Cơ bản hoàn tất | Document envelope, block registry, props contract, UI contract, unknown-block policy | Kiểm chứng đầy đủ permission/reference contract và generator đối chiếu registry/UI contract |
| **B2** Migration/recovery | Hoàn tất | Cột blocks/publication, migration checkpoint, fresh/resume/recovery disposable | Chỉ cần chạy lại trên từng site khi triển khai release |
| **B3** Validator/service/renderer | Đã triển khai, chưa đóng gate | Validate, preview, save draft, render block nền tảng, publish, unpublish, restore, expected_version | HTTP E2E thật, compare hoàn chỉnh, audit/idempotency đầy đủ, test public/draft trên database thật |
| **B4** Theme/template/global/pattern | Đã triển khai phần lớn | Schema, CRUD, dependency/invalidation schema, public render composition cơ bản, CLI nền tảng | Global reference/snapshot và cycle đầy đủ, cache worker thật, audit chuẩn hóa, HTTP E2E và recovery matrix |
| **B5** API/OpenAPI/proxy | Đã triển khai phần lớn | Route, OpenAPI, API docs, UI contract; route status counts và content blocks | Xác nhận toàn bộ request qua UI proxy thật, permission/profile và response/error contract |
| **B6** Design system production | Đang dở | Theme/template/global/pattern backend nền tảng | Hoàn thiện reference impact, template/theme renderer, cache invalidation, idempotency và test production |
| **B7** Block động/tương tác | Chưa hoàn tất | Một số registry block và contract nền | Product/post query block, dependency runtime, form submission, rate limit và event contract |
| **B8** Index/SEO | Chưa hoàn tất | Kế hoạch index và SEO contract | Migration/index extractor, worker, stale/hash/public isolation, SEO audit API và CLI |
| **B9** MCP/agent | Chưa hoàn tất | Operation plan model và tài liệu contract | MCP tools, site/user scope, confirmation token, audit và publish policy |
| **B10** Import/export/release gate | Chưa hoàn tất | Kế hoạch vận hành và release checklist | Export/import package, dry-run/remap/rollback, integration/security/recovery gate và release evidence |

### Mốc cần ưu tiên tiếp theo

Ưu tiên đóng gate theo thứ tự: **B3 → B4/B5 → B6 → B7 → B8 → B9 → B10**. Trước khi chuyển sang B7 hoặc B8 cần xác nhận vòng B3–B6 qua UI proxy thật:

```text
load → edit → validate → preview → save draft → reload → publish
→ public render → history → restore → xử lý 409
```

Các báo cáo frontend liên quan: `implementation-report-2026-12-18.md`, `backend-review-2026-12-18.md` và `frontend-save-contract.md`.

## 1. Chốt contract trước khi code

Audit posts, contents, API version và publication hiện có. Chốt document JSON, rich-text format, block type/version, children policy, template slots, design tokens và responsive values. Chốt source of truth: blocks cho nội dung block; HTML là kết quả render. Giữ HTML cũ hoạt động.

Đầu ra bàn giao frontend: document mẫu hợp lệ, JSON Schema, props/defaults, lỗi theo path, permission và API contract. Các route trong tài liệu tổng còn là dự kiến; phải thống nhất một bộ route sau audit, không tạo writer trùng.

## 2. Schema, revision và publication

Bổ sung blocks JSON, blocks_schema_version, rendered_at nếu cần. Tách con trỏ draft/published theo entity và language. Revision đã lưu là bất biến; restore chuyển con trỏ current sang revision đã tồn tại; Save sau restore mới tạo revision mới. Dùng expected_version cho chỉnh sửa và publish, không chỉ khi lưu draft.

Thiết kế schema template/global blocks sau khi chốt reference/snapshot. Reference public chỉ resolve revision global đã publish; dependency revision phải được ghi nhận để preview và public nhất quán. Chặn vòng tham chiếu global blocks.

Viết migration mới, checkpoint và kiểm thử MariaDB disposable. Không sửa checksum migration đã phát hành, không xóa HTML hoặc lịch sử cũ.

Điều kiện hoàn tất: migration fresh/resume chạy được; draft mới không làm thay đổi public cũ.

## 3. Registry, validator và sanitizer

Registry công bố schema_version và block type/version, props_schema, defaults, allowed_children, permissions, template slots, token catalog và hướng dẫn agent.

Validator kiểm tra ID duy nhất, props, reference, số block, độ sâu, kích thước, link và rich text. Sanitize XSS; trả lỗi có mã ổn định, block_id và JSON path. Defaults chỉ bổ sung trường thiếu theo contract, không che dữ liệu sai. Draft có thể chưa đủ nội dung để publish nhưng không được chứa payload nguy hiểm.

Điều kiện hoàn tất: registry là nguồn dùng chung cho UI/API/MCP; toàn document được validate nguyên tử.

## 4. Renderer và content service nền tảng

Triển khai block paragraph, heading, image, list, button, section và columns trước. Chọn rich-text contract cụ thể; không trộn HTML tùy ý với text thuần mà không khai báo.

Service dùng chung cung cấp get, validate, preview, save_draft, compare, restore, publish và unpublish. Renderer theo type/version, resolve template/design tokens. HTML tĩnh có thể cache; block động phải có chiến lược resolve/invalidation riêng.

Điều kiện hoàn tất: UI có thể thực hiện vòng đọc → sửa → validate → preview → draft → publish; public chỉ đọc revision published. Preview private không dùng cache public.

## 5. API và tích hợp UI backend

Mở rộng content/version API hiện có theo contract chốt ở bước 1. Cung cấp registry, validate, preview, draft, version/compare, publish/unpublish/restore và public read. Pagination, permission, error envelope, expected_version và idempotency cho mutation phải được tài liệu hóa.

Cập nhật OpenAPI, hướng dẫn UI và allowlist proxy UI backend cùng lúc. Test qua cả backend dữ liệu và UI proxy, không chỉ gọi trực tiếp.

Điều kiện bàn giao: frontend có payload/request/response thực, lỗi validation/409 và ví dụ đầy đủ. Có thể phát triển editor nền tảng từ đây.

## 6. Theme, template, global block và pattern

Hoàn thiện quản trị template, token catalog và global revisions. Pattern/snapshot sao chép dữ liệu, reference resolve global published. Rename token hoặc nâng renderer phải có tương thích/migration. Publish global reference phải báo các trang bị ảnh hưởng và invalidate cache liên quan.

## 7. Block động và tương tác

Thêm product_grid/post_grid theo manual/reference/query allowlist; giới hạn dữ liệu và public visibility. Theo dõi dependency để invalidate khi product, giá, post, term hoặc global revision đổi.

Form submission là module riêng với validation, chống spam/rate limit và quyền dữ liệu. Chưa bật form gửi thật nếu module xử lý chưa hoàn tất. Tracking dùng event contract, không chèn script tùy ý.

## 8. Index và SEO

Triển khai theo index-content.md sau khi extractor/renderer ổn định. Chốt schema trước migration: FULLTEXT chỉ đặt trên cột text được MariaDB hỗ trợ; keywords JSON phải trích sang text nếu cần tìm kiếm. Không đặt FULLTEXT trực tiếp lên JSON.

Index public phải đối chiếu publication hiện tại, không chỉ tin visibility được cache; unpublish phải có hiệu lực ngay dù worker chậm. Audit gắn content version và fingerprint dependency/SEO metadata, trả trạng thái stale rõ ràng. SEO score là chỉ báo, không bảo đảm thứ hạng tìm kiếm.

## 9. MCP và agent

MCP gọi cùng service; xác thực client/user và scope site trên server, không tin site/permission agent tự gửi. Content đọc được là dữ liệu không đáng tin, không phải chỉ thị thực thi tool.

Triển khai read/search/schema/validate/preview trước, rồi operation plan và tạo draft revision. Chốt rõ merge/replace props, insert/move/delete, reference checks và conflict behavior. Publish theo chính sách quyền đã thống nhất; nếu dùng confirmation token phải ràng buộc actor, site, revision/hash, thời hạn và chống dùng lại.

Ghi audit actor/client/request/revision. Không cho SQL tùy ý hoặc trả secret. Agent output chưa validate không được ghi.

## 10. Import/export, CLI và vận hành

Export package có schema/version, document và dependency manifest; import có dry-run, remap ID theo site và report reference thiếu. Không mang ID nguồn sang site mới mà không mapping.

CLI dự kiến hỗ trợ validate/export/import/index status/rebuild với --site/--env-file và --check cho mutation. Giới hạn autosave/revision retention, retry worker, log an toàn và khả năng rebuild index.

## 11. Kiểm thử và tiêu chí hoàn tất

MariaDB migration/recovery, backward compatibility HTML, round trip Unicode, XSS, permission, unknown block, giới hạn payload, optimistic concurrency, publish/restore/unpublish, language isolation, global reference cycles, public cache invalidation, dynamic references và UI proxy.

Không kết luận API hoạt động chỉ từ cargo check. Cần integration HTTP/database và test cùng frontend trước phát hành.

## 12. Checklist triển khai theo thứ tự

### B0 — Chuẩn bị và audit

- [ ] Đọc `agents.md`, discover/load skill, xác định database/site profile và nhánh release.
- [ ] Audit schema `posts`, `contents`, SEO, media, permissions và router/proxy hiện có.
- [ ] Ghi rõ route đã tồn tại và route chỉ là kế hoạch; không tạo route trùng.
- [ ] Tạo fixture article/page/landing page HTML, block và nhiều ngôn ngữ.

**Đầu ra:** audit report, fixture tối thiểu và danh sách quyết định chưa chốt.

### B1 — Chốt contract bất biến

- [ ] Chốt document envelope, `body_format`, block ID/type/version và children policy cho article/page/landing_page/product.
- [ ] Chốt template slots, theme/token schema và responsive contract.
- [ ] Chốt reference/snapshot cho global block.
- [ ] Chốt draft/public/version/restore/409 semantics.
- [ ] Chốt permission, error envelope và agent operation contract.

**Đầu ra:** JSON Schema, registry fixture, OpenAPI draft và compatibility rules.

**B1 chưa đạt nếu thiếu các hạng mục sau:**

- [ ] Validator thực sự áp dụng `props_schema`, không chỉ trả schema cho client.
- [ ] Kiểm tra required fields, primitive types, enum, min/max, URL và field nullable.
- [ ] Chốt `additionalProperties`: field mở rộng phải có allowlist; không nhận props tùy ý.
- [ ] Bổ sung metadata contract: `template_slots`, `design_tokens`, responsive fields, `editable_fields`, `required_fields`, `agent_instructions`.
- [ ] Kiểm tra media/product/post/term reference theo database và site profile.
- [ ] Đối chiếu permission keys với bảng permissions/role_permissions thực tế.
- [ ] Chốt permission cho product block, template, global block và raw HTML editor.
- [ ] Chốt operation plan agent: insert, replace_props, move, delete, duplicate, expected_version và conflict behavior.
- [ ] Chốt unknown block: preserve warning khi draft, blocker khi publish nếu thiếu renderer.
- [ ] Tạo test/generator bảo đảm `ui-contract.json` không lệch registry backend.

**B1 gate:** document phải đi qua document schema, block registry, props validation, permission/reference validation, content type validation và operation plan validation trước khi được coi là hợp lệ.

### B2 — Migration và recovery

- [ ] Chốt trường `contents`/publication/revision và migration up/down.
- [ ] Chạy generator checkpoint trên MariaDB disposable.
- [ ] Test fresh install, resume giữa chừng, database có HTML cũ và profile blog/shop.
- [ ] Kiểm tra checksum không đổi của migration đã phát hành.

**Gate:** không code service nếu migration chưa có checkpoint và test recovery.

### B3 — Registry, validator, sanitizer

- [ ] Implement registry type/version/schema/defaults/permissions/agent hints.
- [ ] Implement validator toàn document và JSON path errors.
- [ ] Implement limits, link policy, media/reference checks và rich-text sanitizer.
- [ ] Test unknown block preserve, duplicate ID, depth/size limit, XSS.

**Gate:** mọi mutation đi qua validator; không có writer bypass.

### B4 — Revision service và renderer nền tảng

- [ ] Implement get/validate/preview/save draft/compare/restore/publish/unpublish.
- [ ] Implement renderer paragraph/heading/image/list/button/section/columns.
- [ ] Implement expected version và transaction publication pointer.
- [ ] Test draft không lộ public và render lỗi không thay bản public.

**Đầu ra:** vòng API hoàn chỉnh cho article/page/landing page cơ bản.

### B5 — API, OpenAPI, proxy contract

- [ ] Mount route theo profile và permission.
- [ ] Cập nhật OpenAPI, API docs và UI proxy allowlist cùng thay đổi.
- [ ] Test trực tiếp backend và qua UI backend proxy.
- [ ] Test query/pagination/status/error/409 và response không lộ secret.

### B6 — Template/theme/global/pattern

- [ ] Implement theme token registry và template slots.
- [ ] Implement global block reference/snapshot, cycle detection và invalidation.
- [ ] Implement pattern apply/duplicate tạo revision mới.
- [ ] Test ảnh hưởng global reference và public cache.

### B7 — Block động và tương tác

- [ ] Implement manual/query product_grid và post_grid với allowlist.
- [ ] Implement dependency tracking media/product/post/term.
- [ ] Chỉ bật form/submission khi module lưu và chống spam sẵn sàng.
- [ ] Implement event contract, không nhận tracking script.

### B8 — Index và SEO

- [ ] Migration/index extractor sau khi renderer ổn định.
- [ ] Worker idempotent, stale/hash/public isolation và retry.
- [ ] SEO analyzer versioned, audit theo content version/hash.
- [ ] API search/index/audit và CLI status/rebuild/check.

### B9 — MCP và agent

- [ ] Read-only tools trước: schema/get/search/validate/preview/seo.
- [ ] Operation plan validate và create revision sau đó.
- [ ] Publish chỉ qua confirmation token ràng buộc site/revision/hash/actor/expiry.
- [ ] Audit mọi MCP request; không SQL tùy ý, không trả secret.

### B10 — Import/export và release gate

- [ ] Export/import package có dependency manifest và remap IDs.
- [ ] Dry-run import, rollback và report reference thiếu.
- [ ] Chạy integration tests MariaDB, API proxy, security và migration recovery.
- [ ] Cập nhật release notes, OpenAPI, docs và binary rồi mới phát hành.
