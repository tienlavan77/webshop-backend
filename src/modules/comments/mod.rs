//! Authenticated comments and moderation APIs preserve author ownership and hide private contact metadata.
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
use serde::Deserialize;
use serde_json::Value;
use sqlx::MySqlPool;

/// Comment content is plaintext; authenticated identity replaces client-supplied author fields.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Comment {
    pub content: String,
    pub parent_id: Option<String>,
}
/// Moderation only changes a supported state; author identity and source mappings are immutable.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Moderation {
    pub status: String,
}
/// Public-safe projection deliberately excludes author_email/IP/user-agent and source metadata.
const COMMENT: &str = "JSON_OBJECT('id',CAST(id AS CHAR),'entity_type',entity_type,'relation_id',CAST(relation_id AS CHAR),'author_id',CAST(author_id AS CHAR),'author_name',author_name,'parent_id',CAST(parent_id AS CHAR),'content',content,'comment_type',comment_type,'status',status,'created_at',DATE_FORMAT(created_at,'%Y-%m-%dT%H:%i:%s.%fZ'))";

/// Mount public approved comments and authenticated self-service/moderation endpoints.
pub fn routes(state: AppState) -> Router<AppState> {
    let protected = Router::new()
        .route("/api/posts/{id}/comments", axum::routing::post(create))
        .route(
            "/api/me/comments/{id}",
            get(own).patch(patch_own).delete(delete_own),
        )
        .route("/api/admin/comments", get(list))
        .route(
            "/api/admin/comments/{id}/metadata",
            get(metadata).patch(patch_metadata),
        )
        .route(
            "/api/admin/comments/{id}",
            get(detail).patch(moderate).delete(delete_admin),
        )
        .route_layer(middleware::from_fn_with_state(
            state,
            authenticate_with_app_state,
        ));
    Router::new()
        .merge(protected)
        .route("/api/posts/{id}/comments", get(public))
}
/// Read one comment without disclosing private source/contact fields.
async fn read(pool: &MySqlPool, id: u64) -> Result<Value, AppError> {
    let row: Option<String> =
        sqlx::query_scalar(&format!("SELECT {COMMENT} FROM comments WHERE id=?"))
            .bind(id)
            .fetch_optional(pool)
            .await?;
    decode(row.ok_or(AppError::NotFound)?)
}
/// Read an approved comment page only when its post is currently public.
async fn public(
    State(state): State<AppState>,
    Path(id): Path<u64>,
    Query(page): Query<Pagination>,
) -> Result<Json<Page>, AppError> {
    let exists:Option<u64>=sqlx::query_scalar("SELECT id FROM posts WHERE id=? AND content_type IN ('post','article') AND deleted_at IS NULL AND status='published' AND visibility='public' AND published_at<=UTC_TIMESTAMP(3)").bind(id).fetch_optional(&state.db).await?;
    if exists.is_none() {
        return Err(AppError::NotFound);
    }
    let (page, size, offset) = page.bounds()?;
    let total:i64=sqlx::query_scalar("SELECT COUNT(*) FROM comments WHERE entity_type='post' AND relation_id=? AND status='approved'").bind(id).fetch_one(&state.db).await?;
    let rows:Vec<String>=sqlx::query_scalar(&format!("SELECT {COMMENT} FROM comments WHERE entity_type='post' AND relation_id=? AND status='approved' ORDER BY id LIMIT ? OFFSET ?")).bind(id).bind(size).bind(offset).fetch_all(&state.db).await?;
    Ok(Json(Page {
        items: rows.into_iter().map(decode).collect::<Result<_, _>>()?,
        pagination: PageInfo {
            page,
            per_page: size,
            total: total as u64,
        },
    }))
}
/// Validate bounded plain text; rendering clients must escape it instead of treating it as HTML.
fn content(text: &str) -> Result<(), AppError> {
    if text.trim().is_empty() || text.len() > 16000 || text.contains('\0') {
        return Err(AppError::BadRequest(
            "Comment must contain 1..16000 bytes".into(),
        ));
    }
    Ok(())
}
/// Create a pending comment for an authenticated account only when comments are enabled.
async fn create(
    State(state): State<AppState>,
    Extension(actor): Extension<AuthenticatedUser>,
    Path(id): Path<u64>,
    Payload(input): Payload<Comment>,
) -> Result<(StatusCode, Json<Value>), AppError> {
    content(&input.content)?;
    let enabled: Option<String> = sqlx::query_scalar(
        "SELECT CAST(data AS CHAR) FROM settings WHERE `key`='comments.enabled'",
    )
    .fetch_optional(&state.db)
    .await?;
    if enabled.as_deref() != Some("true") {
        return Err(AppError::Forbidden);
    }
    let parent = input
        .parent_id
        .as_deref()
        .map(|s| {
            s.parse::<u64>()
                .ok()
                .filter(|id| *id > 0)
                .ok_or_else(|| AppError::BadRequest("Invalid parent_id".into()))
        })
        .transpose()?;
    let mut tx = state.db.begin().await?;
    // Parent user lock serializes per-user rate checks across processes.
    super::accounts::repository::lock_user(&mut tx, actor.id).await?;
    let recent:i64=sqlx::query_scalar("SELECT COUNT(*) FROM comments WHERE author_id=? AND created_at>UTC_TIMESTAMP(3)-INTERVAL 1 MINUTE").bind(actor.id).fetch_one(&mut *tx).await?;
    if recent >= 5 {
        return Err(AppError::Conflict(
            "Comment rate limit reached; retry later".into(),
        ));
    }
    let found:Option<u64>=sqlx::query_scalar("SELECT id FROM posts WHERE id=? AND content_type IN ('post','article') AND deleted_at IS NULL AND status='published' AND visibility='public' AND published_at<=UTC_TIMESTAMP(3) FOR UPDATE").bind(id).fetch_optional(&mut *tx).await?;
    if found.is_none() {
        return Err(AppError::NotFound);
    }
    if let Some(parent) = parent {
        let found:Option<u64>=sqlx::query_scalar("SELECT id FROM comments WHERE id=? AND entity_type='post' AND relation_id=? AND status='approved' FOR UPDATE").bind(parent).bind(id).fetch_optional(&mut *tx).await?;
        if found.is_none() {
            return Err(AppError::BadRequest(
                "Reply parent must be an approved comment on this post".into(),
            ));
        }
    }
    let comment=sqlx::query("INSERT INTO comments(entity_type,relation_id,author_id,author_name,author_email,parent_id,content,comment_type,status,created_at,updated_at) VALUES('post',?,?,?,?,?,?,'comment','pending',UTC_TIMESTAMP(3),UTC_TIMESTAMP(3))")
        .bind(id).bind(actor.id).bind(actor.username).bind(actor.email).bind(parent).bind(input.content).execute(&mut *tx).await?.last_insert_id();
    tx.commit().await?;
    Ok((StatusCode::CREATED, Json(read(&state.db, comment).await?)))
}
/// Read only a comment authored by the authenticated account.
async fn own(
    State(state): State<AppState>,
    Extension(actor): Extension<AuthenticatedUser>,
    Path(id): Path<u64>,
) -> Result<Json<Value>, AppError> {
    let value = read(&state.db, id).await?;
    if value["author_id"] != actor.id.to_string() {
        return Err(AppError::NotFound);
    }
    Ok(Json(value))
}
/// Update only the author's content and send the edited text back to moderation.
async fn patch_own(
    State(state): State<AppState>,
    Extension(actor): Extension<AuthenticatedUser>,
    Path(id): Path<u64>,
    Payload(input): Payload<Comment>,
) -> Result<Json<Value>, AppError> {
    content(&input.content)?;
    if input.parent_id.is_some() {
        return Err(AppError::BadRequest("Comment parent is immutable".into()));
    }
    let mut tx = state.db.begin().await?;
    let found:Option<u64>=sqlx::query_scalar("SELECT id FROM comments WHERE id=? AND author_id=? AND status IN ('pending','approved') FOR UPDATE").bind(id).bind(actor.id).fetch_optional(&mut *tx).await?;
    if found.is_none() {
        return Err(AppError::NotFound);
    }
    sqlx::query(
        "UPDATE comments SET content=?,status='pending',updated_at=UTC_TIMESTAMP(3) WHERE id=?",
    )
    .bind(input.content)
    .bind(id)
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(Json(read(&state.db, id).await?))
}
/// Soft-delete a self-owned comment without deleting reply trees or source audit mappings.
async fn delete_own(
    State(state): State<AppState>,
    Extension(actor): Extension<AuthenticatedUser>,
    Path(id): Path<u64>,
) -> Result<StatusCode, AppError> {
    let mut tx = state.db.begin().await?;
    let found: Option<u64> =
        sqlx::query_scalar("SELECT id FROM comments WHERE id=? AND author_id=? FOR UPDATE")
            .bind(id)
            .bind(actor.id)
            .fetch_optional(&mut *tx)
            .await?;
    if found.is_none() {
        return Err(AppError::NotFound);
    }
    sqlx::query("UPDATE comments SET status='trash',updated_at=UTC_TIMESTAMP(3) WHERE id=?")
        .bind(id)
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    Ok(StatusCode::NO_CONTENT)
}
/// List comments for moderation without exposing email/IP through a generic SELECT * serializer.
async fn list(
    State(state): State<AppState>,
    Extension(actor): Extension<AuthenticatedUser>,
    Query(page): Query<Pagination>,
) -> Result<Json<Page>, AppError> {
    permission(&state.db, &actor, "comments.manage").await?;
    let (page, size, offset) = page.bounds()?;
    let total: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM comments")
        .fetch_one(&state.db)
        .await?;
    let rows: Vec<String> = sqlx::query_scalar(&format!(
        "SELECT {COMMENT} FROM comments ORDER BY id DESC LIMIT ? OFFSET ?"
    ))
    .bind(size)
    .bind(offset)
    .fetch_all(&state.db)
    .await?;
    Ok(Json(Page {
        items: rows.into_iter().map(decode).collect::<Result<_, _>>()?,
        pagination: PageInfo {
            page,
            per_page: size,
            total: total as u64,
        },
    }))
}
/// Read a comment for moderation.
async fn detail(
    State(state): State<AppState>,
    Extension(actor): Extension<AuthenticatedUser>,
    Path(id): Path<u64>,
) -> Result<Json<Value>, AppError> {
    permission(&state.db, &actor, "comments.manage").await?;
    Ok(Json(read(&state.db, id).await?))
}
/// Change moderation state without allowing author reassignment or reply reparenting.
async fn moderate(
    State(state): State<AppState>,
    Extension(actor): Extension<AuthenticatedUser>,
    Path(id): Path<u64>,
    Payload(input): Payload<Moderation>,
) -> Result<Json<Value>, AppError> {
    permission(&state.db, &actor, "comments.manage").await?;
    if !matches!(
        input.status.as_str(),
        "pending" | "approved" | "spam" | "trash"
    ) {
        return Err(AppError::BadRequest("Invalid moderation state".into()));
    }
    let mut tx = state.db.begin().await?;
    let found: Option<u64> = sqlx::query_scalar("SELECT id FROM comments WHERE id=? FOR UPDATE")
        .bind(id)
        .fetch_optional(&mut *tx)
        .await?;
    if found.is_none() {
        return Err(AppError::NotFound);
    }
    sqlx::query("UPDATE comments SET status=?,updated_at=UTC_TIMESTAMP(3) WHERE id=?")
        .bind(input.status)
        .bind(id)
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    Ok(Json(read(&state.db, id).await?))
}
/// Move a moderated comment to trash without removing replies.
async fn delete_admin(
    State(state): State<AppState>,
    Extension(actor): Extension<AuthenticatedUser>,
    Path(id): Path<u64>,
) -> Result<StatusCode, AppError> {
    permission(&state.db, &actor, "comments.manage").await?;
    let mut tx = state.db.begin().await?;
    let found: Option<u64> = sqlx::query_scalar("SELECT id FROM comments WHERE id=? FOR UPDATE")
        .bind(id)
        .fetch_optional(&mut *tx)
        .await?;
    if found.is_none() {
        return Err(AppError::NotFound);
    }
    sqlx::query("UPDATE comments SET status='trash',updated_at=UTC_TIMESTAMP(3) WHERE id=?")
        .bind(id)
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    Ok(StatusCode::NO_CONTENT)
}

/// Read the operational metadata allow-list without exposing legacy plugin PII or anti-spam payloads.
async fn metadata(
    State(state): State<AppState>,
    Extension(actor): Extension<AuthenticatedUser>,
    Path(id): Path<u64>,
) -> Result<Json<Value>, AppError> {
    permission(&state.db, &actor, "comments.manage").await?;
    read(&state.db, id).await?;
    let text:Option<String>=sqlx::query_scalar("SELECT meta_value FROM comment_metadata WHERE comment_id=? AND meta_key='moderation_reason'").bind(id).fetch_optional(&state.db).await?;
    Ok(Json(serde_json::json!({"moderation_reason":text})))
}
/// Upsert only an operational moderation reason, preserving imported metadata and plugin audit keys.
async fn patch_metadata(
    State(state): State<AppState>,
    Extension(actor): Extension<AuthenticatedUser>,
    Path(id): Path<u64>,
    Payload(input): Payload<Value>,
) -> Result<Json<Value>, AppError> {
    permission(&state.db, &actor, "comments.manage").await?;
    let object = input
        .as_object()
        .filter(|o| o.len() == 1 && o.contains_key("moderation_reason"))
        .ok_or_else(|| AppError::BadRequest("Only moderation_reason is editable".into()))?;
    let value = &object["moderation_reason"];
    if !value.is_null() && !value.as_str().is_some_and(|v| v.len() <= 4000) {
        return Err(AppError::BadRequest(
            "Expected bounded string or null".into(),
        ));
    }
    let mut tx = state.db.begin().await?;
    let found: Option<u64> = sqlx::query_scalar("SELECT id FROM comments WHERE id=? FOR UPDATE")
        .bind(id)
        .fetch_optional(&mut *tx)
        .await?;
    if found.is_none() {
        return Err(AppError::NotFound);
    }
    sqlx::query("INSERT INTO comment_metadata(comment_id,meta_key,meta_value,value_type) VALUES(?,'moderation_reason',?,'string') ON DUPLICATE KEY UPDATE meta_value=VALUES(meta_value)").bind(id).bind(value.as_str()).execute(&mut *tx).await?;
    tx.commit().await?;
    Ok(Json(input))
}
