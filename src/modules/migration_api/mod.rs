//! Read-only paginated migration observability exposes safe summaries, never writable mapping/history APIs.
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
    middleware,
    routing::get,
};
use serde_json::Value;

/// Mount summaries behind a dedicated operational permission; imports remain CLI-only.
pub fn routes(state: AppState) -> Router<AppState> {
    Router::new()
        .route("/api/admin/migrations/{resource}", get(list))
        .route_layer(middleware::from_fn_with_state(
            state,
            authenticate_with_app_state,
        ))
}
/// Choose static projections per internal table so credentials, raw metadata and PII are never selected.
fn resource(kind: &str) -> Result<(&'static str, &'static str), AppError> {
    match kind {
        "sources" => Ok((
            "migration_sources",
            "JSON_OBJECT('id',CAST(id AS CHAR),'source_system',source_system)",
        )),
        "runs" => Ok((
            "migration_runs",
            "JSON_OBJECT('id',id,'source_id',CAST(source_id AS CHAR),'module',module,'status',status)",
        )),
        "maps" => Ok((
            "migration_entity_maps",
            "JSON_OBJECT('id',CAST(id AS CHAR),'source_system',source_system,'source_entity_type',source_entity_type,'source_id',source_entity_id,'target_entity_type',target_entity_type,'target_id',CAST(target_entity_id AS CHAR))",
        )),
        "checkpoints" => Ok((
            "migration_checkpoints",
            "JSON_OBJECT('id',CAST(id AS CHAR),'run_id',run_id,'module',module)",
        )),
        "errors" => Ok((
            "migration_error_logs",
            "JSON_OBJECT('id',CAST(id AS CHAR),'run_id',run_id,'module',module)",
        )),
        "meta-audits" => Ok((
            "migration_meta_audits",
            "JSON_OBJECT('id',CAST(id AS CHAR),'source_system',source_system,'source_table',source_table)",
        )),
        _ => Err(AppError::NotFound),
    }
}
/// Return bounded, stable migration summaries after a live permission check.
async fn list(
    State(state): State<AppState>,
    Extension(actor): Extension<AuthenticatedUser>,
    Path(kind): Path<String>,
    Query(page): Query<Pagination>,
) -> Result<Json<Page>, AppError> {
    permission(&state.db, &actor, "migration.reports.view").await?;
    let (table, projection) = resource(&kind)?;
    let (page, size, offset) = page.bounds()?;
    let total: i64 = sqlx::query_scalar(&format!("SELECT COUNT(*) FROM {table}"))
        .fetch_one(&state.db)
        .await?;
    let rows: Vec<String> = sqlx::query_scalar(&format!(
        "SELECT {projection} FROM {table} ORDER BY id DESC LIMIT ? OFFSET ?"
    ))
    .bind(size)
    .bind(offset)
    .fetch_all(&state.db)
    .await?;
    Ok(Json(Page {
        items: rows
            .into_iter()
            .map(decode)
            .collect::<Result<Vec<Value>, _>>()?,
        pagination: PageInfo {
            page,
            per_page: size,
            total: total as u64,
        },
    }))
}
