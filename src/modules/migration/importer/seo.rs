//! Snapshot Rank Math/Yoast SEO into one typed row per entity with exact source audits.
//! Gom SEO Rank Math/Yoast vào một dòng mỗi entity, snapshot và audit nguồn chính xác.
use super::{
    super::{
        report::MigrationReport,
        source::WordPressSource,
        transformer::php_serialized::{self, Value as Php},
    },
    common,
};
use serde::Serialize;
use serde_json::{Value, json};
use sqlx::{Acquire, MySqlConnection, MySqlPool, Row};
use std::collections::{BTreeMap, BTreeSet};
type Meta = BTreeMap<String, Option<String>>;

/// Additional counters distinguish metadata rows, entity counts and excluded source types.
/// Counter tách số metadata, số entity và loại nguồn ngoài phạm vi.
#[derive(Debug, Default, Clone, Serialize)]
pub struct SeoReport {
    pub metadata_checked: u64,
    pub pending: u64,
    pub posts: u64,
    pub products: u64,
    pub terms: u64,
    pub unsupported_keys: BTreeMap<String, u64>,
    #[serde(skip_serializing)]
    pub exclusions: Vec<String>,
    pub excluded_by_reason: BTreeMap<String, u64>,
    pub exclusion_examples: Vec<String>,
    pub warnings: Vec<String>,
}
#[derive(Debug)]
struct Input {
    kind: String,
    id: u64,
    meta: Meta,
    image_exists: BTreeSet<u64>,
}
#[derive(Default)]
struct Snapshot {
    inputs: Vec<Input>,
    report: SeoReport,
    key_counts: BTreeMap<(String, String), u64>,
}

/// Parse bounded JSON or PHP arrays without executing serialized objects/references.
/// Đọc JSON/mảng PHP có giới hạn, không thực thi object/reference.
fn structured(raw: &str) -> Result<Value, String> {
    if raw.len() > 1_048_576 {
        return Err("SEO structured value exceeds 1 MiB".into());
    }
    if raw.starts_with("a:") {
        php_json(php_serialized::parse(raw)?)
    } else {
        serde_json::from_str(raw).map_err(|_| "invalid SEO JSON/serialized array".into())
    }
}
/// Preserve PHP keys and recursive array structure without executing source values.
/// Giữ key PHP và cấu trúc mảng lồng nhau, không thực thi dữ liệu nguồn.
fn php_json(value: Php) -> Result<Value, String> {
    php_json_ref(&value)
}
/// Convert recursively; sequential integer keys retain JSON array semantics at every depth.
/// Chuyển đệ quy; key số tuần tự giữ nghĩa JSON array ở mọi cấp.
fn php_json_ref(value: &Php) -> Result<Value, String> {
    match value {
        Php::Text(v) => Ok(json!(v)),
        Php::Bool(v) => Ok(json!(v)),
        Php::Array(map) => {
            if (0..map.len()).all(|i| map.contains_key(&i.to_string())) {
                Ok(Value::Array(
                    (0..map.len())
                        .map(|i| php_json_ref(&map[&i.to_string()]))
                        .collect::<Result<_, _>>()?,
                ))
            } else {
                let mut out = serde_json::Map::new();
                for (key, v) in map {
                    out.insert(key.clone(), php_json_ref(v)?);
                }
                Ok(Value::Object(out))
            }
        }
    }
}
/// Validate absolute HTTP(S) URLs without credentials; never rewrite source hosts.
/// Kiểm tra URL HTTP(S) tuyệt đối, không credentials; không tự đổi host nguồn.
fn url(raw: &str) -> Result<String, String> {
    if raw.len() > 8192 {
        return Err("SEO URL too long".into());
    }
    let parsed = url::Url::parse(raw).map_err(|_| "invalid SEO URL")?;
    if !["http", "https"].contains(&parsed.scheme())
        || parsed.host_str().is_none()
        || !parsed.username().is_empty()
        || parsed.password().is_some()
    {
        return Err("unsupported SEO URL".into());
    }
    Ok(raw.into())
}
/// Select Rank Math if its field is present, otherwise Yoast; explicit empty values clear fields.
/// Chọn field Rank Math có mặt, nếu không có thì Yoast; giá trị rỗng là xóa cấu hình.
fn pick<'a>(meta: &'a Meta, rank: &str, yoast: &str) -> Option<&'a str> {
    let value = if meta.contains_key(rank) {
        meta.get(rank)
    } else {
        meta.get(yoast)
    };
    value.and_then(|v| v.as_deref()).filter(|v| !v.is_empty())
}
/// Registry of normalized fields; other SEO keys remain in source_metadata and audit.
/// Registry field đã chuẩn hóa; key khác giữ trong source_metadata và audit.
fn known(key: &str) -> bool {
    matches!(
        key,
        "rank_math_title"
            | "rank_math_description"
            | "rank_math_focus_keyword"
            | "rank_math_canonical_url"
            | "rank_math_robots"
            | "rank_math_advanced_robots"
            | "rank_math_facebook_title"
            | "rank_math_facebook_description"
            | "rank_math_facebook_image"
            | "rank_math_facebook_image_id"
            | "rank_math_twitter_title"
            | "rank_math_twitter_description"
            | "rank_math_twitter_image"
            | "rank_math_twitter_image_id"
            | "rank_math_twitter_card_type"
            | "rank_math_twitter_use_facebook"
            | "_yoast_wpseo_title"
            | "_yoast_wpseo_metadesc"
            | "_yoast_wpseo_focuskw"
            | "_yoast_wpseo_canonical"
            | "_yoast_wpseo_opengraph-title"
            | "_yoast_wpseo_opengraph-description"
            | "_yoast_wpseo_opengraph-image"
            | "_yoast_wpseo_opengraph-image-id"
            | "_yoast_wpseo_twitter-title"
            | "_yoast_wpseo_twitter-description"
            | "_yoast_wpseo_twitter-image"
            | "_yoast_wpseo_twitter-image-id"
            | "_yoast_wpseo_meta-robots-noindex"
            | "_yoast_wpseo_meta-robots-nofollow"
            | "_yoast_wpseo_meta-robots-adv"
    ) || key.starts_with("rank_math_schema_")
}
/// Normalize approved keys and validate structured SEO; no rendered HTML or script is executed.
/// Chuẩn hóa key đã duyệt và kiểm tra SEO cấu trúc; không thực thi HTML/script.
fn transform(meta: &Meta) -> Result<BTreeMap<String, Value>, String> {
    let mut out = BTreeMap::new();
    for (field, rank, yoast) in [
        ("meta_title", "rank_math_title", "_yoast_wpseo_title"),
        (
            "meta_description",
            "rank_math_description",
            "_yoast_wpseo_metadesc",
        ),
        (
            "og_title",
            "rank_math_facebook_title",
            "_yoast_wpseo_opengraph-title",
        ),
        (
            "og_description",
            "rank_math_facebook_description",
            "_yoast_wpseo_opengraph-description",
        ),
        (
            "twitter_title",
            "rank_math_twitter_title",
            "_yoast_wpseo_twitter-title",
        ),
        (
            "twitter_description",
            "rank_math_twitter_description",
            "_yoast_wpseo_twitter-description",
        ),
    ] {
        out.insert(
            field.into(),
            pick(meta, rank, yoast)
                .map(|v| json!(v))
                .unwrap_or(Value::Null),
        );
    }
    for (field, rank, yoast) in [
        (
            "canonical_url",
            "rank_math_canonical_url",
            "_yoast_wpseo_canonical",
        ),
        (
            "og_image_url",
            "rank_math_facebook_image",
            "_yoast_wpseo_opengraph-image",
        ),
        (
            "twitter_image_url",
            "rank_math_twitter_image",
            "_yoast_wpseo_twitter-image",
        ),
    ] {
        out.insert(
            field.into(),
            match pick(meta, rank, yoast) {
                Some(raw) => json!(url(raw)?),
                None => Value::Null,
            },
        );
    }
    let keywords = pick(meta, "rank_math_focus_keyword", "_yoast_wpseo_focuskw").map(|raw| {
        let mut seen = BTreeSet::new();
        raw.split([',', '\n', '\r'])
            .map(str::trim)
            .filter(|v| !v.is_empty())
            .filter(|v| seen.insert(v.to_string()))
            .map(|v| json!(v))
            .collect::<Vec<_>>()
    });
    out.insert(
        "focus_keywords".into(),
        keywords.map(Value::Array).unwrap_or(Value::Null),
    );
    let robots = if let Some(raw) = pick(meta, "rank_math_robots", "") {
        let v = structured(raw)?;
        let values = v.as_array().ok_or("SEO robots must be array")?;
        let mut directives = BTreeSet::new();
        for value in values {
            let d = value.as_str().ok_or("invalid robots directive")?;
            if ![
                "index",
                "noindex",
                "follow",
                "nofollow",
                "noarchive",
                "noimageindex",
                "nosnippet",
                "notranslate",
            ]
            .contains(&d)
            {
                return Err("unsupported robots directive".into());
            }
            directives.insert(d.to_owned());
        }
        if (directives.contains("index") && directives.contains("noindex"))
            || (directives.contains("follow") && directives.contains("nofollow"))
        {
            return Err("conflicting robots directives".into());
        }
        json!(directives)
    } else if meta.contains_key("rank_math_robots") {
        Value::Null
    } else {
        let mut values = Vec::new();
        if let Some(raw) = pick(meta, "", "_yoast_wpseo_meta-robots-noindex") {
            match raw {
                "1" => values.push("noindex"),
                "2" => values.push("index"),
                "0" => {}
                _ => return Err("invalid Yoast noindex".into()),
            }
        }
        if let Some(raw) = pick(meta, "", "_yoast_wpseo_meta-robots-nofollow") {
            match raw {
                "1" => values.push("nofollow"),
                "0" => {}
                _ => return Err("invalid Yoast nofollow".into()),
            }
        }
        if let Some(raw) = pick(meta, "", "_yoast_wpseo_meta-robots-adv") {
            for directive in raw.split(',').map(str::trim).filter(|v| !v.is_empty()) {
                if directive == "none" {
                    continue;
                }
                if !["noarchive", "noimageindex", "nosnippet"].contains(&directive) {
                    return Err("unsupported Yoast advanced robots directive".into());
                }
                values.push(directive);
            }
        }
        if values.is_empty() {
            Value::Null
        } else {
            json!(values)
        }
    };
    out.insert("robots".into(), robots);
    let advanced = match pick(meta, "rank_math_advanced_robots", "") {
        None => Value::Null,
        Some(raw) => {
            let v = structured(raw)?;
            let fields = v.as_object().ok_or("advanced robots must be object")?;
            for (k, value) in fields {
                let raw = value.as_str().ok_or("advanced robot must be scalar")?;
                match k.as_str() {
                    "max-snippet" | "max-video-preview" => {
                        let n = raw.parse::<i64>().map_err(|_| "invalid robot preview")?;
                        if n < -1 {
                            return Err("invalid negative robot preview".into());
                        }
                    }
                    "max-image-preview" => {
                        if !["none", "standard", "large"].contains(&raw) {
                            return Err("invalid image preview".into());
                        }
                    }
                    _ => return Err("unsupported advanced robot key".into()),
                }
            }
            v
        }
    };
    out.insert("advanced_robots".into(), advanced);
    let card = pick(meta, "rank_math_twitter_card_type", "");
    if card.is_some_and(|v| !["summary", "summary_large_image", "app", "player"].contains(&v)) {
        return Err("unsupported twitter card".into());
    }
    out.insert(
        "twitter_card".into(),
        card.map(|v| json!(v)).unwrap_or(Value::Null),
    );
    let mut schemas = BTreeMap::new();
    for (key, value) in meta
        .iter()
        .filter(|(k, _)| k.starts_with("rank_math_schema_"))
    {
        if let Some(raw) = value.as_deref().filter(|v| !v.is_empty()) {
            let v = structured(raw)?;
            if !v.is_object() && !v.is_array() {
                return Err("SEO schema must be object/array".into());
            }
            schemas.insert(key, v);
        }
    }
    out.insert(
        "schema_data".into(),
        if schemas.is_empty() {
            Value::Null
        } else {
            json!(schemas)
        },
    );
    out.insert("source_metadata".into(), json!(meta));
    Ok(out)
}

/// Snapshot metadata, source entity kinds and referenced attachment existence in one transaction.
/// Snapshot metadata, loại entity và tồn tại attachment trong cùng transaction nguồn.
async fn load(source: &WordPressSource) -> Result<Snapshot, String> {
    let mut conn = source.pool().acquire().await.map_err(common::db_error)?;
    sqlx::query("SET SESSION TRANSACTION ISOLATION LEVEL REPEATABLE READ")
        .execute(&mut *conn)
        .await
        .map_err(common::db_error)?;
    let mut tx = conn.begin().await.map_err(common::db_error)?;
    let mut result = Snapshot::default();
    let prefix = source.prefix();
    for (table, id_column, object_table, object_id, kind_column) in [
        ("postmeta", "post_id", "posts", "ID", "post_type"),
        (
            "termmeta",
            "term_id",
            "term_taxonomy",
            "term_id",
            "taxonomy",
        ),
    ] {
        let rows=sqlx::query(&format!("SELECT m.meta_id,m.{id_column} sid,m.meta_key,m.meta_value FROM `{prefix}{table}` m WHERE LEFT(m.meta_key,10)='rank_math_' OR LEFT(m.meta_key,12)='_yoast_wpseo' ORDER BY m.{id_column},m.meta_id"))
 .fetch_all(&mut *tx).await.map_err(common::db_error)?;
        if rows.len() > 250_000 {
            return Err("SEO metadata limit exceeded; partition snapshot".into());
        }
        let mut grouped: BTreeMap<u64, Meta> = BTreeMap::new();
        for row in rows {
            let id: u64 = row.try_get("sid").map_err(common::db_error)?;
            let key: String = row.try_get("meta_key").map_err(common::db_error)?;
            let value: Option<String> = row.try_get("meta_value").map_err(common::db_error)?;
            if value.as_ref().is_some_and(|v| v.len() > 1_048_576) {
                return Err(format!("SEO {table} source ID {id}: value too large"));
            }
            result.report.metadata_checked += 1;
            *result
                .key_counts
                .entry((table.into(), key.clone()))
                .or_default() += 1;
            if !known(&key) {
                *result
                    .report
                    .unsupported_keys
                    .entry(format!("{table}.{key}"))
                    .or_default() += 1;
            }
            let meta = grouped.entry(id).or_default();
            if let Some(old) = meta.insert(key.clone(), value.clone()) {
                if old != value {
                    return Err(format!(
                        "SEO {table} source ID {id}: duplicate conflicting key {key}"
                    ));
                }
            }
        }
        for (id, meta) in grouped {
            let entities:Vec<(u64,String)>=sqlx::query_as(&format!("SELECT {},{kind_column} FROM `{prefix}{object_table}` WHERE {object_id}=? ORDER BY {}",if table=="postmeta"{"ID"}else{"term_taxonomy_id"},if table=="postmeta"{"ID"}else{"term_taxonomy_id"}))
 .bind(id).fetch_all(&mut *tx).await.map_err(common::db_error)?;
            if entities.is_empty() {
                *result
                    .report
                    .excluded_by_reason
                    .entry(format!("{table}.absent_entity"))
                    .or_default() += 1;
                result.report.exclusions.push(format!(
                    "{table} source ID {id}: entity absent; metadata fingerprint={}",
                    common::fingerprint(&meta)?
                ));
                continue;
            }
            for (sid, kind) in entities {
                let kind = match kind.as_str() {
                    "post" | "page" => "post",
                    "product" => "product",
                    "category" | "post_tag" | "product_cat" | "product_tag" => "term",
                    other => {
                        *result
                            .report
                            .excluded_by_reason
                            .entry(format!("{table}.{other}"))
                            .or_default() += 1;
                        result.report.exclusions.push(format!("{table} source ID {id}: type {other} outside SEO scope; metadata fingerprint={}",common::fingerprint(&meta)?));
                        continue;
                    }
                };
                let mut images = BTreeSet::new();
                for key in [
                    "rank_math_facebook_image_id",
                    "rank_math_twitter_image_id",
                    "_yoast_wpseo_opengraph-image-id",
                    "_yoast_wpseo_twitter-image-id",
                ] {
                    if let Some(raw) = meta
                        .get(key)
                        .and_then(|v| v.as_deref())
                        .filter(|v| !v.is_empty() && *v != "0")
                    {
                        let image = raw.parse::<u64>().map_err(|_| {
                            format!("SEO {table} {id}: invalid attachment identifier")
                        })?;
                        let exists:bool=sqlx::query_scalar(&format!("SELECT EXISTS(SELECT 1 FROM `{prefix}posts` WHERE ID=? AND post_type='attachment')")).bind(image).fetch_one(&mut *tx).await.map_err(common::db_error)?;
                        if exists {
                            images.insert(image);
                        }
                    }
                }
                result.inputs.push(Input {
                    kind: kind.into(),
                    id: sid,
                    meta: meta.clone(),
                    image_exists: images,
                });
            }
        }
    }
    tx.rollback().await.map_err(common::db_error)?;
    Ok(result)
}
/// Resolve entity/media mappings with explicit target existence checks and no raw-ID assumptions.
/// Resolve mapping entity/media, kiểm tra đích còn tồn tại, không dùng ID WP làm FK.
async fn resolve(
    conn: &mut MySqlConnection,
    source: &WordPressSource,
    kind: &str,
    id: u64,
    table: &str,
) -> Result<u64, String> {
    let id = common::resolve(conn, source.identity(), kind, id, table).await?;
    let exists: bool =
        sqlx::query_scalar(&format!("SELECT EXISTS(SELECT 1 FROM {table} WHERE id=?)"))
            .bind(id)
            .fetch_one(conn)
            .await
            .map_err(common::db_error)?;
    if !exists {
        return Err(format!("mapped SEO target {table} missing"));
    }
    Ok(id)
}
/// Convert normalized values into deterministic database text for NULL-safe comparisons/binding.
/// Chuyển value chuẩn hóa thành text xác định cho bind và so sánh NULL-safe.
fn db_value(field: &str, value: &Value) -> Result<Option<String>, String> {
    if value.is_null() {
        return Ok(None);
    }
    if [
        "focus_keywords",
        "robots",
        "advanced_robots",
        "schema_data",
        "source_metadata",
    ]
    .contains(&field)
    {
        return serde_json::to_string(value)
            .map(Some)
            .map_err(|_| "SEO JSON serialization failed".into());
    }
    match value {
        Value::String(v) => Ok(Some(v.clone())),
        Value::Number(v) => Ok(Some(v.to_string())),
        _ => Err("invalid SEO scalar type".into()),
    }
}
/// Prepare one entity and insert only when source mapping and existing target are conflict-free.
/// Chuẩn bị entity, chỉ insert khi mapping nguồn và dữ liệu đích không xung đột.
async fn process(
    conn: &mut MySqlConnection,
    source: &WordPressSource,
    input: &Input,
    confirm: bool,
    run: &str,
    report: &mut SeoReport,
) -> Result<bool, String> {
    let (kind, table) = match input.kind.as_str() {
        "post" => ("posts", "posts"),
        "product" => ("products", "products"),
        "term" => ("term_taxonomy", "terms"),
        _ => return Err("unsupported SEO entity".into()),
    };
    let entity = resolve(conn, source, kind, input.id, table).await?;
    let mut fields = transform(&input.meta)?;
    for (field, rank, yoast, url_field) in [
        (
            "og_image_id",
            "rank_math_facebook_image_id",
            "_yoast_wpseo_opengraph-image-id",
            "og_image_url",
        ),
        (
            "twitter_image_id",
            "rank_math_twitter_image_id",
            "_yoast_wpseo_twitter-image-id",
            "twitter_image_url",
        ),
    ] {
        let image = match pick(&input.meta, rank, yoast).filter(|v| *v != "0") {
            None => None,
            Some(raw) => {
                let sid = raw.parse::<u64>().map_err(|_| "invalid SEO image ID")?;
                if input.image_exists.contains(&sid) {
                    Some(resolve(conn, source, "attachments", sid, "media_files").await?)
                } else {
                    if fields.get(url_field).is_none_or(Value::is_null) {
                        return Err(format!(
                            "attachment {sid} absent and no usable source image URL"
                        ));
                    }
                    report.warnings.push(format!("{} {}: source attachment {sid} absent; original {url_field} retained, FK NULL",input.kind,input.id));
                    None
                }
            }
        };
        fields.insert(field.into(), image.map(|v| json!(v)).unwrap_or(Value::Null));
    }
    if let Some(raw) = pick(&input.meta, "rank_math_twitter_use_facebook", "") {
        match raw {
            "on" | "1" | "yes" => {
                for (twitter, facebook) in [
                    ("twitter_title", "og_title"),
                    ("twitter_description", "og_description"),
                    ("twitter_image_id", "og_image_id"),
                    ("twitter_image_url", "og_image_url"),
                ] {
                    fields.insert(twitter.into(), fields[facebook].clone());
                }
            }
            "off" | "0" | "no" => {}
            _ => return Err("invalid twitter_use_facebook flag".into()),
        }
    }
    fields.insert("entity_type".into(), json!(input.kind));
    fields.insert("relation_id".into(), json!(entity));
    fields.insert("language_code".into(), json!("vi"));
    fields.insert("source_system".into(), json!(source.identity()));
    fields.insert("source_entity_id".into(), json!(input.id.to_string()));
    let source_hash = common::fingerprint(&(&input.kind, input.id, &input.meta))?;
    let map_kind = format!("seo_{}", input.kind);
    let mapped = common::existing(
        conn,
        source.identity(),
        &map_kind,
        input.id,
        "content_seo",
        &source_hash,
    )
    .await?;
    let projection = std::iter::once("id".to_string())
        .chain(fields.keys().map(|name| {
            if [
                "focus_keywords",
                "robots",
                "advanced_robots",
                "schema_data",
                "source_metadata",
            ]
            .contains(&name.as_str())
            {
                format!("CAST({name} AS CHAR) AS {name}")
            } else {
                name.clone()
            }
        }))
        .collect::<Vec<_>>()
        .join(",");
    let select = format!(
        "SELECT {projection} FROM content_seo WHERE entity_type=? AND relation_id=? AND language_code='vi' FOR UPDATE"
    );
    let current = sqlx::query(&select)
        .bind(&input.kind)
        .bind(entity)
        .fetch_optional(&mut *conn)
        .await
        .map_err(common::db_error)?;
    if let Some(row) = current {
        let id: u64 = row.try_get("id").map_err(common::db_error)?;
        if mapped != Some(id) {
            return Err("SEO target collision without matching source ownership".into());
        }
        for (field, value) in &fields {
            if [
                "focus_keywords",
                "robots",
                "advanced_robots",
                "schema_data",
                "source_metadata",
            ]
            .contains(&field.as_str())
            {
                let actual: Option<String> =
                    row.try_get(field.as_str()).map_err(common::db_error)?;
                let actual = actual
                    .as_deref()
                    .map(serde_json::from_str::<Value>)
                    .transpose()
                    .map_err(|_| "target SEO JSON invalid")?
                    .unwrap_or(Value::Null);
                if actual != *value {
                    return Err(format!("target SEO field {field} changed"));
                }
            } else if ["relation_id", "og_image_id", "twitter_image_id"].contains(&field.as_str()) {
                let actual: Option<u64> = row.try_get(field.as_str()).map_err(common::db_error)?;
                if actual != value.as_u64() {
                    return Err(format!("target SEO reference {field} changed"));
                }
            } else {
                let actual: Option<String> =
                    row.try_get(field.as_str()).map_err(common::db_error)?;
                if actual != db_value(field, value)? {
                    return Err(format!("target SEO field {field} changed"));
                }
            }
        }
        return Ok(true);
    }
    if mapped.is_some() {
        return Err("mapped SEO target missing".into());
    }
    let collision:bool=sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM content_seo WHERE source_system=? AND entity_type=? AND source_entity_id=?)")
 .bind(source.identity()).bind(&input.kind).bind(input.id.to_string()).fetch_one(&mut *conn).await.map_err(common::db_error)?;
    if collision {
        return Err("SEO source identity collision".into());
    }
    if confirm {
        let columns = fields
            .keys()
            .map(String::as_str)
            .collect::<Vec<_>>()
            .join(",");
        let placeholders = vec!["?"; fields.len()].join(",");
        let sql = format!("INSERT INTO content_seo({columns}) VALUES ({placeholders})");
        let mut query = sqlx::query(&sql);
        for (field, value) in &fields {
            query = query.bind(db_value(field, value)?);
        }
        let id = query
            .execute(&mut *conn)
            .await
            .map_err(common::db_error)?
            .last_insert_id();
        common::save(
            conn,
            source.identity(),
            &map_kind,
            input.id,
            "content_seo",
            id,
            &source_hash,
            run,
        )
        .await?;
    } else {
        report.pending += 1;
    }
    Ok(false)
}
/// Validate and atomically migrate SEO; preflight exercises the same production transformation.
/// Kiểm tra và chuyển SEO nguyên tử; preflight dùng cùng transform với confirm.
pub async fn import_seo(
    source: &WordPressSource,
    target: &MySqlPool,
    confirm: bool,
) -> Result<MigrationReport, String> {
    let snapshot = load(source).await?;
    let mut details = snapshot.report;
    details.exclusion_examples = details.exclusions.iter().take(10).cloned().collect();
    details.warnings.push("Rank Math field presence takes priority over Yoast; empty Rank Math values remain NULL. Original SEO URLs/templates are preserved without host rewriting or template rendering.".into());
    let mut report = MigrationReport {
        run_id: uuid::Uuid::new_v4().to_string(),
        module: "seo".into(),
        checked: snapshot.inputs.len() as u64 + details.exclusions.len() as u64,
        skipped: details.exclusions.len() as u64,
        ..Default::default()
    };
    let mut tx = target.begin().await.map_err(common::db_error)?;
    sqlx::query(
        "SELECT entity_type,relation_id,source_metadata,schema_data FROM content_seo WHERE 1=0",
    )
    .fetch_all(&mut *tx)
    .await
    .map_err(|_| "content_seo schema missing: run webshop migrate".to_string())?;
    sqlx::query("SELECT source_entity_type,source_entity_id,source_fingerprint FROM migration_entity_maps WHERE 1=0").fetch_all(&mut *tx).await.map_err(common::db_error)?;
    sqlx::query(
        "SELECT source_table,meta_key,disposition,reason FROM migration_meta_audits WHERE 1=0",
    )
    .fetch_all(&mut *tx)
    .await
    .map_err(common::db_error)?;
    sqlx::query("SELECT module,error_code,message FROM migration_error_logs WHERE 1=0")
        .fetch_all(&mut *tx)
        .await
        .map_err(common::db_error)?;
    let mut errors = Vec::new();
    for input in snapshot.inputs {
        match input.kind.as_str() {
            "post" => details.posts += 1,
            "product" => details.products += 1,
            _ => details.terms += 1,
        }
        match process(
            &mut tx,
            source,
            &input,
            confirm,
            &report.run_id,
            &mut details,
        )
        .await
        {
            Ok(true) => report.existing += 1,
            Ok(false) if confirm => report.inserted += 1,
            Ok(false) => {}
            Err(error) => {
                let error = format!("SEO {} source ID {}: {error}", input.kind, input.id);
                if confirm {
                    return Err(error);
                }
                errors.push(error);
            }
        }
    }
    if !errors.is_empty() {
        return Err(format!(
            "{} SEO entities failed preflight:\n{}",
            errors.len(),
            errors.join("\n")
        ));
    }
    if confirm {
        for ((table, key), count) in snapshot.key_counts {
            sqlx::query("INSERT INTO migration_meta_audits(source_system,source_table,meta_key,source_count,disposition,target_table,reason) VALUES (?,?,?,?,?,'content_seo',?) ON DUPLICATE KEY UPDATE source_count=VALUES(source_count),disposition=VALUES(disposition),target_table=VALUES(target_table),reason=VALUES(reason)")
 .bind(source.identity()).bind(format!("{}{table}",source.prefix())).bind(&key).bind(count).bind(if known(&key){"mapped"}else{"review"})
 .bind(if known(&key){"Rank Math field presence preferred, then Yoast; all raw keys retained for eligible entities"}else{"Not normalized; preserved in source_metadata for eligible entities; excluded entity IDs in run audit"})
 .execute(&mut *tx).await.map_err(common::db_error)?;
        }
        for message in details.exclusions.iter().chain(details.warnings.iter()) {
            let message = format!("source_system={}; {message}", source.identity());
            let exists:bool=sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM migration_error_logs WHERE module='seo' AND error_code='SEO_SOURCE_NOTICE' AND BINARY message=BINARY ?)")
 .bind(&message).fetch_one(&mut *tx).await.map_err(common::db_error)?;
            if !exists {
                sqlx::query("INSERT INTO migration_error_logs(run_id,module,error_code,message,retryable) VALUES (?,'seo','SEO_SOURCE_NOTICE',?,FALSE)")
 .bind(&report.run_id).bind(message).execute(&mut *tx).await.map_err(common::db_error)?;
            }
        }
    }
    if report.checked != report.skipped + report.existing + report.inserted + details.pending {
        return Err("SEO entity reconciliation failed".into());
    }
    if confirm {
        tx.commit().await
    } else {
        tx.rollback().await
    }
    .map_err(common::db_error)?;
    report.seo = Some(details);
    Ok(report)
}

#[cfg(test)]
mod tests {
    use super::*;
    /// Scan every eligible SEO entity in a disposable copy of the real WordPress dump.
    /// Quét mọi entity SEO hợp lệ trong bản dump WordPress tạm.
    #[tokio::test]
    #[ignore = "requires SEO_TEST_PORT and disposable wp_snapshot"]
    async fn dump_transform_validation() {
        let source = WordPressSource::connect(super::super::super::source::WordPressSourceConfig {
            host: "127.0.0.1".into(),
            port: std::env::var("SEO_TEST_PORT").unwrap().parse().unwrap(),
            database: "wp_snapshot".into(),
            user: "cms_test".into(),
            password: "cms-test-only".into(),
            prefix: "shop_".into(),
        })
        .await
        .unwrap();
        let snapshot = load(&source).await.unwrap();
        let mut failures = Vec::new();
        for input in &snapshot.inputs {
            if let Err(error) = transform(&input.meta) {
                failures.push(format!("{} {}: {error}", input.kind, input.id));
            }
        }
        println!(
            "Scanned {} SEO entities, {} metadata rows, {} excluded, errors: {:#?}",
            snapshot.inputs.len(),
            snapshot.report.metadata_checked,
            snapshot.report.exclusions.len(),
            failures
        );
        assert!(failures.is_empty());
    }

    /// Preserve cleared Rank Math fields and templates while falling back only for absent fields.
    /// Giữ field Rank Math rỗng và template, chỉ fallback khi key không có.
    #[test]
    fn precedence_and_keywords() {
        let meta = Meta::from([
            ("rank_math_title".into(), Some("".into())),
            ("_yoast_wpseo_title".into(), Some("Old title".into())),
            ("_yoast_wpseo_metadesc".into(), Some("%%title%%".into())),
            (
                "rank_math_focus_keyword".into(),
                Some("in ấn, shop\nin ấn".into()),
            ),
        ]);
        let values = transform(&meta).unwrap();
        assert_eq!(values["meta_title"], Value::Null);
        assert_eq!(values["meta_description"], json!("%%title%%"));
        assert_eq!(values["focus_keywords"], json!(["in ấn", "shop"]));
    }
    /// Keep PHP nested arrays, validate advanced robots and preserve unsupported keys losslessly.
    /// Giữ mảng PHP lồng nhau, kiểm tra robots nâng cao và bảo toàn key chưa chuẩn hóa.
    #[test]
    fn structured_arrays_and_raw_preservation() {
        assert_eq!(
            structured(r#"a:1:{s:4:"list";a:1:{i:0;s:3:"one";}}"#).unwrap(),
            json!({"list":["one"]})
        );
        let meta = Meta::from([
            (
                "rank_math_advanced_robots".into(),
                Some(
                    r#"a:2:{s:11:"max-snippet";s:2:"-1";s:17:"max-image-preview";s:5:"large";}"#
                        .into(),
                ),
            ),
            ("rank_math_seo_score".into(), Some("89".into())),
            (
                "_yoast_wpseo_meta-robots-adv".into(),
                Some("noarchive,nosnippet".into()),
            ),
        ]);
        let out = transform(&meta).unwrap();
        assert_eq!(out["advanced_robots"]["max-snippet"], json!("-1"));
        assert_eq!(out["robots"], json!(["noarchive", "nosnippet"]));
        assert_eq!(out["source_metadata"]["rank_math_seo_score"], json!("89"));
        assert!(!known("rank_math_seo_score"));
    }

    /// Reject executable payloads, conflicting robots, broken URLs and invalid schema types.
    /// Chặn payload thực thi, robots mâu thuẫn, URL lỗi và schema sai kiểu.
    #[test]
    fn structured_validation() {
        for value in [
            "javascript:alert(1)",
            "https://user:pass@example.com/a",
            "/relative",
        ] {
            assert!(url(value).is_err());
        }
        assert!(structured("O:1:\"X\":0:{}").is_err());
        let mut m = Meta::from([(
            "rank_math_robots".into(),
            Some("a:2:{i:0;s:5:\"index\";i:1;s:7:\"noindex\";}".into()),
        )]);
        assert!(transform(&m).is_err());
        m.insert(
            "rank_math_robots".into(),
            Some("a:1:{i:0;s:7:\"noindex\";}".into()),
        );
        assert_eq!(transform(&m).unwrap()["robots"], json!(["noindex"]));
    }
}
