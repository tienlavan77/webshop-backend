//! Consolidated content_seo HTTP APIs validate entity visibility and preserve importer-owned source fields.
use crate::shared::http::Payload;
use crate::{
    app_state::AppState,
    modules::{
        accounts::{
            dto::{Page, PageInfo, Pagination},
            repository::decode,
            service::permission,
        },
        auth::middleware::{AuthenticatedUser, authenticate_with_app_state},
    },
    shared::error::AppError,
};
use axum::{
    Extension, Json, Router,
    extract::{Path, Query, State},
    http::StatusCode,
    middleware,
    routing::get,
};
use serde_json::Value;
use sqlx::{MySql, MySqlConnection, MySqlPool, QueryBuilder};

/// Only operational SEO columns can be changed by administrators.
const FIELDS: &[&str] = &[
    "meta_title",
    "meta_description",
    "focus_keywords",
    "canonical_url",
    "robots",
    "advanced_robots",
    "og_title",
    "og_description",
    "og_image_id",
    "og_image_url",
    "twitter_card",
    "twitter_title",
    "twitter_description",
    "twitter_image_id",
    "twitter_image_url",
    "schema_data",
];
/// Structured fields are JSON, not a generic key/value metadata table.
const JSON_FIELDS: &[&str] = &["focus_keywords", "robots", "advanced_robots", "schema_data"];

/// Mount shared blog/shop SEO routes behind permission checks while exposing public-safe metadata separately.
pub fn routes(state: AppState) -> Router<AppState> {
    let admin = Router::new()
        .route("/api/admin/seo", get(list))
        .route(
            "/api/admin/seo/{kind}/{id}/{language}",
            get(detail).put(upsert).delete(delete),
        )
        .route_layer(middleware::from_fn_with_state(
            state,
            authenticate_with_app_state,
        ));
    Router::new()
        .merge(admin)
        .route("/api/seo/{kind}/{id}/{language}", get(public))
}
/// Resolve a bounded, allow-listed polymorphic entity table.
fn table(kind: &str) -> Result<&'static str, AppError> {
    match kind {
        "post" => Ok("posts"),
        "product" => Ok("products"),
        "term" => Ok("terms"),
        _ => Err(AppError::BadRequest("Invalid SEO entity_type".into())),
    }
}
/// Validate entity existence/status on the same connection used for writes; missing shop tables are treated as absent resources.
async fn entity(
    connection: &mut MySqlConnection,
    kind: &str,
    id: u64,
    public: bool,
) -> Result<(), AppError> {
    let table = table(kind)?;
    if kind == "product" {
        let present:i64=sqlx::query_scalar("SELECT COUNT(*) FROM information_schema.tables WHERE table_schema=DATABASE() AND table_name='products'").fetch_one(&mut *connection).await?;
        if present == 0 {
            return Err(AppError::NotFound);
        }
    }
    let predicate = match (kind, public) {
        ("post", true) => {
            "AND deleted_at IS NULL AND status='published' AND visibility='public' AND published_at<=UTC_TIMESTAMP(3)"
        }
        ("product", true) => {
            "AND deleted_at IS NULL AND status='published' AND visibility='visible'"
        }
        ("term", true) => "AND status='active'",
        ("term", false) => "",
        _ => "AND deleted_at IS NULL",
    };
    let found: Option<u64> = sqlx::query_scalar(&format!(
        "SELECT id FROM {table} WHERE id=? {predicate} FOR UPDATE"
    ))
    .bind(id)
    .fetch_optional(connection)
    .await?;
    found.ok_or(AppError::NotFound).map(|_| ())
}
/// Construct a fixed SEO projection that excludes source_metadata and import identifiers.
fn projection() -> String {
    let mut fields = vec![
        "'id',CAST(id AS CHAR)".into(),
        "'entity_type',entity_type".into(),
        "'relation_id',CAST(relation_id AS CHAR)".into(),
        "'language_code',language_code".into(),
    ];
    for field in FIELDS {
        fields.push(if field.ends_with("_id") {
            format!("'{field}',CAST({field} AS CHAR)")
        } else {
            format!("'{field}',{field}")
        });
    }
    format!(
        "CAST(JSON_OBJECT({}) AS CHAR CHARACTER SET utf8mb4)",
        fields.join(",")
    )
}
/// Decode the typed SEO document, including JSON columns MariaDB may expose as nested strings.
fn document(text: String) -> Result<Value, AppError> {
    let mut value = decode(text)?;
    for field in JSON_FIELDS {
        if let Some(raw) = value[field].as_str() {
            value[field] = serde_json::from_str(raw)
                .map_err(|e| AppError::InternalServerError(format!("Invalid SEO JSON: {e}")))?
        }
    }
    Ok(value)
}
/// Read metadata only after checking the target entity's current visibility.
async fn read(
    pool: &MySqlPool,
    kind: &str,
    id: u64,
    language: &str,
    public: bool,
) -> Result<Value, AppError> {
    if language.is_empty()
        || language.len() > 10
        || !language
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
    {
        return Err(AppError::BadRequest("Invalid language".into()));
    }
    let mut tx = pool.begin().await?;
    entity(&mut tx, kind, id, public).await?;
    let text: Option<String> = sqlx::query_scalar(&format!(
        "SELECT {} FROM content_seo WHERE entity_type=? AND relation_id=? AND language_code=?",
        projection()
    ))
    .bind(kind)
    .bind(id)
    .bind(language)
    .fetch_optional(&mut *tx)
    .await?;
    tx.commit().await?;
    document(text.ok_or(AppError::NotFound)?)
}
/// Return only public entity metadata; drafts/private/deleted records are inaccessible.
async fn public(
    State(state): State<AppState>,
    Path((kind, id, language)): Path<(String, u64, String)>,
) -> Result<Json<Value>, AppError> {
    Ok(Json(read(&state.db, &kind, id, &language, true).await?))
}
/// Read consolidated SEO data through the existing seo.manage permission.
async fn detail(
    State(state): State<AppState>,
    Extension(actor): Extension<AuthenticatedUser>,
    Path((kind, id, language)): Path<(String, u64, String)>,
) -> Result<Json<Value>, AppError> {
    permission(&state.db, &actor, "seo.manage").await?;
    Ok(Json(read(&state.db, &kind, id, &language, false).await?))
}
/// List bounded SEO metadata for administration without leaking importer source data.
async fn list(
    State(state): State<AppState>,
    Extension(actor): Extension<AuthenticatedUser>,
    Query(page): Query<Pagination>,
) -> Result<Json<Page>, AppError> {
    permission(&state.db, &actor, "seo.manage").await?;
    let (page, size, offset) = page.bounds()?;
    let total: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM content_seo")
        .fetch_one(&state.db)
        .await?;
    let rows: Vec<String> = sqlx::query_scalar(&format!(
        "SELECT {} FROM content_seo ORDER BY id DESC LIMIT ? OFFSET ?",
        projection()
    ))
    .bind(size)
    .bind(offset)
    .fetch_all(&state.db)
    .await?;
    Ok(Json(Page {
        items: rows.into_iter().map(document).collect::<Result<_, _>>()?,
        pagination: PageInfo {
            page,
            per_page: size,
            total: total as u64,
        },
    }))
}
/// Validate all requested fields, URLs and media references, then upsert operational SEO while retaining source audits.
async fn upsert(
    State(state): State<AppState>,
    Extension(actor): Extension<AuthenticatedUser>,
    Path((kind, id, language)): Path<(String, u64, String)>,
    Payload(value): Payload<Value>,
) -> Result<Json<Value>, AppError> {
    permission(&state.db, &actor, "seo.manage").await?;
    table(&kind)?;
    if language.is_empty()
        || language.len() > 10
        || !language
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
    {
        return Err(AppError::BadRequest("Invalid language".into()));
    }
    let object = value
        .as_object()
        .filter(|o| !o.is_empty())
        .ok_or_else(|| AppError::BadRequest("Expected nonempty SEO object".into()))?;
    if value.to_string().len() > 100_000 {
        return Err(AppError::BadRequest("SEO document is too large".into()));
    }
    let mut tx = state.db.begin().await?;
    entity(&mut tx, &kind, id, false).await?;
    for (key, value) in object {
        if !FIELDS.contains(&key.as_str()) {
            return Err(AppError::BadRequest(format!(
                "Unsupported SEO field: {key}"
            )));
        }
        if value.is_null() {
            continue;
        }
        if JSON_FIELDS.contains(&key.as_str()) {
            if !value.is_array() && !value.is_object() {
                return Err(AppError::BadRequest(format!(
                    "{key} must be JSON object/array or null"
                )));
            }
        } else {
            let text = value
                .as_str()
                .ok_or_else(|| AppError::BadRequest(format!("{key} must be a string or null")))?;
            if text.len() > 65535 || text.contains('\0') {
                return Err(AppError::BadRequest("Invalid SEO field length".into()));
            }
            if key == "twitter_card" && text.chars().count() > 30 {
                return Err(AppError::BadRequest("Invalid twitter_card".into()));
            }
            if key.ends_with("_id") {
                let media = text
                    .parse::<u64>()
                    .ok()
                    .filter(|id| *id > 0)
                    .ok_or_else(|| AppError::BadRequest("Invalid media ID".into()))?;
                let found: Option<u64> = sqlx::query_scalar(
                    "SELECT id FROM media_files WHERE id=? AND deleted_at IS NULL FOR UPDATE",
                )
                .bind(media)
                .fetch_optional(&mut *tx)
                .await?;
                if found.is_none() {
                    return Err(AppError::BadRequest("SEO media does not exist".into()));
                }
            }
            if key.ends_with("_url") {
                let url = url::Url::parse(text)
                    .map_err(|_| AppError::BadRequest("Invalid SEO URL".into()))?;
                if !matches!(url.scheme(), "https" | "http")
                    || url.host_str().is_none()
                    || !url.username().is_empty()
                    || url.password().is_some()
                {
                    return Err(AppError::BadRequest("Invalid SEO URL".into()));
                }
            }
        }
    }
    sqlx::query("INSERT INTO content_seo(entity_type,relation_id,language_code) VALUES(?,?,?) ON DUPLICATE KEY UPDATE relation_id=VALUES(relation_id)").bind(&kind).bind(id).bind(&language).execute(&mut *tx).await?;
    let mut query = QueryBuilder::<MySql>::new("UPDATE content_seo SET ");
    let mut pairs = query.separated(",");
    for (key, value) in object {
        pairs.push(format!("`{key}`="));
        pairs.push_bind_unseparated(if value.is_null() {
            None
        } else if JSON_FIELDS.contains(&key.as_str()) {
            Some(value.to_string())
        } else {
            value.as_str().map(str::to_owned)
        });
    }
    query
        .push(" WHERE entity_type=")
        .push_bind(&kind)
        .push(" AND relation_id=")
        .push_bind(id)
        .push(" AND language_code=")
        .push_bind(&language);
    query.build().execute(&mut *tx).await?;
    tx.commit().await?;
    Ok(Json(read(&state.db, &kind, id, &language, false).await?))
}
/// Clear operational SEO fields while retaining imported source metadata and mapping identifiers for audit.
async fn delete(
    State(state): State<AppState>,
    Extension(actor): Extension<AuthenticatedUser>,
    Path((kind, id, language)): Path<(String, u64, String)>,
) -> Result<StatusCode, AppError> {
    permission(&state.db, &actor, "seo.manage").await?;
    let mut tx = state.db.begin().await?;
    entity(&mut tx, &kind, id, false).await?;
    let found:Option<u64>=sqlx::query_scalar("SELECT id FROM content_seo WHERE entity_type=? AND relation_id=? AND language_code=? FOR UPDATE").bind(&kind).bind(id).bind(&language).fetch_optional(&mut *tx).await?;
    let row = found.ok_or(AppError::NotFound)?;
    let updates = FIELDS
        .iter()
        .map(|field| format!("`{field}`=NULL"))
        .collect::<Vec<_>>()
        .join(",");
    sqlx::query(&format!("UPDATE content_seo SET {updates} WHERE id=?"))
        .bind(row)
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    Ok(StatusCode::NO_CONTENT)
}
