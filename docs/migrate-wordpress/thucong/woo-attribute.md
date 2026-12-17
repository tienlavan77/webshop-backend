# Kế hoạch gộp attribute cha–con và chuyển dữ liệu WooCommerce

Cập nhật: 14/12/2026. Thiết kế đã chốt: gộp `product_attributes` và `product_attribute_values` thành **một bảng `product_attributes`**. Tài liệu này thay thế thiết kế hai bảng trước đây. Chỉ cập nhật kế hoạch và bảng ánh xạ; chưa đổi schema, manifest đang chạy, importer hoặc dữ liệu.

## 1. Mô hình đích

```text
product_attributes
  id=10, parent_id=NULL, name=Kích thước, slug=kich-thuoc
    └─ id=11, parent_id=10, name=6 x 24 (cm), slug=6cm-x-24cm
```

- `parent_id IS NULL`: attribute cha.
- `parent_id IS NOT NULL`: value con; parent phải là một attribute cha.
- Chỉ hai cấp; không cho value có con, tự trỏ hoặc tạo cycle.
- Không có `code`, `node_type`, `sort_by` hoặc các cột `source_*` trong bảng mới.
- Mapping nguồn vẫn nằm trong `migration_entity_maps`.
- Giữ ba bảng liên kết sản phẩm/giá trị/biến thể hiện có; chỉ đổi FK value sang bảng hợp nhất.
- `pa_kich-thuoc` là taxonomy nguồn để nối attribute và terms; không phải tên hiển thị hoặc một node con.

## 2. Schema dự kiến — đủ 13 cột

| Cột | Kiểu dự kiến | Quy tắc |
|---|---|---|
| id | BIGINT UNSIGNED PK AUTO_INCREMENT | ID Webshop |
| parent_id | BIGINT UNSIGNED NULL | Self FK, ON DELETE RESTRICT |
| name | VARCHAR(200) NOT NULL | Cha: attribute_label; con: terms.name |
| slug | VARCHAR(200) NOT NULL | Cha: attribute_name; con: terms.slug |
| description | LONGTEXT NULL | Mô tả, NULL khi không có |
| input_type | VARCHAR(20) NULL | Cha: select/type hỗ trợ; con NULL |
| sort_order | INT NOT NULL DEFAULT 0 | Thứ tự node, không phải quy tắc sắp xếp |
| is_public | BOOLEAN NOT NULL DEFAULT FALSE | Cha: attribute_public; con false |
| is_variation | BOOLEAN NOT NULL DEFAULT FALSE | Giá trị mặc định cấp định nghĩa, không thay assignment của từng product |
| status | VARCHAR(30) NOT NULL DEFAULT 'active' | active/inactive |
| scope_product_id | BIGINT UNSIGNED NULL | Cha global NULL; cha local trỏ products.id |
| created_at | TIMESTAMP(6) NOT NULL | Giữ lịch sử khi nâng cấp |
| updated_at | TIMESTAMP(6) NOT NULL | Không đổi chỉ vì rerun |

**Số cột chính xác: 13**, gồm các trường trong bảng trên. Không thêm cột nghiệp vụ ngoài danh sách đã chốt. Generated columns kỹ thuật phục vụ unique được tránh bằng index biểu thức hoặc cơ chế tương đương đã kiểm chứng theo MariaDB đích; nếu cần bổ sung generated column thì phải trình bày riêng trước khi thay schema.

Con lưu `scope_product_id=NULL`, phạm vi hiệu lực lấy từ cha để tránh hai nơi lưu lệch nhau. Khi gắn value vào sản phẩm phải kiểm tra scope của cha.

### 2.1 Unique và integrity

- Cha global: slug duy nhất giữa các node root global.
- Cha local: `(scope_product_id, slug)` duy nhất giữa root của cùng product; hai product có thể có cùng local slug.
- Con: `(parent_id, slug)` duy nhất; cùng slug ở hai attribute khác nhau được phép.
- Không dùng riêng `UNIQUE(parent_id, slug)` để bảo vệ root: MariaDB cho phép nhiều NULL trong unique.
- Implementation phải kiểm chứng phương án index root global/local trên phiên bản MariaDB hỗ trợ. Nếu dùng bảng staging/cột generated kỹ thuật trong migration thì mô tả rõ và đối chiếu schema contract; không mặc định unique NULL giải quyết được root.
- CHECK cho boolean, status và `parent_id <> id` khi DB cho phép; điều kiện parent là root/cùng scope được kiểm tra trong service và importer cùng transaction, có khóa row.
- Không cho xóa cha/value đang được assignment/selection tham chiếu; dùng inactive nếu muốn ngừng cho chọn mới.

### 2.2 Ý nghĩa is_variation

Không lấy flag `is_variation` của một product rồi ghi lên attribute global dùng chung. Giá trị ở node cha chỉ là mặc định cho giao diện tạo assignment, nguồn WP không có default toàn cục nên dùng false. Giá trị nghiệp vụ thực tế vẫn nằm ở `product_attribute_assignments.is_variation` theo `_product_attributes` của từng product. Con dùng false; một node inactive không làm mất selection đã tồn tại.

## 3. Bảng ánh xạ đầy đủ

| Cột đích | Attribute cha global | Value con global | Local attribute/value |
|---|---|---|---|
| id | Tự sinh/mapping cũ | Tự sinh và lưu old-value→new-node map | Tự sinh |
| parent_id | NULL | Resolve definition theo taxonomy pa_<attribute_name> | Cha NULL; con resolve cha local |
| name | attribute_label | terms.name | Cha: name trong _product_attributes; con: phần tử value |
| slug | attribute_name, không thêm pa_ | terms.slug | Cha: key local nguồn; con: slug kỹ thuật ổn định nếu nguồn không có slug |
| description | NULL, không suy từ label | term_taxonomy.description | NULL nếu không có nguồn |
| input_type | attribute_type qua allowlist | NULL | Cha select; con NULL |
| sort_order | 0 nếu nguồn không có thứ tự definition | termmeta.order, thiếu 0 | Cha 0; con theo thứ tự list nguồn |
| is_public | attribute_public | false | false |
| is_variation | false, không có default toàn cục WP | false | false; flag trên product ghi assignment |
| status | active | active | active |
| scope_product_id | NULL | NULL, kế thừa scope cha | Cha resolve product; con NULL |
| created_at | Giữ đích cũ hoặc DB default cho row mới | Giữ old value.created_at khi gộp | Giữ đích cũ hoặc DB default |
| updated_at | Giữ đích cũ hoặc DB default cho row mới | Giữ old value.updated_at khi gộp | Không đổi khi rerun |

`attribute_orderby` là chế độ sắp xếp (`name`, `name_num`, `menu_order`, `id`), **không chuyển trực tiếp thành INT sort_order**. Bảng mới bỏ sort_by nên phải thống kê và giữ bằng chứng trong audit nâng cấp; nếu consumer cần chế độ này thì cần quyết định riêng trước cutover. Không âm thầm bỏ dữ liệu rồi tuyên bố tương đương đầy đủ.

Slug nguồn khác tên hiển thị. Resolver variation tìm theo **taxonomy cha + slug nguồn của con + mapping**; nếu slug đích được đổi vì collision, vẫn dùng mapping/source identity để tìm đúng node, không so slug nguồn với slug copy rồi tạo thêm value.

## 4. Quy trình bốn bước

### Bước 1 — Đọc contract và kiểm tra schema

Contract dự kiến `mapping-wp/tables/product_attributes.toml` có hai nhánh root/value và bao phủ 13 cột. Bỏ contract bảng `product_attribute_values` khỏi registry hoạt động chỉ khi cutover schema hoàn tất. Cập nhật contracts của ba bảng liên kết và checksum mapping cùng release.

Nguồn: woocommerce_attribute_taxonomies, terms, term_taxonomy, termmeta, posts, postmeta, term_relationships theo prefix cấu hình. Lookup WooCommerce chỉ đối soát. Không chạy SQL/PHP tùy ý từ TOML.

Kiểm tra source/target schema, kiểu, collation, unique, FK và khả năng exact/any trước khi ghi; thiếu schema dừng toàn module, không coi là nguồn rỗng.

### Bước 2 — Đọc snapshot và verify nguồn

1. Đọc definitions global từ woocommerce_attribute_taxonomies.
2. Đọc terms JOIN term_taxonomy `pa_*`; tìm definition theo `pa_` + attribute_name, không nhầm term_id với term_taxonomy_id.
3. Kiểm tra term tồn tại, taxonomy có definition và parent nguồn; taxonomy attribute không phải cây category.
4. Đọc local attribute/value từ _product_attributes của product riêng; không gộp theo name global.
5. Đọc declared assignments/allowed values/default của product từ _product_attributes, relationships, _default_attributes.
6. Đọc selections của variation từ attribute_pa_* / legacy attribute_*; verify parent product nguồn và mapping.
7. Lựa chọn variation chỉ dùng value con đã tồn tại trong danh mục nguồn; không tạo definition/value từ chuỗi variation.
8. Nếu value thuộc taxonomy nhưng product thiếu allowed relationship: báo inconsistent/pending riêng selection; không tự mở allowed list.
9. Canonical/legacy đồng nghĩa được gộp; khác nhau báo conflict; stale key không thuộc khai báo parent được excluded có fingerprint.
10. Missing/rỗng selection chỉ là any khi assignment variation hợp lệ, allowed set hợp lệ và schema biểu diễn được any.

### Bước 3 — Đối chiếu Webshop

- Tra source identity trước unique; root/value phải đúng vai trò và parent.
- Cùng source fingerprint và mapped target còn nguyên → existing.
- Trùng slug chưa map → không merge; dùng candidate ổn định theo source identity nếu policy copy được phép, ghi destination fingerprint riêng.
- Mapping mất hoặc source/target đã đổi → recovery/conflict riêng record; không nhận theo tên, không bỏ kiểm tra slug/parent/fingerprint để qua lỗi.
- Một mapped target phải được đối chiếu **theo chính ID mapping**, không SELECT EXISTS bất cứ row nào có fields giống nhau.
- Root slug/value slug copy phải được xác minh bằng destination fingerprint; không sửa target trong preflight, kể cả UPDATE rồi rollback.
- Value đã có không đồng nghĩa mọi product được phép dùng value đó: allowed assignments là bước riêng.

### Bước 4 — Ghi từng bản ghi và từng quan hệ

```text
Lượt 1: product_attributes root global/local + mappings
Lượt 2: product_attributes value children + mappings
Lượt 3: product_attribute_assignments
Lượt 4: product_attribute_value_assignments + default
Lượt 5: product_variant_attribute_values exact/any
```

Mỗi node ghi cùng mapping trong một transaction; mỗi assignment/selection có transaction riêng. Lỗi phần tử rollback phần tử, report rồi tiếp tục phần tử độc lập. Cha deferred làm con pending_dependency, không tạo cha giả. Lock/race retry tối đa 2 lần sau rollback; commit không rõ kết quả đối soát mapping trước retry.

Preflight chỉ đọc, có planned IDs trong bộ nhớ bằng Option, không dùng số 0/ID WP làm ID đích. Planned không phải lỗi; dependency thật chưa có hoặc dữ liệu invalid mới làm incomplete. Complete chỉ xét phạm vi đã kiểm tra đầy đủ.

## 5. Chuyển ba bảng liên kết sang bảng hợp nhất

Giữ nguyên tên/cột nghiệp vụ của bảng liên kết để giảm thay đổi consumer:

| Bảng/cột | Target mới |
|---|---|
| product_attribute_assignments.attribute_id | product_attributes.id của root |
| product_attribute_value_assignments.attribute_value_id | product_attributes.id của child |
| product_variant_attribute_values.attribute_id | product_attributes.id của root |
| product_variant_attribute_values.attribute_value_id | product_attributes.id của child, NULL khi any |

Invariant bắt buộc:

```text
selected_child.parent_id = selected_attribute.id
assignment.attribute_id = selected_attribute.id
assignment.product_id = variant.product_id
root.scope_product_id IS NULL OR root.scope_product_id = product.id
selection exact → child NOT NULL và có trong allowed values
selection any   → child NULL, có variation assignment và allowed set hợp lệ
```

FK đảm bảo row tồn tại nhưng chưa đủ kiểm tra root/child. Với compound FK child-parent, phải thiết kế cặp `(parent_id,id)` ở bảng hợp nhất và tham chiếu `(attribute_id,attribute_value_id)`; SQL cụ thể kiểm thử cùng self FK/CHECK trên MariaDB trước release. Giữ kiểm tra cross-table ở service/importer cho allowed values và product ownership.

## 6. Kế hoạch nâng cấp dữ liệu Webshop đang có

Migration giai đoạn A đã được tạo tại:

```text
migrations/20261215004300_merge_product_attribute_nodes.up.sql
migrations/20261215004300_merge_product_attribute_nodes.down.sql
```

Migration này thêm cấu trúc cha–con, tạo ledger `product_attribute_node_migration`, copy value cũ thành child node và remap hai bảng liên kết. Nó cố ý giữ bảng `product_attribute_values` trong compatibility window; cleanup chỉ chạy sau khi code/service/API đã chuyển sang bảng hợp nhất.

Không DROP/CREATE lại bảng và không sửa checksum migration đã áp dụng. Đây là nâng cấp schema đích, khác với import từ WP.

### 6.1 Audit và backup

- Liệt kê migrations thật, số cha/con, các FK, assignments, selections exact/any, code/slug copy và mapping từng nguồn.
- Backup năm bảng và migration_entity_maps cùng snapshot; ghi schema/version/checksum để phục hồi được.
- Kiểm tra orphan, sai attribute/value owner, scope sai, duplicate theo collation; report toàn bộ trước khi thay schema.
- Dừng writes catalog trong cửa sổ cutover; MariaDB DDL có implicit commit, không hứa rollback toàn nâng cấp bằng một transaction.

### 6.2 Mở rộng và lập mapping chuyển ID

1. Tạo migration mới thêm parent_id, slug, description, sort_order, is_variation; điều chỉnh input_type nullable; chưa xóa code/sort_by hoặc bảng values.
2. Giữ nguyên ID của attribute cha cũ. Root slug ban đầu từ code; code kỹ thuật local cần bảo toàn identity, không tự đổi về name nếu chưa có bằng chứng nguồn.
3. Lập durable migration ledger `old_value_id → new_attribute_node_id`, có run/checksum và unique old ID. Không dùng trực tiếp old value ID vì có thể trùng ID cha.
4. Copy từng old value thành child mới: parent_id=old attribute_id; giữ name, slug, description, sort_order, status, timestamps; scope con NULL.
5. Trạng thái/ledger từng bước phải cho phép resume sau DDL/copy lỗi mà không tạo child thứ hai. Không xác định new IDs bằng số thứ tự/offset tạm tính.

Ledger là hạ tầng nâng cấp có vòng đời rõ; không thêm source_* vào bảng nghiệp vụ. Không dùng temporary table biến mất khi restart làm bằng chứng duy nhất.

### 6.3 Đổi liên kết và mapping

6. Validate ledger đầy đủ, mọi child trỏ root; giữ bản sao rollback của old FK/value IDs.
7. Gỡ FK value cũ theo migration được kiểm chứng; remap hai cột attribute_value_id qua ledger; giữ NULL của any. ID attribute cha giữ nguyên.
8. Thêm FK mới tới product_attributes, compound child ownership khi phù hợp; kiểm tra default/allowed/selection invariants.
9. Chỉ đổi `migration_entity_maps.target_entity_type='product_attribute_values'` sang `product_attributes` và target_entity_id qua ledger. Giữ source_system/source_entity_type/source_entity_id và source_fingerprint gốc.
10. Mapping composite allowed/selection hiện dùng ID đại diện phải được kiểm kê: không remap nhầm target_entity_id của assignment/variant thành child. Đối soát theo target type và identity thật.
11. Thêm destination-contract version/hash riêng cho schema mới; không giả lập fingerprint cũ bằng cách bỏ field hoặc chấp nhận bất kỳ hash khác nhau.

### 6.4 Cutover và cleanup

12. Deploy importer/service/API/contracts mới cùng maintenance window; binary cũ phải từ chối schema mới thay vì ghi nhầm.
13. Chạy reconciliation và preflight zero writes, test rerun/import mới trước mở writes.
14. Sau cutover đủ bằng chứng, migration cleanup riêng mới bỏ bảng product_attribute_values, code và sort_by; giữ audit/ledger để phục hồi theo thời hạn đã định.
15. Manifest hoạt động lúc này mới bỏ bảng values và khai báo 13 cột product_attributes; cập nhật schema checkpoints/profile/release preflight và docs. Không sửa manifest runtime ngay trong bước lập kế hoạch này.

### 6.5 Phục hồi khi lỗi

- Trước remap: giữ bảng cũ và ledger, resume copy idempotent.
- Giữa remap/FK: giữ maintenance, đối soát checkpoint; không mở service với schema nửa cũ/nửa mới.
- Rollback trước có writes mới: dùng ledger/bản sao FK để đảo ID hoặc restore backup đầy đủ và binary tương ứng.
- Nếu đã có writes mới sau cutover: không chạy down.sql mù; cần reverse mapping cho node mới hoặc forward repair, giữ toàn bộ dữ liệu mới. Cleanup destructive chỉ thực hiện khi backup/recovery đã xác minh.

## 7. Lỗi dự kiến và quyết định

| Tình huống | Xử lý |
|---|---|
| Definition global không tồn tại | Orphan value; không tạo root giả |
| Term thiếu/mất taxonomy | Deferred child; node độc lập tiếp tục |
| Cha/con trùng ID cũ | Ledger cấp ID mới cho con, không dùng offset |
| Root slug trùng cùng scope | Copy deterministic nếu policy cho phép; không merge |
| Child slug trùng cùng parent | Existing khi mapping khớp; nếu chưa map áp dụng copy deterministic có destination hash |
| Name rỗng/quá 200 | Default ổn định + warning; giữ bằng chứng nguồn, không truncate |
| Parent là child hoặc self/cycle | Reject cạnh/node, không làm thành cây ba cấp |
| Local/global cùng tên | Scope/identity riêng |
| Field/schema/type plugin chưa hỗ trợ | Deferred record hoặc schema prerequisite; không đoán type |
| Order thiếu | 0 + warning; attribute_orderby không phải số |
| Product/variant chưa map | Pending assignment/selection |
| Variation value ngoài allowed list | Pending/conflict selection, không tạo value hoặc thêm allowed |
| Legacy/canonical khác nhau | Conflict selection, không ưu tiên mù |
| Target bị sửa/slug copy không có evidence | Conflict, giữ target |
| Any nhưng schema/value không phù hợp | Deferred selection; không tạo empty child |
| Migration/DDL dở dang | Dừng catalog writes, resume theo checkpoint |
| Lỗi record khi import | Rollback record, tiếp tục record khác |
| Mất kết nối/commit bất định | Report partial, reconcile trước retry |

## 8. Báo cáo và kiểm chứng

Report vẫn tách `definitions` và `values` dù cùng bảng: root/child checked, planned, inserted, existing, copied, defaulted, deferred; assignments/allowed/defaults/selections exact-any; issues có source ID, parent, product/variant, rule và quyết định.

`complete=false` khi có pending/deferred/conflict trong phạm vi; warning default/copy hợp lệ không tự làm fail. Orphan excluded và cảnh báo tương thích phải có trạng thái riêng, không đánh đồng mọi warning với failure.

Kiểm thử bắt buộc trên MariaDB disposable:

1. Root global/local unique với NULL thực tế; child cùng slug khác cha; chỉ hai cấp.
2. Mapping cha label/name và con terms.name/slug; taxonomy/term ID khác nhau.
3. Merge khi old value ID trùng root ID; giữ timestamp, defaults và any.
4. Remap FK/ledger/mapping đầy đủ, không đổi source identity/fingerprint; selection vẫn trỏ đúng value.
5. Rerun/resume sau mỗi phase nâng cấp không tăng child; fault injection copy/remap/mapping/FK.
6. Target modified, copy slug, ambiguous legacy; luôn check đúng mapped ID.
7. Source snapshot, source-first orphan verification; variation không tạo value/allowed entry.
8. Per-record failures tiếp tục; partial counters phản ánh commit thật.
9. Preflight không INSERT/UPDATE/DELETE, kể cả trong transaction rollback.
10. Service/API đọc cha+con, filter/pagination, assignment và variant checks thống nhất sau gộp.
11. Backup/restore và binary/schema compatibility qua release preflight.

## 9. Trình tự triển khai sau khi duyệt

1. Audit schema/consumer và viết migrations mở rộng/ledger/cutover/cleanup riêng.
2. Cập nhật hợp đồng root/child và resolver theo mapping typed.
3. Sửa service/API cùng importer cho self-reference và các FK liên kết.
4. Triển khai quy trình bốn bước, record isolation và báo cáo.
5. Chạy tests và rehearsal upgrade/restore database tạm.
6. Build CLI/release sau kiểm chứng; không chạy import thật trong bước viết kế hoạch.

CLI hiện xác nhận qua `webshop wp --module attributes`; positional `webshop wp attributes` chỉ được công bố khi help/parser có hỗ trợ. Schema/importer đang chạy vẫn là hai bảng cho tới khi thực hiện cutover nêu trên.
