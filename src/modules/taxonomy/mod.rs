//! Terms and assignment APIs shared by CMS and shop with serialized hierarchy changes.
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
use serde_json::{Value, json};
use sqlx::{MySqlConnection, MySqlPool, Row};

/// Complete metadata for creating/replacing a term, excluding source mapping identifiers.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Term {
    pub term_type: String,
    pub name: String,
    pub slug: String,
    pub parent_id: Option<String>,
    pub featured_image_id: Option<String>,
    pub status: Option<String>,
}
/// Explicit term assignment replacement uses stable ID strings.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Assignments {
    pub term_ids: Vec<String>,
}
/// Public collection filters; all values remain bound parameters.
#[derive(Deserialize, Default)]
#[serde(deny_unknown_fields)]
pub struct Filter {
    pub page: Option<u64>,
    pub per_page: Option<u64>,
    pub term_type: Option<String>,
    pub parent_id: Option<String>,
}
/// Fixed projection does not expose WordPress source mapping fields to public consumers.
const TERM: &str = "JSON_OBJECT('id',CAST(id AS CHAR),'term_type',term_type,'name',name,'slug',slug,'parent_id',CAST(parent_id AS CHAR),'featured_image_id',CAST(featured_image_id AS CHAR),'status',status)";

/// Build public reads and permission-checked administrative taxonomy endpoints.
pub fn routes(state: AppState) -> Router<AppState> {
    let admin = Router::new()
        .route("/api/admin/terms", get(admin_list).post(create))
        .route(
            "/api/admin/terms/{id}",
            get(admin_detail).put(replace).delete(delete),
        )
        .route(
            "/api/admin/posts/{id}/terms",
            get(post_terms).put(assign_post),
        )
        .route_layer(middleware::from_fn_with_state(
            state,
            authenticate_with_app_state,
        ));
    Router::new()
        .merge(admin)
        .route("/api/terms", get(public_list))
        .route("/api/terms/{id}", get(public_detail))
}
/// Mount product term relations only when the shop schema is installed.
pub fn shop_routes(state: AppState) -> Router<AppState> {
    Router::new()
        .route(
            "/api/admin/products/{id}/terms",
            get(product_terms).put(assign_product),
        )
        .route_layer(middleware::from_fn_with_state(
            state,
            authenticate_with_app_state,
        ))
}

/// Parse taxonomy owner IDs consistently across parent/image/assignment contracts.
fn identifier(value: &str) -> Result<u64, AppError> {
    value
        .parse::<u64>()
        .ok()
        .filter(|v| *v > 0)
        .ok_or_else(|| AppError::BadRequest("ID must be a positive numeric string".into()))
}
/// List filtered terms with deterministic pages and public active-status visibility.
async fn list(pool: &MySqlPool, filter: Filter, public: bool) -> Result<Page, AppError> {
    let (page, size, offset) = Pagination {
        page: filter.page,
        per_page: filter.per_page,
    }
    .bounds()?;
    let parent = filter.parent_id.as_deref().map(identifier).transpose()?;
    let predicate = if public { "status='active'" } else { "1=1" };
    let total:i64=sqlx::query_scalar(&format!("SELECT COUNT(*) FROM terms WHERE {predicate} AND (? IS NULL OR term_type=?) AND (? IS NULL OR parent_id=?)"))
        .bind(&filter.term_type).bind(&filter.term_type).bind(parent).bind(parent).fetch_one(pool).await?;
    let rows:Vec<String>=sqlx::query_scalar(&format!("SELECT {TERM} FROM terms WHERE {predicate} AND (? IS NULL OR term_type=?) AND (? IS NULL OR parent_id=?) ORDER BY id LIMIT ? OFFSET ?"))
        .bind(&filter.term_type).bind(&filter.term_type).bind(parent).bind(parent).bind(size).bind(offset).fetch_all(pool).await?;
    Ok(Page {
        items: rows.into_iter().map(decode).collect::<Result<_, _>>()?,
        pagination: PageInfo {
            page,
            per_page: size,
            total: total as u64,
        },
    })
}
/// Read one term under its visibility predicate.
async fn detail(pool: &MySqlPool, id: u64, public: bool) -> Result<Value, AppError> {
    let predicate = if public { "AND status='active'" } else { "" };
    let row: Option<String> =
        sqlx::query_scalar(&format!("SELECT {TERM} FROM terms WHERE id=? {predicate}"))
            .bind(id)
            .fetch_optional(pool)
            .await?;
    decode(row.ok_or(AppError::NotFound)?)
}
/// Serialize hierarchy writers by locking the seeded admin role before term rows.
async fn guard(connection: &mut MySqlConnection) -> Result<(), AppError> {
    let found: Option<u64> =
        sqlx::query_scalar("SELECT id FROM roles WHERE role_key='admin' FOR UPDATE")
            .fetch_optional(&mut *connection)
            .await?;
    if found.is_none() {
        return Err(AppError::InternalServerError(
            "Hierarchy guard missing".into(),
        ));
    }
    Ok(())
}
/// Validate a term's parent chain and same-taxonomy ownership under the hierarchy guard.
async fn parent(
    connection: &mut MySqlConnection,
    id: Option<u64>,
    next: Option<u64>,
    kind: &str,
) -> Result<(), AppError> {
    let mut next = next;
    let mut seen = std::collections::BTreeSet::new();
    while let Some(parent) = next {
        if Some(parent) == id || !seen.insert(parent) {
            return Err(AppError::Conflict("Term parent cycle".into()));
        }
        let row = sqlx::query("SELECT parent_id,term_type FROM terms WHERE id=? FOR UPDATE")
            .bind(parent)
            .fetch_optional(&mut *connection)
            .await?
            .ok_or_else(|| AppError::BadRequest("Parent term does not exist".into()))?;
        if row.try_get::<String, _>("term_type")? != kind {
            return Err(AppError::BadRequest(
                "Parent term must have the same type".into(),
            ));
        }
        next = row.try_get("parent_id")?;
        if seen.len() > 1000 {
            return Err(AppError::BadRequest("Hierarchy is too deep".into()));
        }
    }
    Ok(())
}
/// Create or replace validated term metadata without silently changing its taxonomy type.
async fn write(pool: &MySqlPool, id: Option<u64>, term: Term) -> Result<Value, AppError> {
    if !matches!(
        term.term_type.as_str(),
        "category" | "tag" | "product_category" | "product_tag"
    ) || term.name.trim().is_empty()
        || term.name.chars().count() > 200
        || term.slug.is_empty()
        || term.slug.chars().count() > 200
        || term
            .slug
            .chars()
            .any(|c| c.is_whitespace() || c.is_control() || matches!(c, '/' | '?' | '#'))
    {
        return Err(AppError::BadRequest("Invalid term type/name/slug".into()));
    }
    let status = term.status.as_deref().unwrap_or("active");
    if !matches!(status, "active" | "inactive") {
        return Err(AppError::BadRequest("Invalid term status".into()));
    }
    let parent_id = term.parent_id.as_deref().map(identifier).transpose()?;
    let image = term
        .featured_image_id
        .as_deref()
        .map(identifier)
        .transpose()?;
    let mut tx = pool.begin().await?;
    guard(&mut tx).await?;
    if let Some(id) = id {
        let kind: Option<String> =
            sqlx::query_scalar("SELECT term_type FROM terms WHERE id=? FOR UPDATE")
                .bind(id)
                .fetch_optional(&mut *tx)
                .await?;
        if kind.ok_or(AppError::NotFound)? != term.term_type {
            return Err(AppError::Conflict("Term type is immutable".into()));
        }
    }
    parent(&mut tx, id, parent_id, &term.term_type).await?;
    if let Some(image) = image {
        let found: Option<u64> = sqlx::query_scalar(
            "SELECT id FROM media_files WHERE id=? AND deleted_at IS NULL FOR UPDATE",
        )
        .bind(image)
        .fetch_optional(&mut *tx)
        .await?;
        if found.is_none() {
            return Err(AppError::BadRequest("Featured media does not exist".into()));
        }
    }
    let id = if let Some(id) = id {
        sqlx::query(
            "UPDATE terms SET name=?,slug=?,parent_id=?,featured_image_id=?,status=? WHERE id=?",
        )
        .bind(term.name)
        .bind(term.slug)
        .bind(parent_id)
        .bind(image)
        .bind(status)
        .bind(id)
        .execute(&mut *tx)
        .await?;
        id
    } else {
        sqlx::query("INSERT INTO terms(term_type,name,slug,parent_id,featured_image_id,status) VALUES(?,?,?,?,?,?)").bind(term.term_type).bind(term.name).bind(term.slug).bind(parent_id).bind(image).bind(status).execute(&mut *tx).await?.last_insert_id()
    };
    tx.commit().await?;
    detail(pool, id, false).await
}
/// Return term assignments for an existing, fixed-table entity owner.
async fn assignments(pool: &MySqlPool, kind: &str, id: u64) -> Result<Value, AppError> {
    let table = match kind {
        "post" => "posts",
        "product" => "products",
        _ => return Err(AppError::BadRequest("Invalid entity".into())),
    };
    let exists: Option<u64> = sqlx::query_scalar(&format!("SELECT id FROM {table} WHERE id=?"))
        .bind(id)
        .fetch_optional(pool)
        .await?;
    if exists.is_none() {
        return Err(AppError::NotFound);
    }
    let ids: Vec<u64> = sqlx::query_scalar(
        "SELECT term_id FROM term_assignments WHERE entity_type=? AND entity_id=? ORDER BY term_id",
    )
    .bind(kind)
    .bind(id)
    .fetch_all(pool)
    .await?;
    Ok(json!({"term_ids":ids.iter().map(u64::to_string).collect::<Vec<_>>()}))
}
/// Replace terms under the hierarchy and entity locks; sync product-meta category/tag projections.
async fn assign(
    pool: &MySqlPool,
    kind: &str,
    id: u64,
    input: Assignments,
) -> Result<Value, AppError> {
    if input.term_ids.len() > 200 {
        return Err(AppError::BadRequest("Too many term assignments".into()));
    }
    let ids: std::collections::BTreeSet<u64> = input
        .term_ids
        .iter()
        .map(|v| identifier(v))
        .collect::<Result<_, _>>()?;
    if ids.len() != input.term_ids.len() {
        return Err(AppError::BadRequest("Duplicate terms".into()));
    }
    let table = match kind {
        "post" => "posts",
        "product" => "products",
        _ => return Err(AppError::BadRequest("Invalid entity".into())),
    };
    let mut tx = pool.begin().await?;
    guard(&mut tx).await?;
    let found: Option<u64> = sqlx::query_scalar(&format!(
        "SELECT id FROM {table} WHERE id=? AND deleted_at IS NULL FOR UPDATE"
    ))
    .bind(id)
    .fetch_optional(&mut *tx)
    .await?;
    if found.is_none() {
        return Err(AppError::NotFound);
    }
    let mut categories = Vec::new();
    let mut tags = Vec::new();
    for term in &ids {
        let term_type: Option<String> = sqlx::query_scalar(
            "SELECT term_type FROM terms WHERE id=? AND status='active' FOR UPDATE",
        )
        .bind(term)
        .fetch_optional(&mut *tx)
        .await?;
        let term_type =
            term_type.ok_or_else(|| AppError::BadRequest("Unknown/inactive term".into()))?;
        match (kind, term_type.as_str()) {
            ("post", "category") | ("post", "tag") => (),
            ("product", "product_category") => categories.push(term.to_string()),
            ("product", "product_tag") => tags.push(term.to_string()),
            _ => {
                return Err(AppError::BadRequest(
                    "Term type does not match entity".into(),
                ));
            }
        }
    }
    sqlx::query("DELETE FROM term_assignments WHERE entity_type=? AND entity_id=?")
        .bind(kind)
        .bind(id)
        .execute(&mut *tx)
        .await?;
    for term in ids {
        sqlx::query("INSERT INTO term_assignments(term_id,entity_type,entity_id) VALUES(?,?,?)")
            .bind(term)
            .bind(kind)
            .bind(id)
            .execute(&mut *tx)
            .await?;
    }
    if kind == "product" {
        sqlx::query("INSERT INTO product_meta(product_id,category_ids,tag_ids) VALUES(?,?,?) ON DUPLICATE KEY UPDATE category_ids=VALUES(category_ids),tag_ids=VALUES(tag_ids)").bind(id).bind(json!(categories)).bind(json!(tags)).execute(&mut *tx).await?;
    }
    tx.commit().await?;
    assignments(pool, kind, id).await
}
/// List public active terms.
async fn public_list(
    State(state): State<AppState>,
    Query(filter): Query<Filter>,
) -> Result<Json<Page>, AppError> {
    Ok(Json(list(&state.db, filter, true).await?))
}
/// Read one active public term.
async fn public_detail(
    State(state): State<AppState>,
    Path(id): Path<u64>,
) -> Result<Json<Value>, AppError> {
    Ok(Json(detail(&state.db, id, true).await?))
}
/// List administrative terms after a current permission check.
async fn admin_list(
    State(state): State<AppState>,
    Extension(actor): Extension<AuthenticatedUser>,
    Query(filter): Query<Filter>,
) -> Result<Json<Page>, AppError> {
    permission(&state.db, &actor, "terms.manage").await?;
    Ok(Json(list(&state.db, filter, false).await?))
}
/// Read a term for editing.
async fn admin_detail(
    State(state): State<AppState>,
    Extension(actor): Extension<AuthenticatedUser>,
    Path(id): Path<u64>,
) -> Result<Json<Value>, AppError> {
    permission(&state.db, &actor, "terms.manage").await?;
    Ok(Json(detail(&state.db, id, false).await?))
}
/// Create a taxonomy term.
async fn create(
    State(state): State<AppState>,
    Extension(actor): Extension<AuthenticatedUser>,
    Payload(input): Payload<Term>,
) -> Result<(StatusCode, Json<Value>), AppError> {
    permission(&state.db, &actor, "terms.manage").await?;
    Ok((
        StatusCode::CREATED,
        Json(write(&state.db, None, input).await?),
    ))
}
/// Replace complete term metadata, retaining source mappings.
async fn replace(
    State(state): State<AppState>,
    Extension(actor): Extension<AuthenticatedUser>,
    Path(id): Path<u64>,
    Payload(input): Payload<Term>,
) -> Result<Json<Value>, AppError> {
    permission(&state.db, &actor, "terms.manage").await?;
    Ok(Json(write(&state.db, Some(id), input).await?))
}
/// Delete only an unassigned leaf term and reject dependent SEO content rather than orphaning it.
async fn delete(
    State(state): State<AppState>,
    Extension(actor): Extension<AuthenticatedUser>,
    Path(id): Path<u64>,
) -> Result<StatusCode, AppError> {
    permission(&state.db, &actor, "terms.manage").await?;
    let mut tx = state.db.begin().await?;
    guard(&mut tx).await?;
    let found: Option<u64> = sqlx::query_scalar("SELECT id FROM terms WHERE id=? FOR UPDATE")
        .bind(id)
        .fetch_optional(&mut *tx)
        .await?;
    if found.is_none() {
        return Err(AppError::NotFound);
    }
    let dependencies:i64=sqlx::query_scalar("SELECT (SELECT COUNT(*) FROM terms WHERE parent_id=?)+(SELECT COUNT(*) FROM term_assignments WHERE term_id=?)+(SELECT COUNT(*) FROM content_seo WHERE entity_type='term' AND relation_id=?)").bind(id).bind(id).bind(id).fetch_one(&mut *tx).await?;
    if dependencies != 0 {
        return Err(AppError::Conflict(
            "Term has children, assignments or SEO; detach them first".into(),
        ));
    }
    sqlx::query("DELETE FROM terms WHERE id=?")
        .bind(id)
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    Ok(StatusCode::NO_CONTENT)
}
/// Read post term assignments.
async fn post_terms(
    State(state): State<AppState>,
    Extension(actor): Extension<AuthenticatedUser>,
    Path(id): Path<u64>,
) -> Result<Json<Value>, AppError> {
    permission(&state.db, &actor, "terms.manage").await?;
    Ok(Json(assignments(&state.db, "post", id).await?))
}
/// Replace post term assignments atomically.
async fn assign_post(
    State(state): State<AppState>,
    Extension(actor): Extension<AuthenticatedUser>,
    Path(id): Path<u64>,
    Payload(input): Payload<Assignments>,
) -> Result<Json<Value>, AppError> {
    permission(&state.db, &actor, "terms.manage").await?;
    Ok(Json(assign(&state.db, "post", id, input).await?))
}
/// Read product term assignments.
async fn product_terms(
    State(state): State<AppState>,
    Extension(actor): Extension<AuthenticatedUser>,
    Path(id): Path<u64>,
) -> Result<Json<Value>, AppError> {
    permission(&state.db, &actor, "products.view").await?;
    Ok(Json(assignments(&state.db, "product", id).await?))
}
/// Replace product terms and their metadata projections atomically.
async fn assign_product(
    State(state): State<AppState>,
    Extension(actor): Extension<AuthenticatedUser>,
    Path(id): Path<u64>,
    Payload(input): Payload<Assignments>,
) -> Result<Json<Value>, AppError> {
    permission(&state.db, &actor, "products.update").await?;
    Ok(Json(assign(&state.db, "product", id, input).await?))
}
