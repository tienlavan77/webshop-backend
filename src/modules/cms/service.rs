//! Post/page persistence with publication filtering, hierarchy guards and immutable content updates.
use crate::{
    modules::accounts::dto::{Page, PageInfo},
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
}
/// Explicit content SQL projection shared by version list/detail paths.
const CONTENT: &str = "CAST(id AS CHAR) AS id,entity_type,CAST(relation_id AS CHAR) AS relation_id,language_code,excerpt,body,body_format,content_hash,word_count,reading_time_seconds,version,is_current,CAST(created_by AS CHAR) AS created_by,change_note";
/// Metadata JSON excludes source mapping and only exposes fields appropriate to the editorial resource.
const POST: &str = "JSON_OBJECT('id',CAST(id AS CHAR),'content_type',content_type,'author_id',CAST(author_id AS CHAR),'parent_id',CAST(parent_id AS CHAR),'title',title,'slug',slug,'featured_image_id',CAST(featured_image_id AS CHAR),'status',status,'visibility',visibility,'published_at',DATE_FORMAT(published_at,'%Y-%m-%dT%H:%i:%s.%fZ'),'deleted_at',DATE_FORMAT(deleted_at,'%Y-%m-%dT%H:%i:%s.%fZ'),'updated_at',DATE_FORMAT(updated_at,'%Y-%m-%dT%H:%i:%s.%fZ'))";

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
    let (hash, words, seconds) = metrics(input.body.as_deref().unwrap_or(""));
    sqlx::query("UPDATE contents SET is_current=FALSE WHERE entity_type=? AND relation_id=? AND language_code=? AND is_current=TRUE").bind(entity).bind(post).bind(lang).execute(&mut *connection).await?;
    sqlx::query("INSERT INTO contents(entity_type,relation_id,language_code,excerpt,body,body_format,content_hash,word_count,reading_time_seconds,version,is_current,created_by,change_note) VALUES(?,?,?,?,?, 'html',?,?,?,?,TRUE,?,?)")
        .bind(entity).bind(post).bind(lang).bind(input.excerpt).bind(input.body).bind(hash).bind(words).bind(seconds).bind(next).bind(actor).bind(input.change_note).execute(&mut *connection).await?;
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
        "SELECT COUNT(*) FROM posts WHERE {predicate} AND (? IS NULL OR (CASE WHEN content_type='article' THEN 'post' ELSE content_type END)=?) AND (? IS NULL OR status=?)"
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
        .fetch_one(pool)
        .await?;
    let sql = format!(
        "SELECT {POST} FROM posts WHERE {predicate} AND (? IS NULL OR (CASE WHEN content_type='article' THEN 'post' ELSE content_type END)=?) AND (? IS NULL OR status=?) ORDER BY id DESC LIMIT ? OFFSET ?"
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
    value["content"] = match content(pool, "post", post, lang, None).await {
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
    let post=sqlx::query("INSERT INTO posts(content_type,author_id,parent_id,title,slug,featured_image_id,status,visibility) VALUES(?,?,?,?,?,?,'draft','public')")
        .bind(input.content_type).bind(actor).bind(parent_id).bind(input.title).bind(input.slug).bind(image).execute(&mut *tx).await?.last_insert_id();
    save_content(
        &mut tx,
        "post",
        post,
        lang,
        actor,
        WriteContent {
            expected_version: 0,
            excerpt: input.excerpt,
            body: input.body,
            change_note: Some("Initial content".into()),
        },
    )
    .await?;
    tx.commit().await?;
    detail(pool, post, false, lang).await
}
/// Patch explicit metadata fields and protect source IDs, content and publication transitions.
pub async fn patch(pool: &MySqlPool, post: u64, input: Value) -> Result<Value, AppError> {
    let object = input
        .as_object()
        .filter(|v| !v.is_empty())
        .ok_or_else(|| AppError::BadRequest("Expected nonempty metadata object".into()))?;
    let mut tx = pool.begin().await?;
    lock_posts(&mut tx).await?;
    lock_post(&mut tx, post).await?;
    let row=sqlx::query("SELECT content_type,title,slug,parent_id,visibility,featured_image_id FROM posts WHERE id=?").bind(post).fetch_one(&mut *tx).await?;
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
    tx.commit().await?;
    detail(pool, post, false, "vi").await
}
/// Apply a publication or trash transition explicitly instead of accepting arbitrary status writes.
pub async fn transition(pool: &MySqlPool, post: u64, action: &str) -> Result<Value, AppError> {
    let mut tx = pool.begin().await?;
    lock_posts(&mut tx).await?;
    lock_post(&mut tx, post).await?;
    match action {
        "publish" => {
            sqlx::query("UPDATE posts SET status='published',published_at=UTC_TIMESTAMP(3) WHERE id=? AND deleted_at IS NULL").bind(post).execute(&mut *tx).await?;
        }
        "unpublish" => {
            sqlx::query("UPDATE posts SET status='draft' WHERE id=?")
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
    actor: u64,
) -> Result<Content, AppError> {
    let original = content(pool, entity, post, lang, Some(version)).await?;
    write(
        pool,
        entity,
        post,
        lang,
        actor,
        WriteContent {
            expected_version: expected,
            excerpt: original.excerpt,
            body: original.body,
            change_note: Some(format!("Restored from version {version}")),
        },
    )
    .await
}
