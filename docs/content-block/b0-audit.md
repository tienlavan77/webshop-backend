# B0 audit — content block

Ngày audit: 2026-12-17
Trạng thái: hoàn tất audit, chưa triển khai code content block.

## Phạm vi và bằng chứng

Audit dựa trên migration, CMS/SEO/media/router source hiện tại và các route đã mount. Search/đọc Rust dùng ForgeRust MCP theo \`agents.md\`; migration/docs đọc qua FileService. Chưa ghi dữ liệu database và chưa xác nhận frontend editor runtime.

## Kết quả chính

### 1. Posts

Migration \`20261215001600_create_posts\` đã có bảng \`posts\`:

- \`content_type\`, \`author_id\`, \`parent_id\`, \`title\`, \`slug\`
- \`featured_image_id\`, \`status\`, \`visibility\`, \`published_at\`
- \`deleted_at\`, \`source_system\`, \`source_id\`
- unique slug/source mapping và FK author/parent/featured image.

Không có content type riêng cho landing page trong schema; cần chốt giá trị allowlist trước B1. Handler hiện phân biệt post/page, trong khi public post chấp nhận post/article.

### 2. Contents và version

Migration \`20261215001700_create_contents\` tạo nội dung HTML với \`body\`, \`body_format\`, hash, word count và reading time. Migration \`20261215002100_version_contents\` bổ sung version, \`is_current\`, current marker, created_by và change_note; version hiện là bất biến theo từng entity/language.

Hiện chưa có:

- \`blocks\` JSON;
- \`blocks_schema_version\`;
- \`rendered_at\`;
- publication pointer tách draft khỏi published;
- document-level block validator/registry;
- preview/render block service.

CMS service hiện sanitize HTML bằng ammonia, tính metrics từ HTML, append version và dùng \`expected_version\`. Đây là nền tảng có thể mở rộng cho blocks nhưng không được thay HTML writer trực tiếp trước khi chốt contract.

### 3. CMS routes hiện có

Đã mount:

\`\`\`text
GET/POST   /api/admin/posts
GET/PATCH/DELETE /api/admin/posts/{id}
POST       /api/admin/posts/{id}/restore
POST       /api/admin/posts/{id}/publish
POST       /api/admin/posts/{id}/unpublish
GET/PUT    /api/admin/posts/{id}/content/{language}
GET        /api/admin/posts/{id}/content/{language}/versions
GET        /api/admin/posts/{id}/content/{language}/versions/{version}
POST       /api/admin/posts/{id}/content/{language}/versions/{version}/restore
GET        /api/posts, /api/posts/{id}, /api/pages, /api/pages/{id}
\`\`\`

Content writer hiện nhận excerpt/body/change_note, chưa nhận document blocks. Publish là transition trên post; chưa chọn publication revision riêng. Handler route dùng permission theo content type, nhưng danh sách permission cần đối chiếu seed/DB trước B1 để bảo đảm key thực sự tồn tại và được cấp đúng.

### 4. SEO

Migration \`20261215003800_create_content_seo\` đã có SEO metadata cho post/product/term theo entity/language. Có API admin/public SEO, sanitize/allowlist fields và source metadata được giữ trong database nhưng không trả ra projection.

Chưa có bảng SEO audit versioned theo content revision, score/issues/recommendations hoặc trạng thái stale. Không nên đưa SEO audit vào \`content_seo\` hiện tại vì đó là metadata vận hành/source mapping; B8 cần bảng/audit contract riêng.

### 5. Media

Media module đã có route list/detail và kiểm tra media active/deleted; posts có FK featured image. Block image/gallery có thể tham chiếu \`media_files.id\`, nhưng chưa có block reference validator hoặc alt-text contract theo block.

### 6. Router/profile

CMS, media, SEO, settings và migration routes được mount chung; catalog/orders/attributes/coupon được mount riêng cho profile shop. Content block article/page có thể dùng blog và shop; block nghiệp vụ product chỉ được mở theo profile shop.

UI proxy allowlist là boundary riêng trong repository frontend; mọi route mới phải được bổ sung ở đó và test qua proxy, nếu không UI sẽ trả 404 dù backend đã mount.

### 7. Permissions

CMS handler gọi permission theo article/page; service permission kiểm tra role/permission trong database và admin role là superuser. B0 chưa xác nhận đầy đủ permission keys trong database cho block-specific actions như publish, edit_html, use_product_block, manage_templates/global_blocks. Đây là việc bắt buộc của B1.

### 8. Tests và khoảng trống

Đã có test migration/import/API tổng thể, nhưng B0 chưa tìm thấy bộ integration riêng chứng minh toàn bộ vòng content API block: schema → validate → preview → draft → publish → restore qua MariaDB và UI proxy. Cần tạo fixture/test contract ở B1, không coi \`cargo check\` là bằng chứng runtime.

## Quyết định cần chốt ở B1

1. Allowlist content types: \`article\`, \`page\`, \`landing_page\`, \`product\`; tương thích dữ liệu cũ \`post\`.
2. Rich text: text/HTML sanitized trong props hay chỉ paragraph block; không trộn hai contract.
3. Blocks lưu trong cùng \`contents\` hay bảng revision/document riêng; giữ body HTML để backward compatibility.
4. Draft/public pointer: schema hiện tại chỉ có current version, chưa đủ publication revision riêng.
5. Template/theme/global block reference hay snapshot.
6. Permission keys và blocker accessibility khi publish.
7. Renderer block động và cache/invalidation.
8. UI proxy route inventory và OpenAPI source of truth.

## B0 gate

B0 đạt ở mức audit tĩnh: schema và production routes đã được đọc, gaps đã ghi, fixture/test và quyết định B1 đã liệt kê. Chưa được chuyển sang code migration/registry cho đến khi B1 chốt các contract trên.
