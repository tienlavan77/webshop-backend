# Thiết kế nội dung theo block cho article, page và landing page

Trạng thái: B1 registry/contract và B2 schema/recovery đã triển khai; editor, renderer và API block thuộc các bước sau. Tận dụng posts và contents hiện có, không tạo bảng riêng cho mỗi loại block.

## 1. Mô hình tổng thể

- posts quản lý loại nội dung, tiêu đề, slug, tác giả, trạng thái và metadata của article/page/landing page.
- contents quản lý nội dung theo entity, ngôn ngữ và phiên bản.
- Một phiên bản contents chứa toàn bộ document block dưới dạng JSON và HTML được backend render.
- Các loại trang dùng chung định dạng document; khác nhau ở block được phép dùng và template hiển thị.
- Ngôn ngữ không đặt trong từng block; document thuộc language_code của contents.

## 2. Schema contents đề xuất

Giữ body, body_format, version, is_current và các trường hiện có. Bổ sung:

| Trường | Kiểu dự kiến | Trách nhiệm |
|---|---|---|
| blocks | JSON nullable | Document gốc để editor chỉnh sửa |
| blocks_schema_version | INT UNSIGNED nullable | Phiên bản cấu trúc document |
| rendered_at | DATETIME nullable | Thời điểm render HTML thành công |

Quy ước:

- body_format = html: body là nội dung HTML, blocks có thể NULL; nội dung WP đã import vẫn hoạt động.
- body_format = blocks: blocks là nguồn sự thật, body là kết quả render; client không ghi độc lập cả hai nguồn.
- schema_version trong JSON phải khớp blocks_schema_version; backend kiểm tra trước khi ghi.
- content_hash cần bao phủ document chuẩn hóa, ngôn ngữ và định dạng; xác định cách tương thích hash cũ trước implementation.
- word_count, excerpt và reading_time được tính từ nội dung văn bản có nghĩa, không đếm JSON hoặc mã cấu hình.

Chưa thay đổi ý nghĩa is_current. Cần audit cơ chế version hiện có trước khi thêm cơ chế xuất bản: phiên bản draft hiện tại và phiên bản public phải có con trỏ riêng theo entity/ngôn ngữ. Nếu schema chưa có, bổ sung publication record/con trỏ tới contents.id thay vì dùng một cờ cho cả draft và published.

## 3. Contract document

```json
{
  "schema_version": 1,
  "blocks": [
    {
      "id": "hero-01",
      "type": "hero",
      "version": 1,
      "props": {
        "heading": "Dịch vụ in ấn",
        "description": "Thiết kế và in theo yêu cầu",
        "image_id": "258",
        "button": {
          "label": "Liên hệ báo giá",
          "href": "/lien-he"
        }
      }
    },
    {
      "id": "section-01",
      "type": "section",
      "version": 1,
      "props": {
        "background": "muted",
        "spacing": "large"
      },
      "children": [
        {
          "id": "heading-01",
          "type": "heading",
          "version": 1,
          "props": {
            "level": 2,
            "text": "Sản phẩm nổi bật"
          }
        },
        {
          "id": "products-01",
          "type": "product_grid",
          "version": 1,
          "props": {
            "category_id": "12",
            "limit": 8
          }
        }
      ]
    }
  ]
}
```

| Trường | Quy tắc |
|---|---|
| id | Duy nhất trong document, ổn định khi sửa hoặc kéo thả; clone phải tạo ID mới |
| type | Loại block đã đăng ký |
| version | Phiên bản payload của loại block, độc lập phiên bản document |
| props | Dữ liệu/tùy chọn theo schema của block |
| children | Chỉ tồn tại trên block container cho phép lồng |

Thứ tự mảng là thứ tự hiển thị, không cần sort_order. ID database truyền dạng chuỗi. Media tham chiếu media_files.id, không nhúng base64. Props bố cục dùng token/enum có kiểm soát, không nhận CSS tùy ý.

## 4. Block registry

Mỗi block được định nghĩa trong code với type, version, schema props, default props, quy tắc children, renderer và hàm chuyển đổi version cũ.

| Nhóm | Block dự kiến |
|---|---|
| Nội dung | paragraph, heading, image, gallery, list, quote, table, button, divider |
| Bố cục | section, columns, column |
| Nghiệp vụ | hero, product_grid, post_grid, contact_form, FAQ, CTA |

Article ưu tiên block nội dung; page/landing page được dùng thêm bố cục và nghiệp vụ. product_grid chỉ khả dụng khi site hỗ trợ shop. Cần chốt tên type chuẩn trong registry trước khi phát hành contract.

Heading kiểm tra level; columns chỉ nhận column; image kiểm tra media đúng loại. Quy định quyền dùng block theo site profile, loại trang và permission. Frontend đọc registry để dựng form và validator, backend luôn kiểm tra độc lập.

## 5. Block động và render

- product_grid/post_grid lưu query có giới hạn, không chép cả dữ liệu sản phẩm/bài viết vào document.
- Không cho client gửi SQL, tên bảng hoặc biểu thức truy vấn tùy ý.
- HTML body là kết quả render; phải phân biệt phần tĩnh được cache với block động lấy dữ liệu hiện hành.
- Chốt chiến lược render block động trước implementation: render khi request hoặc cache có invalidation khi dữ liệu liên quan đổi. Không công bố HTML động luôn mới nếu chỉ render tại lúc lưu.
- Dữ liệu public phải lọc quyền, trạng thái, lịch xuất bản và visibility; không dùng query admin để render public.
- contact_form chỉ lưu cấu hình form; submission, chống spam và thông báo thuộc module riêng.
- Frontend public có thể dùng HTML backend hoặc renderer JSON theo contract; không duy trì hai renderer có hành vi khác nhau mà không có bộ kiểm thử chung.

## 6. Lưu draft, preview và xuất bản

1. Editor tải phiên bản nội dung cùng version hiện tại.
2. Người dùng sửa document hoặc kéo thả block.
3. Backend kiểm tra schema, quyền, media, link, kích thước và độ sâu.
4. Gửi expected_version; nếu bản hiện tại đã thay đổi thì trả conflict, không ghi đè.
5. Lưu phiên bản draft mới và HTML render trong cùng transaction.
6. Preview dùng quyền quản trị hoặc token giới hạn; không làm draft lộ qua API public.
7. Publish chọn rõ phiên bản, render/kiểm tra lại và cập nhật con trỏ published nguyên tử.
8. Website public chỉ đọc phiên bản đã xuất bản.

Lưu draft không tự đổi public. Khôi phục phiên bản cũ tạo một bản chỉnh sửa mới và giữ lịch sử, không âm thầm ghi đè lịch sử. Unpublish phải gỡ public mà không xóa document.

## 7. API dự kiến

Tận dụng API content/version hiện có của posts; kiểm tra contract thực tế trước khi chốt route mutation, tránh thêm writer song song.

| Chức năng | Hướng thiết kế |
|---|---|
| Registry | GET /api/admin/content-blocks/schema |
| Đọc document | Content API hiện có của post/page, theo language |
| Lưu draft | Content API hiện có, thêm document và expected_version |
| Preview | Endpoint quản trị render document/bản draft được kiểm tra |
| Lịch sử/restore | Version API hiện có |
| Publish/unpublish | Command hiện có, bổ sung chọn phiên bản/ngôn ngữ nếu còn thiếu |
| Public | Chỉ lấy document/HTML của phiên bản published |

Route mới phải có OpenAPI, permission, tài liệu CRUD và UI backend allowlist tương ứng. Chưa coi các route dự kiến là endpoint đã triển khai.

## 8. Nội dung HTML và WordPress cũ

- Giữ body_format html cho dữ liệu cũ, không bắt buộc chuyển tất cả sang block.
- Có thể thêm adapter Gutenberg: parse block comment và chuyển các block đã có mapping vào registry.
- Không coi HTML của Elementor/WPBakery/plugin là Gutenberg hợp lệ.
- Nội dung chưa hỗ trợ giữ HTML hoặc block legacy có quyền hạn chế; không thực thi script/shortcode nguồn tùy ý.
- Chuyển đổi phải có preflight, báo cáo block không hỗ trợ, lưu bản gốc và khả năng rollback.
- Không mất nội dung chưa nhận diện được khi editor mở rồi lưu.

## 9. Validation, lỗi và bảo toàn dữ liệu

| Tình huống | Xử lý |
|---|---|
| Block type/version chưa hỗ trợ | Giữ dữ liệu nguyên trạng trong editor, hiện cảnh báo; không publish khi chưa có renderer/migration hợp lệ |
| Props sai schema | Trả lỗi theo đường dẫn block/field; không lưu một phần document |
| ID block trùng | Từ chối và chỉ rõ vị trí; không tự ghép block |
| Version chỉnh sửa xung đột | 409, cho reload/so sánh thay đổi |
| Media/sản phẩm bị xóa | Fallback được quy định, cảnh báo dependency; không lộ dữ liệu private |
| Document quá lớn/lồng quá sâu | Từ chối trước render, giới hạn request và parser |
| Link nguy hiểm | Chặn javascript/data và giao thức không được phép |
| Rich text nguy hiểm | Sanitize HTML; chặn event handler/script/iframe không được phép |
| Render lỗi | Không publish hoặc thay thế bản public đang hoạt động |
| Upgrade block version | Chuyển đổi có version rõ, tạo revision; giữ bản trước để đối chiếu |

Mặc định không cho JavaScript, HTML/CSS tự do trong block thông thường. Nếu cần raw HTML, thiết kế quyền riêng, sanitizer và giới hạn rõ; không bật mặc định.

## 10. Thứ tự triển khai

1. Audit schema contents và API version/publication thực tế; chốt con trỏ draft/published theo ngôn ngữ.
2. Chốt document schema, tên block, giới hạn và rich-text contract.
3. Migration mới + checkpoint trên MariaDB disposable, không sửa checksum migration đã phát hành.
4. Registry/validator/renderer dùng chung contract.
5. Content API: draft, expected_version, preview, publish/restore.
6. Editor nền tảng: text, heading, image, list, button và container.
7. Landing blocks và block động có cache/invalidation rõ.
8. Adapter chuyển HTML/Gutenberg theo phạm vi hỗ trợ.
9. OpenAPI, tài liệu UI, proxy allowlist và kiểm thử tích hợp.

Kiểm thử: JSON round trip, Unicode, sanitizer/XSS, media private, renderer cũ, limits, optimistic concurrency, draft không lộ public, publish rollback, restore, nhiều ngôn ngữ, unknown block không mất dữ liệu, block động cập nhật đúng và migration giữ HTML cũ.

## 11. Contract dùng chung cho UI và agent

Block không chỉ là payload lưu trong database. Mỗi block phải có một contract machine-readable để UI editor, preview renderer, API validator và agent sử dụng cùng một nguồn. Không để UI tự suy luận field từ một document mẫu.

API registry:

```http
GET /api/admin/content-blocks/schema
```

Response mỗi block nên có:

```json
{
  "type": "hero",
  "version": 1,
  "label": "Hero",
  "description": "Tiêu đề nổi bật kèm ảnh và nút hành động",
  "category": "business",
  "allowed_for": ["article", "page", "landing_page"],
  "supports_children": false,
  "props_schema": {},
  "defaults": {},
  "editable_fields": [],
  "required_fields": [],
  "renderer": "hero",
  "agent_instructions": {
    "purpose": "Dùng ở đầu trang để giới thiệu chủ đề chính",
    "good_for": ["giới thiệu dịch vụ", "trang chiến dịch"],
    "avoid_for": ["bảng dữ liệu", "nội dung dài"]
  }
}
```

`props_schema` dùng JSON Schema hoặc dialect được công bố rõ. Contract phải mô tả enum, min/max, nullable, format, media reference, link policy và giới hạn text. `defaults` là dữ liệu khởi tạo hợp lệ; UI dùng để tạo block mới, agent dùng để bổ sung field thiếu. `editable_fields` giúp UI render form và agent biết field nào được phép thay đổi.

## 12. UI editor dùng lại block

UI nên triển khai editor theo registry, không hard-code một form riêng cho từng trang:

1. Tải registry một lần và cache theo `schema_version`.
2. Hiển thị block palette theo `category`, `allowed_for` và quyền của user.
3. Khi kéo block vào canvas, tạo `id` mới, nạp `defaults`, rồi validate `props`.
4. Render block bằng renderer tương ứng với `type` và `version`.
5. Hiển thị form thuộc tính từ `props_schema`/`editable_fields`.
6. Cho phép kéo thả, nhân bản, xóa, di chuyển và lồng block chỉ khi `supports_children=true`.
7. Gửi cả document với `expected_version`; không gửi từng field rời nếu API không hỗ trợ patch block.
8. Hiển thị lỗi theo đường dẫn như `blocks[2].props.heading` và giữ nguyên dữ liệu chưa hợp lệ trong editor để người dùng sửa.
9. Nếu registry không còn hỗ trợ block cũ, hiển thị read-only/legacy card; không tự xóa block khi mở hoặc lưu.
10. Preview gọi renderer/backend preview có cùng contract với public render; không dùng dữ liệu mock làm kết quả cuối.

UI nên có các component nền tảng tái sử dụng:

```text
BlockCanvas
BlockPalette
BlockTree
BlockInspector
BlockPreview
BlockValidationSummary
MediaPicker
LinkPicker
ProductPicker
PostPicker
```

Renderer nên map theo `type`/`version`, ví dụ `renderers.hero.v1`. Khi nâng version, vẫn giữ renderer cũ cho document chưa migrate. Các block động như `product_grid` dùng picker và filter được backend cho phép, không cho nhập SQL hoặc URL truy vấn tùy ý.

## 13. Contract để agent tạo và sửa nội dung

Agent được phép làm việc trên document thông qua schema, không tự phát minh block hoặc field. Agent cần nhận:

```json
{
  "content_type": "landing_page",
  "language_code": "vi",
  "document_schema_version": 1,
  "available_blocks": [],
  "existing_document": {},
  "site_settings": {},
  "available_media": [],
  "available_products": [],
  "available_terms": [],
  "constraints": {
    "max_blocks": 100,
    "max_depth": 6,
    "public_link_policy": "internal_or_https"
  }
}
```

Agent output phải là một **operation plan** có thể kiểm tra trước khi ghi:

```json
{
  "expected_version": 4,
  "operations": [
    {
      "op": "replace_props",
      "block_id": "hero-01",
      "props": {
        "heading": "Dịch vụ in ấn chuyên nghiệp"
      }
    },
    {
      "op": "insert_after",
      "block_id": "section-01",
      "block": {
        "id": "cta-new",
        "type": "cta",
        "version": 1,
        "props": {}
      }
    }
  ],
  "reasoning_summary": "Làm rõ lợi ích chính và thêm lời kêu gọi hành động"
}
```

Backend phải:

- kiểm tra `expected_version` chống ghi đè;
- kiểm tra block ID có tồn tại, operation có hợp lệ và field có được phép sửa;
- nạp default rồi validate toàn document;
- kiểm tra media/product/term reference;
- tạo preview diff trước khi ghi;
- lưu revision mới, không sửa trực tiếp revision cũ;
- trả document sau khi validate cùng danh sách warning;
- yêu cầu người dùng xác nhận trước publish.

Agent không được tự động:

- đổi `status` sang published;
- xóa block không hiểu;
- đổi slug, tác giả, quyền truy cập hoặc liên kết ngoài phạm vi yêu cầu;
- tạo media/product giả;
- chèn HTML/script/CSS nguy hiểm;
- thay đổi block khác ngoài phạm vi operation;
- ghi khi `expected_version` đã cũ.

## 14. API operation cho UI/agent

Có thể dùng API nội dung hiện có với document đầy đủ; nếu cần chỉnh sửa có mục tiêu, bổ sung contract operation:

```http
POST /api/admin/posts/{id}/content/{language}/draft
POST /api/admin/posts/{id}/content/{language}/validate
POST /api/admin/posts/{id}/content/{language}/preview
POST /api/admin/posts/{id}/content/{language}/publish
```

`draft`, `validate` và `preview` không làm thay đổi public content. `publish` là command riêng, yêu cầu permission và revision cụ thể. Mỗi response nên trả `content_version`, `expected_version`, `validation_errors`, `warnings` và `diff_summary`.

## 15. Versioning và khả năng tái sử dụng

- Document schema version thay đổi khi cấu trúc cây document thay đổi.
- Block version thay đổi khi props/renderer của riêng block thay đổi.
- Migration block phải là hàm xác định, có test input/output và giữ revision cũ.
- UI chỉ lưu block contract được server trả về; agent cũng đọc cùng registry.
- Có thể tạo template document từ các block hợp lệ, nhưng template phải qua cùng validator.
- Tách `template_id` khỏi document thực tế; áp template là thao tác tạo revision mới, không liên kết sống khiến template sửa làm đổi bài đã xuất bản.
- Nội dung agent tạo phải lưu actor, model/agent request ID, operation plan và revision để audit; không lưu secret hoặc prompt chứa thông tin nhạy cảm.

## 16. Luồng chuẩn

```text
UI/agent đọc registry + document hiện tại
→ tạo operation plan
→ backend validate và tạo diff/preview
→ người dùng xem và xác nhận
→ backend lưu revision draft
→ người dùng publish revision cụ thể
→ public renderer đọc revision published
```

Đây là ranh giới an toàn: agent được hỗ trợ tạo và chỉnh sửa nội dung theo block, nhưng quyền xuất bản và các thay đổi ảnh hưởng định danh trang vẫn thuộc command được người dùng xác nhận.

## 17. Phân tích SEO trên document block

Document block là một nguồn nội dung đủ để agent phân tích SEO, nhưng agent cần nhận cả metadata và kết quả render. Không phân tích riêng một block rồi kết luận cho toàn trang.

Input chuẩn cho SEO analyzer:

```json
{
  "post": {
    "id": "42",
    "type": "landing_page",
    "title": "Dịch vụ in ấn",
    "slug": "dich-vu-in-an",
    "status": "draft",
    "language_code": "vi"
  },
  "document": {},
  "rendered_html": "<main>...</main>",
  "seo": {
    "title": null,
    "description": null,
    "canonical_url": null,
    "focus_keyphrase": "in ấn theo yêu cầu"
  },
  "media": [],
  "links": [],
  "terms": [],
  "site": {
    "name": "Webshop",
    "url": "https://example.test",
    "language_code": "vi"
  }
}
```

Analyzer kiểm tra tối thiểu:

- SEO title, meta description, slug và canonical.
- Một heading chính, thứ tự heading và tiêu đề có thể hiện chủ đề.
- Độ dài/nội dung có ý nghĩa, đoạn mở đầu và readability.
- Focus keyphrase và biến thể trong title, heading, body, alt text; không nhồi từ khóa.
- Liên kết nội bộ, liên kết hỏng và anchor text.
- Ảnh thiếu alt text, kích thước/format và media không còn tồn tại.
- Block động như product_grid có thể render public và có nội dung crawl được.
- Canonical, language/hreflang và trạng thái noindex nếu site hỗ trợ.
- Dữ liệu có cấu trúc phù hợp loại article/page/landing page.
- Nội dung trùng lặp hoặc title/description trùng với trang khác nếu công cụ được cấp index nội bộ.

Kết quả phải chỉ ra đường dẫn block/field, mức độ và đề xuất:

```json
{
  "score": 82,
  "analyzed_content_version": 4,
  "issues": [
    {
      "severity": "warning",
      "code": "missing_alt",
      "path": "blocks[1].props.image_id",
      "message": "Ảnh chưa có alt text",
      "suggestion": "Mô tả nội dung ảnh trong một câu ngắn"
    }
  ],
  "analyzed_at": "2026-12-17T08:00:00Z"
}
```

SEO analysis là read-only. Kết quả được lưu ở SEO metadata/audit theo `content_version`; không ghi đè body hoặc blocks. Đề xuất sửa phải trở thành operation plan riêng, qua validate và preview. Không tự publish sau khi score đạt ngưỡng.

## 18. MCP server cho agent

Nếu agent bên ngoài cần gọi trực tiếp Webshop, triển khai MCP server riêng làm gateway tới service layer. MCP không truy cập SQL trực tiếp và không nhận SQL/table name từ agent.

### Tool read-only

```text
content.get
content.list
content_blocks.schema
content.validate
content.preview
seo.analyze
media.search
products.search
terms.search
```

### Tool tạo revision

```text
content.operation_plan_validate
content.create_revision
```

Các tool này chỉ tạo/kiểm tra draft revision, không thay đổi bản public. Input phải có site, entity, language, expected_version và operation plan. Backend kiểm tra ownership, permission, block registry, media/product/term references và giới hạn document.

### Tool publish có xác nhận

```text
content.publish_revision
```

Tool này yêu cầu revision ID cụ thể, expected_version và confirmation token do UI/người dùng cấp. Không cho agent tự suy ra hoặc tự tạo confirmation token. Publish phải ghi audit actor, MCP client, request ID, revision trước/sau và thời điểm.

### Contract MCP

Mỗi tool công bố JSON Schema input/output, giới hạn kích thước, timeout, lỗi có mã ổn định và phạm vi quyền. Response không trả password, token, secret, dữ liệu user không liên quan hoặc prompt nội bộ. Tool search phải giới hạn pagination và filter allowlist.

MCP server nên hỗ trợ `dry_run`/`check_only` cho các operation plan. Kết quả trả `validation_errors`, `warnings`, `diff_summary`, `affected_references` và `next_action`; không trả lời thành công nếu revision chưa được lưu hoặc nếu version đã xung đột.

### Phân quyền

| Tool | Quyền | Ghi dữ liệu |
|---|---|---|
| content.get, schema, search | content.view | Không |
| content.validate, preview, seo.analyze | content.view/seo.view | Không |
| operation_plan_validate | content.update | Không |
| create_revision | content.update | Draft revision |
| publish_revision | content.publish + confirmation | Bản public |

SEO analyzer có thể chạy background worker, nhưng kết quả vẫn gắn với content version. Khi document/SEO metadata/media reference thay đổi, kết quả cũ chuyển thành stale và cần phân tích lại.

## 19. Luồng agent hoàn chỉnh

```text
Agent gọi content.get + content_blocks.schema
→ gọi seo.analyze và nhận issues theo path
→ agent tạo operation plan sửa block/SEO metadata
→ gọi content.operation_plan_validate (dry run)
→ UI hiển thị diff và yêu cầu người dùng xác nhận
→ gọi content.create_revision
→ chạy lại seo.analyze trên revision mới
→ người dùng cấp confirmation token
→ gọi content.publish_revision
```

Agent được phép đề xuất và tạo revision theo quyền được cấp. Agent không được tự xóa block không hiểu, sửa slug/quyền ngoài operation plan, chèn script, tạo media giả, truy cập SQL hoặc tự publish không có confirmation. Mọi thay đổi phải truy vết được về revision, actor và MCP request.

## 20. Template, theme và global blocks

Document chỉ chứa nội dung của article/page/landing_page. Header, footer, navigation, archive, error page và layout lấy từ template/theme để không lặp trong từng bài. Template ban đầu gồm `article`, `page`, `landing_page`, `archive`, `error`; mỗi loại quy định block được phép.

Global blocks gồm `global_header`, `global_footer`, `global_navigation`, `global_banner`, `global_cta`. Chúng có revision và quyền riêng. Khi chèn phải chọn rõ `reference` (trang dùng revision hiện tại) hoặc `snapshot` (sao chép tại thời điểm chèn). Pattern/template preset áp dụng bằng cách tạo revision mới, không liên kết sống với trang đã xuất bản.

## 21. Design tokens, responsive và accessibility

Theme công bố token có version cho màu, font, cỡ chữ, spacing, radius, shadow, container và button variant. Block chỉ nhận token/enum đã đăng ký, không nhận CSS/class/style tùy ý. Giá trị responsive dùng object `desktop/tablet/mobile`, cùng renderer với public.

Registry cần khai báo yêu cầu accessibility: heading hợp lệ, ảnh có alt hoặc decorative, button/link có label, form có label/error, contrast đạt chuẩn và keyboard navigation. Draft có thể lưu warning; publish chặn lỗi blocker theo policy.

## 22. Data binding và block động

Mỗi prop phải khai báo là `static`, `reference` hoặc `query`. `reference` dùng ID media/product/post/term đã kiểm tra. `query` chỉ nhận filter allowlist, ví dụ `product_grid` với `mode`, `category_id`, `limit`, `sort`; không nhận SQL, table name hay URL tùy ý. `mode=manual` dùng danh sách ID đã chọn; `mode=query` tự cập nhật theo dữ liệu catalog.

## 23. Preview, cộng tác và revision

Preview phải dùng renderer, quyền và dữ liệu giống public, hỗ trợ draft/published, desktop/tablet/mobile và public/preview user. Block động có trạng thái `resolved`, `stale` hoặc `unavailable`; lỗi mới không được thay bản public đang hoạt động.

Revision có thể ghi `created_by`, `draft_owner`, `locked_by`, `last_saved_at`, `change_summary`. Autosave phải giới hạn tần suất. Hai người sửa cùng version nhận 409 và phải compare/reload; restore chuyển con trỏ current sang revision đã tồn tại; Save sau restore mới tạo revision mới, không ghi đè lịch sử.

## 24. Quyền, form, cache và tracking

Quyền tách riêng: `content.view`, `content.edit`, `content.publish`, `content.edit_html`, `content.use_product_block`, `content.use_form_block`, `content.manage_templates`, `content.manage_global_blocks`, `content.import`, `content.export`. Backend kiểm tra quyền, UI chỉ hỗ trợ hiển thị.

Block `contact_form`, `newsletter`, `product_filter`, `tabs`, `accordion` cần contract field/validation, nơi lưu submission, CSRF, rate limit, chống spam, trạng thái lỗi và event. Secret webhook/API key không được lưu trong document.

Cache theo loại: static cache theo content version; product_grid invalidate khi product/term/price đổi; post_grid invalidate khi post publish; global reference invalidate khi global revision đổi. CTA/banner/product grid dùng event allowlist gồm `block_id`, `event_name`, `campaign_id`, `position`, `content_version`; agent không chèn tracking script.

## 25. Import/export và policy agent

Hỗ trợ export/import document JSON, duplicate page và save as template/pattern. Import validate toàn bộ trước, không ghi một phần; export loại secret, token, submission và dữ liệu private.

Agent không bịa giá/tồn kho/chứng nhận, không tạo claim pháp lý/y tế chưa duyệt, không sửa ngoài operation plan, không thay link/slug/canonical/language ngoài yêu cầu, không tạo media giả và không tự publish. Mọi revision lưu actor, request ID và audit.

Thứ tự hoàn thiện trước editor:

```text
template/theme → global blocks → design tokens/responsive → accessibility
→ data binding → preview/renderer → revision/collaboration → permissions
→ forms/tracking/cache → import/export → agent policy
```
