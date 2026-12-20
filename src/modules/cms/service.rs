//! Post/page persistence with publication filtering, hierarchy guards and immutable content updates.
use crate::{
    modules::accounts::dto::{Page, PageInfo},
    modules::content_blocks::{self, ContentType, Document},
    shared::error::AppError,
};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};
use sqlx::{MySqlConnection, MySqlPool, Row};

/// Supported CMS list filters; sorting remains stable and SQL identifiers are never supplied by clients.
#[derive(Deserialize, Default)]
#[serde(deny_unknown_fields)]
pub struct Filter {
    pub page: Option<u64>,
    pub per_page: Option<u64>,
    pub content_type: Option<String>,
    pub status: Option<String>,
}
/// Optional content type selector for the administrative status summary.
#[derive(Deserialize, Default)]
#[serde(deny_unknown_fields)]
pub struct StatusCountsFilter {
    pub content_type: Option<String>,
}
/// Post metadata and optional initial content; request fields cannot overwrite source mappings.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NewPost {
    pub content_type: String,
    pub title: String,
    pub slug: String,
    pub parent_id: Option<String>,
    pub featured_image_id: Option<String>,
    pub language: Option<String>,
    pub excerpt: Option<String>,
    pub body: Option<String>,
}
/// Content writes require the version last observed by the editor; zero means create the first version.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WriteContent {
    pub expected_version: u64,
    pub excerpt: Option<String>,
    pub body: Option<String>,
    pub change_note: Option<String>,
    pub blocks: Option<Document>,
}
/// Select two immutable content revisions for a read-only comparison.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CompareContent {
    pub from_version: u64,
    pub to_version: u64,
}
/// Current content projection excludes author credential data and uses exact integer strings.
#[derive(Serialize, sqlx::FromRow)]
pub struct Content {
    pub id: String,
    pub entity_type: String,
    pub relation_id: String,
    pub language_code: String,
    pub excerpt: Option<String>,
    pub body: Option<String>,
    pub body_format: String,
    pub content_hash: Option<String>,
    pub word_count: Option<u32>,
    pub reading_time_seconds: Option<u32>,
    pub version: u64,
    pub is_current: bool,
    pub created_by: Option<String>,
    pub change_note: Option<String>,
    pub blocks: Option<Value>,
    pub blocks_schema_version: Option<u16>,
    pub rendered_at: Option<String>,
}
/// Explicit content SQL projection shared by version list/detail paths.
const CONTENT: &str = "CAST(id AS CHAR) AS id,entity_type,CAST(relation_id AS CHAR) AS relation_id,language_code,excerpt,body,body_format,content_hash,word_count,reading_time_seconds,version,is_current,CAST(created_by AS CHAR) AS created_by,change_note,blocks,blocks_schema_version,DATE_FORMAT(rendered_at,'%Y-%m-%dT%H:%i:%s.%fZ') AS rendered_at";
/// Metadata JSON excludes source mapping and only exposes fields appropriate to the editorial resource.
const POST: &str = "JSON_OBJECT('id',CAST(id AS CHAR),'content_type',content_type,'author_id',CAST(author_id AS CHAR),'parent_id',CAST(parent_id AS CHAR),'title',title,'slug',slug,'featured_image_id',CAST(featured_image_id AS CHAR),'status',status,'visibility',visibility,'published_at',DATE_FORMAT(published_at,'%Y-%m-%dT%H:%i:%s.%fZ'),'deleted_at',DATE_FORMAT(deleted_at,'%Y-%m-%dT%H:%i:%s.%fZ'),'updated_at',DATE_FORMAT(updated_at,'%Y-%m-%dT%H:%i:%s.%fZ'),'category_ids',COALESCE((SELECT JSON_ARRAYAGG(CAST(ta.term_id AS CHAR)) FROM term_assignments ta JOIN terms t ON t.id=ta.term_id WHERE ta.entity_type=CASE WHEN posts.content_type=\'page\' THEN \'page\' ELSE \'post\' END AND ta.entity_id=posts.id AND t.term_type=\'category\'),JSON_ARRAY()),'tag_ids',COALESCE((SELECT JSON_ARRAYAGG(CAST(ta.term_id AS CHAR)) FROM term_assignments ta JOIN terms t ON t.id=ta.term_id WHERE ta.entity_type=CASE WHEN posts.content_type=\'page\' THEN \'page\' ELSE \'post\' END AND ta.entity_id=posts.id AND t.term_type=\'tag\'),JSON_ARRAY()))";

/// Validate a bounded language key without accepting SQL syntax or path separators.
pub fn language(value: &str) -> Result<(), AppError> {
    if value.is_empty()
        || value.len() > 10
        || !value
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
    {
        return Err(AppError::BadRequest("Invalid language key".into()));
    }
    Ok(())
}
/// Parse positive database IDs without JavaScript number truncation.
fn id(value: &str) -> Result<u64, AppError> {
    value
        .parse::<u64>()
        .ok()
        .filter(|v| *v > 0)
        .ok_or_else(|| AppError::BadRequest("ID must be a positive numeric string".into()))
}
/// Validate a nonempty title and stable URL slug.
fn title_slug(title: &str, slug: &str) -> Result<(), AppError> {
    if title.trim().is_empty()
        || title.chars().count() > 255
        || slug.is_empty()
        || slug.chars().count() > 255
        || slug
            .chars()
            .any(|c| c.is_control() || c.is_whitespace() || matches!(c, '/' | '?' | '#'))
    {
        return Err(AppError::BadRequest("Invalid title or slug".into()));
    }
    Ok(())
}
/// Validate image existence before referencing it from post metadata.
async fn media(connection: &mut MySqlConnection, id: u64) -> Result<(), AppError> {
    let found: Option<u64> = sqlx::query_scalar(
        "SELECT id FROM media_files WHERE id=? AND deleted_at IS NULL FOR UPDATE",
    )
    .bind(id)
    .fetch_optional(connection)
    .await?;
    found
        .ok_or_else(|| AppError::BadRequest("Media does not exist".into()))
        .map(|_| ())
}
/// Lock the CMS hierarchy in ID order so concurrent reparent operations cannot create cycles.
async fn lock_posts(connection: &mut MySqlConnection) -> Result<(), AppError> {
    sqlx::query("SELECT id FROM posts ORDER BY id FOR UPDATE")
        .fetch_all(connection)
        .await?;
    Ok(())
}
/// Enforce parent type compatibility and detect existing or newly introduced cycles.
async fn parent(
    connection: &mut MySqlConnection,
    child: Option<u64>,
    parent: Option<u64>,
    kind: &str,
) -> Result<(), AppError> {
    let mut cursor = parent;
    let mut visited = std::collections::BTreeSet::new();
    while let Some(next) = cursor {
        if Some(next) == child || !visited.insert(next) {
            return Err(AppError::Conflict("Post parent cycle".into()));
        }
        let row = sqlx::query(
            "SELECT content_type,parent_id FROM posts WHERE id=? AND deleted_at IS NULL",
        )
        .bind(next)
        .fetch_optional(&mut *connection)
        .await?
        .ok_or_else(|| AppError::BadRequest("Parent post does not exist".into()))?;
        if row.try_get::<String, _>("content_type")? != kind {
            return Err(AppError::BadRequest(
                "Parent must have the same content_type".into(),
            ));
        }
        cursor = row.try_get("parent_id")?;
        if visited.len() > 1000 {
            return Err(AppError::BadRequest("Parent hierarchy too deep".into()));
        }
    }
    Ok(())
}
/// Lock and verify the post aggregate before any child content or metadata write.
async fn lock_post(connection: &mut MySqlConnection, id: u64) -> Result<(), AppError> {
    let found: Option<u64> = sqlx::query_scalar("SELECT id FROM posts WHERE id=? FOR UPDATE")
        .bind(id)
        .fetch_optional(connection)
        .await?;
    found.ok_or(AppError::NotFound).map(|_| ())
}
/// Lock the fixed content owner table; polymorphic identifiers never become arbitrary SQL identifiers.
async fn lock_owner(
    connection: &mut MySqlConnection,
    entity: &str,
    id: u64,
) -> Result<(), AppError> {
    let table = match entity {
        "post" => "posts",
        "product" => "products",
        _ => return Err(AppError::BadRequest("Invalid content entity".into())),
    };
    let found: Option<u64> = sqlx::query_scalar(&format!(
        "SELECT id FROM {table} WHERE id=? AND deleted_at IS NULL FOR UPDATE"
    ))
    .bind(id)
    .fetch_optional(connection)
    .await?;
    found.ok_or(AppError::NotFound).map(|_| ())
}
/// Generate plain-text metrics from parsed HTML; body HTML is never interpreted as executable code server-side.
fn metrics(body: &str) -> (String, u32, u32) {
    let fragment = scraper::Html::parse_fragment(body);
    let text = fragment.root_element().text().collect::<Vec<_>>().join(" ");
    let words = text.split_whitespace().count().min(u32::MAX as usize) as u32;
    (
        format!("{:x}", Sha256::digest(body.as_bytes())),
        words,
        words.saturating_mul(60).div_ceil(200),
    )
}
/// Create a new current version while keeping all historical rows immutable.
async fn save_content(
    connection: &mut MySqlConnection,
    entity: &str,
    post: u64,
    lang: &str,
    actor: u64,
    mut input: WriteContent,
) -> Result<(), AppError> {
    language(lang)?;
    if input.body.as_ref().is_some_and(|v| v.len() > 2_000_000)
        || input.excerpt.as_ref().is_some_and(|v| v.len() > 65535)
        || input
            .change_note
            .as_ref()
            .is_some_and(|v| v.chars().count() > 500)
    {
        return Err(AppError::BadRequest("Content exceeds allowed size".into()));
    }
    if input.body.is_some() && input.blocks.is_some() {
        return Err(AppError::BadRequest(
            "Send either body or blocks, not both".into(),
        ));
    }
    if let Some(document) = &input.blocks {
        let kind = if entity == "product" {
            ContentType::Product
        } else {
            ContentType::Article
        };
        let report = content_blocks::validate(document, kind);
        if let Some(issue) = report.errors.first() {
            return Err(AppError::BadRequest(format!(
                "{}: {}",
                issue.code, issue.message
            )));
        }
    }
    input.body = input.body.map(|body| ammonia::clean(&body));
    input.excerpt = input.excerpt.map(|excerpt| ammonia::clean(&excerpt));
    let current:Option<u64>=sqlx::query_scalar("SELECT version FROM contents WHERE entity_type=? AND relation_id=? AND language_code=? AND is_current=TRUE FOR UPDATE").bind(entity).bind(post).bind(lang).fetch_optional(&mut *connection).await?;
    if current.unwrap_or(0) != input.expected_version {
        return Err(AppError::Conflict(
            "Content version changed; reload before saving".into(),
        ));
    }
    let maximum:Option<u64>=sqlx::query_scalar("SELECT MAX(version) FROM contents WHERE entity_type=? AND relation_id=? AND language_code=?").bind(entity).bind(post).bind(lang).fetch_one(&mut *connection).await?;
    let next = maximum
        .unwrap_or(0)
        .checked_add(1)
        .ok_or_else(|| AppError::Conflict("Content version exhausted".into()))?;
    let rendered = input
        .blocks
        .as_ref()
        .map(|document| {
            content_blocks::render(
                document,
                if entity == "product" {
                    ContentType::Product
                } else {
                    ContentType::Article
                },
            )
        })
        .transpose()
        .map_err(AppError::BadRequest)?;
    let body = rendered.clone().or(input.body.clone());
    let (hash, words, seconds) = metrics(body.as_deref().unwrap_or(""));
    let body_format = if input.blocks.is_some() {
        "blocks"
    } else {
        "html"
    };
    sqlx::query("UPDATE contents SET is_current=FALSE WHERE entity_type=? AND relation_id=? AND language_code=? AND is_current=TRUE").bind(entity).bind(post).bind(lang).execute(&mut *connection).await?;
    let blocks_schema_version = input.blocks.as_ref().map(|doc| doc.schema_version);
    let blocks_json = input
        .blocks
        .map(|doc| serde_json::to_value(doc))
        .transpose()
        .map_err(|error| AppError::InternalServerError(error.to_string()))?;
    let rendered_at = rendered.as_ref().map(|_| chrono::Utc::now().naive_utc());
    sqlx::query("INSERT INTO contents(entity_type,relation_id,language_code,excerpt,body,body_format,content_hash,word_count,reading_time_seconds,version,is_current,created_by,change_note,blocks,blocks_schema_version,rendered_at) VALUES(?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?)")
        .bind(entity)
        .bind(post)
        .bind(lang)
        .bind(input.excerpt)
        .bind(body)
        .bind(body_format)
        .bind(hash)
        .bind(words)
        .bind(seconds)
        .bind(next)
        .bind(true)
        .bind(actor)
        .bind(input.change_note)
        .bind(blocks_json)
        .bind(blocks_schema_version)
        .bind(rendered_at)
        .execute(&mut *connection)
        .await?;
    Ok(())
}
/// Return one version or current content; absence is a resource-level 404.
pub async fn content(
    pool: &MySqlPool,
    entity: &str,
    post: u64,
    lang: &str,
    version: Option<u64>,
) -> Result<Content, AppError> {
    language(lang)?;
    let predicate = if version.is_some() {
        "version=?"
    } else {
        "is_current=TRUE"
    };
    let sql = format!(
        "SELECT {CONTENT} FROM contents WHERE entity_type=? AND relation_id=? AND language_code=? AND {predicate}"
    );
    let mut query = sqlx::query_as::<_, Content>(&sql)
        .bind(entity)
        .bind(post)
        .bind(lang);
    if let Some(version) = version {
        query = query.bind(version)
    }
    let mut result = query
        .fetch_optional(pool)
        .await?
        .ok_or(AppError::NotFound)?;
    result.body = result.body.map(|body| ammonia::clean(&body));
    result.excerpt = result.excerpt.map(|excerpt| ammonia::clean(&excerpt));
    Ok(result)
}

/// Read only the revision selected by the publication pointer for public requests.
/// Chỉ đọc revision được publication pointer chọn cho request public.
async fn published_content(
    pool: &MySqlPool,
    entity: &str,
    post: u64,
    lang: &str,
) -> Result<Content, AppError> {
    language(lang)?;
    let sql = format!(
        "SELECT {CONTENT} FROM contents JOIN content_publications p ON p.content_id=contents.id AND p.language_code=contents.language_code WHERE p.entity_type=? AND p.relation_id=? AND p.language_code=?"
    );
    let mut result = sqlx::query_as::<_, Content>(&sql)
        .bind(entity)
        .bind(post)
        .bind(lang)
        .fetch_optional(pool)
        .await?
        .ok_or(AppError::NotFound)?;
    result.body = result.body.map(|body| ammonia::clean(&body));
    result.excerpt = result.excerpt.map(|excerpt| ammonia::clean(&excerpt));
    Ok(result)
}
/// Return only bounded content metadata for version history; full body uses the detail endpoint.
pub async fn versions(
    pool: &MySqlPool,
    entity: &str,
    post: u64,
    lang: &str,
    query: super::super::accounts::dto::Pagination,
) -> Result<Page, AppError> {
    language(lang)?;
    let (page, size, offset) = query.bounds()?;
    let total: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM contents WHERE entity_type=? AND relation_id=? AND language_code=?",
    )
    .bind(entity)
    .bind(post)
    .bind(lang)
    .fetch_one(pool)
    .await?;
    let rows:Vec<String>=sqlx::query_scalar("SELECT JSON_OBJECT('version',version,'is_current',is_current=1,'created_by',CAST(created_by AS CHAR),'change_note',change_note,'content_hash',content_hash) FROM contents WHERE entity_type=? AND relation_id=? AND language_code=? ORDER BY version DESC LIMIT ? OFFSET ?")
        .bind(entity).bind(post).bind(lang).bind(size).bind(offset).fetch_all(pool).await?;
    Ok(Page {
        items: rows
            .into_iter()
            .map(super::super::accounts::repository::decode)
            .collect::<Result<_, _>>()?,
        pagination: PageInfo {
            page,
            per_page: size,
            total: total as u64,
        },
    })
}
/// Compare two immutable revisions without changing the current or published pointer.
pub async fn compare(
    pool: &MySqlPool,
    entity: &str,
    post: u64,
    lang: &str,
    input: CompareContent,
) -> Result<Value, AppError> {
    if input.from_version == 0 || input.to_version == 0 {
        return Err(AppError::BadRequest(
            "Revision versions must be positive".into(),
        ));
    }
    let from = content(pool, entity, post, lang, Some(input.from_version)).await?;
    let to = content(pool, entity, post, lang, Some(input.to_version)).await?;
    let from_value = serde_json::to_value(&from)
        .map_err(|error| AppError::InternalServerError(error.to_string()))?;
    let to_value = serde_json::to_value(&to)
        .map_err(|error| AppError::InternalServerError(error.to_string()))?;
    let mut changes = Vec::new();
    diff_json("$", &from_value, &to_value, &mut changes);
    Ok(serde_json::json!({
        "entity_type": entity,
        "relation_id": post.to_string(),
        "language_code": lang,
        "from_version": input.from_version,
        "to_version": input.to_version,
        "changed": !changes.is_empty(),
        "changes": changes,
    }))
}

/// Delete one historical revision that is neither current nor published.
pub async fn delete_version(
    pool: &MySqlPool,
    entity: &str,
    post: u64,
    lang: &str,
    version: u64,
) -> Result<Value, AppError> {
    language(lang)?;
    if version == 0 {
        return Err(AppError::BadRequest(
            "Revision version must be positive".into(),
        ));
    }
    let mut tx = pool.begin().await?;
    lock_owner(&mut tx, entity, post).await?;
    let row: Option<(u64, bool)> = sqlx::query_as(
        "SELECT id,is_current FROM contents WHERE entity_type=? AND relation_id=? AND language_code=? AND version=? FOR UPDATE",
    )
    .bind(entity)
    .bind(post)
    .bind(lang)
    .bind(version)
    .fetch_optional(&mut *tx)
    .await?;
    let Some((content_id, is_current)) = row else {
        return Err(AppError::NotFound);
    };
    if is_current {
        return Err(AppError::Conflict(
            "Current revision cannot be deleted".into(),
        ));
    }
    let published: Option<u64> = sqlx::query_scalar(
        "SELECT id FROM content_publications WHERE entity_type=? AND relation_id=? AND language_code=? AND content_id=? FOR UPDATE",
    )
    .bind(entity)
    .bind(post)
    .bind(lang)
    .bind(content_id)
    .fetch_optional(&mut *tx)
    .await?;
    if published.is_some() {
        return Err(AppError::Conflict(
            "Published revision cannot be deleted".into(),
        ));
    }
    sqlx::query("DELETE FROM contents WHERE id=?")
        .bind(content_id)
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    Ok(serde_json::json!({
        "deleted": true,
        "entity_type": entity,
        "relation_id": post.to_string(),
        "language_code": lang,
        "version": version,
    }))
}

/// Collect bounded JSON path changes for revision comparison.
fn diff_json(path: &str, from: &Value, to: &Value, changes: &mut Vec<Value>) {
    if changes.len() >= 500 {
        return;
    }
    match (from, to) {
        (Value::Object(left), Value::Object(right)) => {
            let keys = left
                .keys()
                .chain(right.keys())
                .collect::<std::collections::BTreeSet<_>>();
            for key in keys {
                let child = format!("{path}.{}", key.replace('~', "~0").replace('.', "~1"));
                match (left.get(key), right.get(key)) {
                    (Some(a), Some(b)) => diff_json(&child, a, b, changes),
                    (Some(a), None) => changes
                        .push(serde_json::json!({"path": child, "kind": "removed", "from": a})),
                    (None, Some(b)) => {
                        changes.push(serde_json::json!({"path": child, "kind": "added", "to": b}))
                    }
                    (None, None) => {}
                }
            }
        }
        (Value::Array(left), Value::Array(right)) => {
            let max = left.len().max(right.len());
            for index in 0..max {
                let child = format!("{path}[{index}]");
                match (left.get(index), right.get(index)) {
                    (Some(a), Some(b)) => diff_json(&child, a, b, changes),
                    (Some(a), None) => changes
                        .push(serde_json::json!({"path": child, "kind": "removed", "from": a})),
                    (None, Some(b)) => {
                        changes.push(serde_json::json!({"path": child, "kind": "added", "to": b}))
                    }
                    (None, None) => {}
                }
            }
        }
        _ if from != to => changes
            .push(serde_json::json!({"path": path, "kind": "changed", "from": from, "to": to})),
        _ => {}
    }
}
/// List editorial metadata or public published content with filters applied before pagination.
pub async fn list(pool: &MySqlPool, filter: Filter, public: bool) -> Result<Page, AppError> {
    let (page, size, offset) = super::super::accounts::dto::Pagination {
        page: filter.page,
        per_page: filter.per_page,
    }
    .bounds()?;
    if filter
        .content_type
        .as_ref()
        .is_some_and(|v| !matches!(v.as_str(), "post" | "article" | "page"))
    {
        return Err(AppError::BadRequest("Invalid content_type".into()));
    }
    if public && filter.status.is_some() {
        return Err(AppError::BadRequest(
            "Public status filter is not supported".into(),
        ));
    }
    let predicate = if public {
        "deleted_at IS NULL AND status='published' AND visibility='public' AND published_at<=UTC_TIMESTAMP(3)"
    } else {
        "1=1"
    };
    let count = format!(
        "SELECT COUNT(*) FROM posts WHERE {predicate} AND (? IS NULL OR (CASE WHEN content_type='article' THEN 'post' ELSE content_type END)=?) AND (? IS NULL OR (?='deleted' AND deleted_at IS NOT NULL) OR (?<>'deleted' AND deleted_at IS NULL AND status=?))"
    );
    let total: i64 = sqlx::query_scalar(&count)
        .bind(
            filter
                .content_type
                .as_deref()
                .map(|kind| if kind == "article" { "post" } else { kind }),
        )
        .bind(
            filter
                .content_type
                .as_deref()
                .map(|kind| if kind == "article" { "post" } else { kind }),
        )
        .bind(&filter.status)
        .bind(&filter.status)
        .bind(&filter.status)
        .bind(&filter.status)
        .fetch_one(pool)
        .await?;
    let sql = format!(
        "SELECT {POST} FROM posts WHERE {predicate} AND (? IS NULL OR (CASE WHEN content_type='article' THEN 'post' ELSE content_type END)=?) AND (? IS NULL OR (?='deleted' AND deleted_at IS NOT NULL) OR (?<>'deleted' AND deleted_at IS NULL AND status=?)) ORDER BY id DESC LIMIT ? OFFSET ?"
    );
    let rows: Vec<String> = sqlx::query_scalar(&sql)
        .bind(
            filter
                .content_type
                .as_deref()
                .map(|kind| if kind == "article" { "post" } else { kind }),
        )
        .bind(
            filter
                .content_type
                .as_deref()
                .map(|kind| if kind == "article" { "post" } else { kind }),
        )
        .bind(&filter.status)
        .bind(&filter.status)
        .bind(&filter.status)
        .bind(&filter.status)
        .bind(size)
        .bind(offset)
        .fetch_all(pool)
        .await?;
    Ok(Page {
        items: rows
            .into_iter()
            .map(super::super::accounts::repository::decode)
            .collect::<Result<_, _>>()?,
        pagination: PageInfo {
            page,
            per_page: size,
            total: total as u64,
        },
    })
}
/// Count administrative posts by lifecycle status, including a separate soft-deleted bucket.
pub async fn status_counts(
    pool: &MySqlPool,
    filter: StatusCountsFilter,
) -> Result<Value, AppError> {
    let content_type = filter
        .content_type
        .as_deref()
        .map(|kind| if kind == "article" { "post" } else { kind });
    if content_type.is_some_and(|kind| !matches!(kind, "post" | "page")) {
        return Err(AppError::BadRequest("Invalid content_type".into()));
    }
    let rows = sqlx::query(
        "SELECT CASE WHEN deleted_at IS NOT NULL THEN 'deleted' ELSE status END AS bucket, COUNT(*) AS row_count
         FROM posts
         WHERE (? IS NULL OR (CASE WHEN content_type='article' THEN 'post' ELSE content_type END)=?)
         GROUP BY bucket ORDER BY bucket",
    )
    .bind(content_type)
    .bind(content_type)
    .fetch_all(pool)
    .await?;
    let mut by_status = serde_json::Map::new();
    let mut total = 0u64;
    for row in rows {
        let bucket: String = row.try_get("bucket")?;
        let count: i64 = row.try_get("row_count")?;
        let count = count.max(0) as u64;
        total += count;
        by_status.insert(bucket, Value::from(count));
    }
    Ok(serde_json::json!({
        "content_type": content_type.unwrap_or("post"),
        "total": total,
        "by_status": by_status,
    }))
}
/// Resolve the content storage entity from the post aggregate type.
/// Xác định entity lưu content theo loại post/page của aggregate.
pub async fn post_entity_for_handler(
    pool: &MySqlPool,
    post: u64,
) -> Result<&'static str, AppError> {
    let kind: String = sqlx::query_scalar("SELECT content_type FROM posts WHERE id=?")
        .bind(post)
        .fetch_optional(pool)
        .await?
        .ok_or(AppError::NotFound)?;
    Ok(if kind == "page" { "page" } else { "post" })
}

/// Read public-safe or administrative metadata and the selected current language content.
pub async fn detail(
    pool: &MySqlPool,
    post: u64,
    public: bool,
    lang: &str,
) -> Result<Value, AppError> {
    language(lang)?;
    let predicate = if public {
        "AND deleted_at IS NULL AND status='published' AND visibility='public' AND published_at<=UTC_TIMESTAMP(3)"
    } else {
        ""
    };
    let text: Option<String> =
        sqlx::query_scalar(&format!("SELECT {POST} FROM posts WHERE id=? {predicate}"))
            .bind(post)
            .fetch_optional(pool)
            .await?;
    let mut value = super::super::accounts::repository::decode(text.ok_or(AppError::NotFound)?)?;
    value["content"] = match if public {
        published_content(pool, post_entity_for_handler(pool, post).await?, post, lang).await
    } else {
        content(
            pool,
            post_entity_for_handler(pool, post).await?,
            post,
            lang,
            None,
        )
        .await
    } {
        Ok(body) => {
            serde_json::to_value(body).map_err(|e| AppError::InternalServerError(e.to_string()))?
        }
        Err(AppError::NotFound) => Value::Null,
        Err(error) => return Err(error),
    };
    Ok(value)
}
/// Create a draft post/page with optional initial content in one transaction.
pub async fn create(pool: &MySqlPool, actor: u64, input: NewPost) -> Result<Value, AppError> {
    if !matches!(input.content_type.as_str(), "post" | "article" | "page") {
        return Err(AppError::BadRequest(
            "content_type must be post or page".into(),
        ));
    }
    title_slug(&input.title, &input.slug)?;
    let lang = input.language.as_deref().unwrap_or("vi");
    language(lang)?;
    let parent_id = input.parent_id.as_deref().map(id).transpose()?;
    let image = input.featured_image_id.as_deref().map(id).transpose()?;
    let mut tx = pool.begin().await?;
    lock_posts(&mut tx).await?;
    parent(&mut tx, None, parent_id, &input.content_type).await?;
    if let Some(image) = image {
        media(&mut tx, image).await?
    }
    let content_entity = if input.content_type == "page" {
        "page"
    } else {
        "post"
    };
    let post=sqlx::query("INSERT INTO posts(content_type,author_id,parent_id,title,slug,featured_image_id,status,visibility) VALUES(?,?,?,?,?,?,'draft','public')")
        .bind(&input.content_type).bind(actor).bind(parent_id).bind(input.title).bind(input.slug).bind(image).execute(&mut *tx).await?.last_insert_id();
    save_content(
        &mut tx,
        content_entity,
        post,
        lang,
        actor,
        WriteContent {
            expected_version: 0,
            excerpt: input.excerpt,
            body: input.body,
            change_note: Some("Initial content".into()),
            blocks: None,
        },
    )
    .await?;
    tx.commit().await?;
    detail(pool, post, false, lang).await
}
/// Parse and validate selected category/tag IDs before changing term assignments.
/// Phân tích và kiểm tra ID category/tag trước khi đổi liên kết term.
async fn term_ids(
    connection: &mut MySqlConnection,
    values: Option<&Value>,
    term_type: &str,
) -> Result<Option<Vec<u64>>, AppError> {
    let Some(value) = values else {
        return Ok(None);
    };
    let array = value
        .as_array()
        .ok_or_else(|| AppError::BadRequest(format!("{term_type}_ids must be an array")))?;
    let mut ids = Vec::with_capacity(array.len());
    for item in array {
        let text = item
            .as_str()
            .map(str::to_owned)
            .or_else(|| item.as_u64().map(|v| v.to_string()))
            .ok_or_else(|| AppError::BadRequest(format!("Invalid {term_type} ID")))?;
        let parsed = text
            .parse::<u64>()
            .ok()
            .filter(|v| *v > 0)
            .ok_or_else(|| AppError::BadRequest(format!("Invalid {term_type} ID")))?;
        ids.push(parsed);
    }
    ids.sort_unstable();
    ids.dedup();
    for id in &ids {
        let found: Option<u64> = sqlx::query_scalar(
            "SELECT id FROM terms WHERE id=? AND term_type=? AND status='active'",
        )
        .bind(id)
        .bind(term_type)
        .fetch_optional(&mut *connection)
        .await?;
        if found.is_none() {
            return Err(AppError::BadRequest(format!(
                "{term_type} does not exist: {id}"
            )));
        }
    }
    Ok(Some(ids))
}

/// Replace category or tag assignments atomically for one editorial entity.
/// Thay toàn bộ liên kết category/tag nguyên tử cho một entity biên tập.
async fn replace_terms(
    connection: &mut MySqlConnection,
    entity: &str,
    entity_id: u64,
    term_type: &str,
    ids: &[u64],
) -> Result<(), AppError> {
    sqlx::query("DELETE ta FROM term_assignments ta JOIN terms t ON t.id=ta.term_id WHERE ta.entity_type=? AND ta.entity_id=? AND t.term_type=?")
        .bind(entity).bind(entity_id).bind(term_type).execute(&mut *connection).await?;
    for (sort_order, term_id) in ids.iter().enumerate() {
        sqlx::query("INSERT INTO term_assignments(term_id,entity_type,entity_id,sort_order) VALUES(?,?,?,?) ON DUPLICATE KEY UPDATE sort_order=VALUES(sort_order)")
            .bind(term_id).bind(entity).bind(entity_id).bind(sort_order as i32).execute(&mut *connection).await?;
    }
    Ok(())
}

/// Patch explicit metadata fields and protect source IDs, content and publication transitions.
pub async fn patch(pool: &MySqlPool, post: u64, input: Value) -> Result<Value, AppError> {
    let object = input
        .as_object()
        .filter(|v| !v.is_empty())
        .ok_or_else(|| AppError::BadRequest("Expected nonempty metadata object".into()))?;
    let mut tx = pool.begin().await?;
    let categories = term_ids(&mut tx, object.get("category_ids"), "category").await?;
    let tags = term_ids(&mut tx, object.get("tag_ids"), "tag").await?;
    lock_posts(&mut tx).await?;
    lock_post(&mut tx, post).await?;
    let row=sqlx::query("SELECT content_type,title,slug,parent_id,visibility,featured_image_id FROM posts WHERE id=?").bind(post).fetch_one(&mut *tx).await?;
    let content_type: String = row.try_get("content_type")?;
    let assignment_entity = if content_type == "page" {
        "page"
    } else {
        "post"
    };
    let mut title: String = row.try_get("title")?;
    let mut slug: String = row.try_get("slug")?;
    let mut parent_id: Option<u64> = row.try_get("parent_id")?;
    let mut image: Option<u64> = row.try_get("featured_image_id")?;
    let mut visibility: String = row.try_get("visibility")?;
    for (key, value) in object {
        match key.as_str() {
            "title" => {
                title = value
                    .as_str()
                    .ok_or_else(|| AppError::BadRequest("title must be a string".into()))?
                    .into()
            }
            "slug" => {
                slug = value
                    .as_str()
                    .ok_or_else(|| AppError::BadRequest("slug must be a string".into()))?
                    .into()
            }
            "parent_id" => {
                parent_id = if value.is_null() {
                    None
                } else {
                    Some(id(value.as_str().ok_or_else(|| {
                        AppError::BadRequest("parent_id must be a string or null".into())
                    })?)?)
                }
            }
            "featured_image_id" => {
                image = if value.is_null() {
                    None
                } else {
                    Some(id(value.as_str().ok_or_else(|| {
                        AppError::BadRequest("featured_image_id must be a string or null".into())
                    })?)?)
                }
            }
            "category_ids" | "tag_ids" => {}
            "visibility" => {
                visibility = value.as_str().unwrap_or("").into();
                if !matches!(visibility.as_str(), "public" | "private") {
                    return Err(AppError::BadRequest("Unsupported visibility".into()));
                }
            }
            _ => {
                return Err(AppError::BadRequest(format!(
                    "Unsupported post metadata field: {key}"
                )));
            }
        }
    }
    title_slug(&title, &slug)?;
    parent(
        &mut tx,
        Some(post),
        parent_id,
        &row.try_get::<String, _>("content_type")?,
    )
    .await?;
    if let Some(image) = image {
        media(&mut tx, image).await?
    }
    sqlx::query(
        "UPDATE posts SET title=?,slug=?,parent_id=?,featured_image_id=?,visibility=? WHERE id=?",
    )
    .bind(title)
    .bind(slug)
    .bind(parent_id)
    .bind(image)
    .bind(visibility)
    .bind(post)
    .execute(&mut *tx)
    .await?;
    if let Some(ids) = categories.as_deref() {
        replace_terms(&mut tx, assignment_entity, post, "category", ids).await?;
    }
    if let Some(ids) = tags.as_deref() {
        replace_terms(&mut tx, assignment_entity, post, "tag", ids).await?;
    }
    tx.commit().await?;
    detail(pool, post, false, "vi").await
}
/// Apply a publication or trash transition explicitly instead of accepting arbitrary status writes.
pub async fn transition(
    pool: &MySqlPool,
    post: u64,
    action: &str,
    actor: u64,
) -> Result<Value, AppError> {
    let mut tx = pool.begin().await?;
    lock_posts(&mut tx).await?;
    lock_post(&mut tx, post).await?;
    match action {
        "publish" => {
            sqlx::query("UPDATE posts SET status='published',published_at=UTC_TIMESTAMP(3) WHERE id=? AND deleted_at IS NULL").bind(post).execute(&mut *tx).await?;
            let kind: String = sqlx::query_scalar("SELECT content_type FROM posts WHERE id=?")
                .bind(post)
                .fetch_one(&mut *tx)
                .await?;
            let entity = if kind == "page" { "page" } else { "post" };
            let content: Option<(u64, u64)> = sqlx::query_as("SELECT id,version FROM contents WHERE entity_type=? AND relation_id=? AND language_code='vi' AND is_current=TRUE")
                .bind(entity).bind(post).fetch_optional(&mut *tx).await?;
            if let Some((content_id, version)) = content {
                sqlx::query("INSERT INTO content_publications(entity_type,relation_id,language_code,content_id,published_version,published_at,published_by) VALUES(?,?, 'vi',?,?,UTC_TIMESTAMP(3),?) ON DUPLICATE KEY UPDATE content_id=VALUES(content_id),published_version=VALUES(published_version),published_at=VALUES(published_at),published_by=VALUES(published_by)")
                    .bind(entity).bind(post).bind(content_id).bind(version).bind(actor).execute(&mut *tx).await?;
            }
        }
        "unpublish" => {
            sqlx::query("UPDATE posts SET status='draft' WHERE id=?")
                .bind(post)
                .execute(&mut *tx)
                .await?;
            sqlx::query(
                "DELETE FROM content_publications WHERE relation_id=? AND language_code='vi'",
            )
            .bind(post)
            .execute(&mut *tx)
            .await?;
        }
        "delete" => {
            sqlx::query("UPDATE posts SET deleted_at=UTC_TIMESTAMP(3) WHERE id=?")
                .bind(post)
                .execute(&mut *tx)
                .await?;
        }
        "restore" => {
            sqlx::query("UPDATE posts SET deleted_at=NULL,status='draft' WHERE id=?")
                .bind(post)
                .execute(&mut *tx)
                .await?;
        }
        _ => return Err(AppError::BadRequest("Invalid post transition".into())),
    }
    tx.commit().await?;
    detail(pool, post, false, "vi").await
}
/// Append one new version under the post row lock, avoiding duplicate current rows under concurrent writes.
pub async fn write(
    pool: &MySqlPool,
    entity: &str,
    post: u64,
    lang: &str,
    actor: u64,
    input: WriteContent,
) -> Result<Content, AppError> {
    let mut tx = pool.begin().await?;
    lock_owner(&mut tx, entity, post).await?;
    save_content(&mut tx, entity, post, lang, actor, input).await?;
    tx.commit().await?;
    content(pool, entity, post, lang, None).await
}
/// Restore an old version by copying it into a new version with optimistic concurrency protection.
pub async fn restore_version(
    pool: &MySqlPool,
    entity: &str,
    post: u64,
    lang: &str,
    version: u64,
    expected: u64,
    _actor: u64,
) -> Result<Content, AppError> {
    language(lang)?;
    if version == 0 {
        return Err(AppError::BadRequest(
            "Revision version must be positive".into(),
        ));
    }
    let mut tx = pool.begin().await?;
    lock_owner(&mut tx, entity, post).await?;
    let current: Option<u64> = sqlx::query_scalar("SELECT version FROM contents WHERE entity_type=? AND relation_id=? AND language_code=? AND is_current=TRUE FOR UPDATE")
        .bind(entity).bind(post).bind(lang).fetch_optional(&mut *tx).await?;
    if current.unwrap_or(0) != expected {
        return Err(AppError::Conflict(
            "Content version changed; reload before restoring".into(),
        ));
    }
    let target: Option<u64> = sqlx::query_scalar("SELECT version FROM contents WHERE entity_type=? AND relation_id=? AND language_code=? AND version=? FOR UPDATE")
        .bind(entity).bind(post).bind(lang).bind(version).fetch_optional(&mut *tx).await?;
    if target.is_none() {
        return Err(AppError::NotFound);
    }
    sqlx::query("UPDATE contents SET is_current=FALSE WHERE entity_type=? AND relation_id=? AND language_code=? AND is_current=TRUE")
        .bind(entity).bind(post).bind(lang).execute(&mut *tx).await?;
    sqlx::query("UPDATE contents SET is_current=TRUE WHERE entity_type=? AND relation_id=? AND language_code=? AND version=?")
        .bind(entity).bind(post).bind(lang).bind(version).execute(&mut *tx).await?;
    tx.commit().await?;
    content(pool, entity, post, lang, Some(version)).await
}
