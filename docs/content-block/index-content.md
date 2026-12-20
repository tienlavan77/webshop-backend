# Index nội dung cho tìm kiếm và phân tích SEO

Trạng thái: kế hoạch đề xuất, chưa triển khai migration, worker index hoặc MCP tool. Index là dữ liệu dẫn xuất; `posts` và `contents` vẫn là nguồn sự thật.

## 1. Mục tiêu

Index giúp UI và agent tìm nội dung nhanh, lấy context để phân tích SEO, phát hiện link/media lỗi, so sánh nội dung và tìm bản trùng. Không dùng index để thay thế document block, không ghi ngược trực tiếp vào nội dung.

Giai đoạn đầu dùng MariaDB `FULLTEXT` và các trường JSON đã chuẩn hóa. Vector/semantic index là phase sau khi có nhu cầu và dữ liệu đủ lớn.

## 2. Bảng content_search_index

```text
id                  BIGINT UNSIGNED PK AUTO_INCREMENT
entity_type         VARCHAR(40) NOT NULL
relation_id         BIGINT UNSIGNED NOT NULL
content_id          BIGINT UNSIGNED NOT NULL
language_code       VARCHAR(10) NOT NULL
title               VARCHAR(500) NOT NULL DEFAULT ''
slug                VARCHAR(255) NOT NULL DEFAULT ''
excerpt             TEXT NULL
plain_text          LONGTEXT NOT NULL
headings            JSON NULL
keywords            JSON NULL
links               JSON NULL
media_refs          JSON NULL
term_refs           JSON NULL
word_count          INT UNSIGNED NULL
content_hash        CHAR(64) NOT NULL
indexed_version     BIGINT UNSIGNED NOT NULL
visibility          VARCHAR(30) NOT NULL DEFAULT 'draft'
status              VARCHAR(30) NOT NULL DEFAULT 'current'
created_at          TIMESTAMP(6) NOT NULL DEFAULT CURRENT_TIMESTAMP(6)
updated_at          TIMESTAMP(6) NOT NULL DEFAULT CURRENT_TIMESTAMP(6) ON UPDATE CURRENT_TIMESTAMP(6)
```

Ràng buộc đề xuất:

```text
UNIQUE (entity_type, relation_id, language_code, indexed_version)
UNIQUE (content_id, language_code, indexed_version)
INDEX  (entity_type, relation_id, language_code, status)
FULLTEXT (title, excerpt, plain_text, keywords)
```

Nếu một content version có thể được dùng cho nhiều entity, bỏ unique thứ hai và dùng khóa theo `content_id`. Chọn một quy tắc duy nhất trước migration.

`content_id`/`indexed_version` là định danh nguồn để truy ngược; không index nội dung bằng slug hoặc title vì chúng có thể đổi. `content_hash` phát hiện thay đổi và ngăn index lại không cần thiết.

## 3. Dữ liệu được trích xuất

Index worker đọc một revision cụ thể:

- title, slug, excerpt từ `posts`/metadata;
- text có nghĩa từ block `paragraph`, `heading`, `list`, `quote`, table và rich text đã sanitize;
- HTML render sau khi loại tag/markup không có ý nghĩa tìm kiếm;
- heading gồm level, text và block path;
- links gồm URL, loại internal/external, anchor text và block path;
- media refs gồm media ID, URL, alt text, caption và block path;
- term refs gồm taxonomy, term ID và slug;
- keywords chỉ là dữ liệu gợi ý đã chuẩn hóa, không phải sự thật SEO;
- word_count tính trên plain text, không tính JSON, ID hoặc CSS.

Không đưa vào index: password, token, payment data, secret, private user data, nội dung draft vào public index hoặc raw HTML chưa sanitize.

## 4. SEO audit

Index tìm kiếm và kết quả SEO phải tách riêng:

```text
content_seo_audits
- id
- entity_type
- relation_id
- content_id
- language_code
- analyzed_version
- analyzed_hash
- score
- issues JSON
- recommendations JSON
- status: current / stale / failed
- analyzer_version
- analyzed_at
- created_at
- updated_at
```

`analyzed_version` và `analyzed_hash` bắt buộc khớp revision được phân tích. Khi nội dung, SEO metadata, media alt, link hoặc taxonomy thay đổi, audit cũ chuyển `stale`; không hiển thị điểm cũ như kết quả hiện tại.

Ví dụ issue:

```json
{
  "severity": "warning",
  "code": "missing_alt",
  "path": "blocks[1].props.image_id",
  "message": "Ảnh chưa có alt text",
  "suggestion": "Thêm mô tả ngắn cho ảnh"
}
```

## 5. Lifecycle index

```text
content revision được lưu
→ đánh dấu index stale
→ worker đọc content version
→ validate document/block registry
→ sanitize và extract plain text/metadata
→ upsert index theo content_id + version + hash
→ đánh dấu current
→ enqueue SEO audit
→ lưu audit theo version/hash
```

Worker phải idempotent. Nếu hash không đổi thì có thể bỏ qua render/index lại. Nếu render hoặc extract lỗi, giữ index cũ và ghi lỗi; không xóa index đang phục vụ public.

Khi publish:

- public index chỉ trỏ tới revision published;
- draft index nằm trong namespace/quyền admin riêng;
- unpublish gỡ khỏi public search nhưng giữ index để khôi phục;
- restore chuyển con trỏ current sang revision đã tồn tại; Save sau restore mới tạo revision mới rồi chạy lifecycle bình thường.

Index cập nhật bất đồng bộ có thể trễ, nhưng API phải trả trạng thái `index_status` và `indexed_version` để agent biết dữ liệu có stale hay không.

## 6. Tìm kiếm và quyền truy cập

API dự kiến:

```http
GET /api/admin/content-search?q=...&entity_type=...&language_code=...
GET /api/admin/content/{id}/index
GET /api/admin/content/{id}/seo-audit
POST /api/admin/content/{id}/seo-audit
```

- Public search chỉ đọc index `visibility=published`, status `current`.
- Admin/agent có thể đọc draft index nếu có `content.view`; không trả bản draft qua public endpoint.
- Filter `entity_type`, language, status, visibility và pagination phải là allowlist.
- Query không nhận tên bảng, SQL, biểu thức FULLTEXT hoặc sort field tùy ý từ client.
- Response trả `content_id`, `content_version`, `content_hash`, `index_status` và nguồn revision để UI/agent biết context còn mới hay không.

## 7. MCP tools cho agent

```text
content.search
content.get_index
content.get_document_context
seo.analyze
seo.get_latest_audit
```

Tool phải truyền site, entity, language và permission context. `content.search` chỉ trả trường cần cho phân tích, không trả dữ liệu nhạy cảm. `seo.analyze` nhận revision cụ thể hoặc `expected_version`, trả issues theo block path và ghi audit versioned.

Agent dùng index để phân tích và đề xuất, không ghi trực tiếp vào index. Sửa nội dung đi qua operation plan → validate → tạo revision; publish cần confirmation token của người dùng.

## 8. Reindex và kiểm tra nhất quán

CLI dự kiến:

```bash
webshop content-index status --site print
webshop content-index rebuild --site print --check
webshop content-index rebuild --site print
webshop content-index audit --site print --content 42
```

`--check` chỉ đếm và báo stale/missing/hash mismatch, không ghi. Rebuild theo batch có checkpoint; lỗi một document được báo riêng, không xóa index hiện tại của document khác. Lỗi schema/connection dừng trước khi mutation.

Job bảo trì cần báo cáo:

```text
indexed
skipped_unchanged
stale
failed
public_current
seo_current
```

Định kỳ đối chiếu số revision published với số index public. Có thể reindex một content hoặc language mà không cần rebuild toàn bộ.

## 9. Xử lý lỗi

| Lỗi | Xử lý |
|---|---|
| Block chưa biết | Giữ raw/legacy marker, cảnh báo; không tự xóa text |
| Render lỗi | Giữ public index cũ, audit failed cho revision mới |
| Media không tồn tại | Giữ media ref, issue `missing_media`; không làm mất plain text |
| Link không hợp lệ | Ghi issue theo path; không tự sửa URL |
| Content version đã xóa | Mark index orphaned và báo cáo, không phục vụ public |
| Hash không khớp | Reindex lại revision chính xác; không trộn dữ liệu hai version |
| Draft lộ public | Dừng public query bằng visibility/status predicate và kiểm tra quyền |
| Analyzer timeout | Audit failed/stale, có retry giới hạn; không báo SEO current |
| Dữ liệu private | Loại khỏi index hoặc từ chối indexing trước khi ghi |

## 10. Thứ tự triển khai

1. Chốt unique key, visibility/status và phạm vi public/draft.
2. Tạo migration `content_search_index` và `content_seo_audits`, checkpoint trên MariaDB disposable.
3. Viết extractor block/HTML, sanitizer và hash canonical.
4. Worker idempotent, queue/checkpoint và status API.
5. Admin/public search API với permission.
6. SEO analyzer versioned và audit API.
7. CLI status/rebuild/audit.
8. MCP read-only tools; sau đó nối operation plan agent.
9. UI search/SEO panel và tài liệu OpenAPI/allowlist proxy.

Kiểm thử MariaDB thật: draft/public isolation, nhiều ngôn ngữ, Unicode, FULLTEXT, hash unchanged, failed render giữ index cũ, reindex idempotent, concurrency khi publish/restore, permission agent, media/link reference, XSS sanitizer, pagination và rollback khi migration/worker lỗi.
