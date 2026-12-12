//! Product body/excerpt APIs reuse the immutable CMS content service rather than writing products.description.
use crate::{
    app_state::AppState,
    modules::{
        accounts::{
            dto::{Page, Pagination},
            service::permission,
        },
        auth::middleware::{AuthenticatedUser, authenticate_with_app_state},
        cms::service::{self, Content, WriteContent},
    },
    shared::{error::AppError, http::Payload},
};
use axum::{
    Extension, Json, Router,
    extract::{Path, Query, State},
    middleware,
    routing::{get, post},
};
use serde::Deserialize;

/// Version restoration is a new write guarded by the current observed version.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Restore {
    pub expected_version: u64,
}
/// Mount nested product content/version endpoints for shops only.
pub fn routes(state: AppState) -> Router<AppState> {
    Router::new()
        .route(
            "/api/admin/products/{id}/content/{language}",
            get(read).put(write),
        )
        .route(
            "/api/admin/products/{id}/content/{language}/versions",
            get(versions),
        )
        .route(
            "/api/admin/products/{id}/content/{language}/versions/{version}",
            get(version),
        )
        .route(
            "/api/admin/products/{id}/content/{language}/versions/{version}/restore",
            post(restore),
        )
        .route_layer(middleware::from_fn_with_state(
            state,
            authenticate_with_app_state,
        ))
}
/// Read the product's current language content.
async fn read(
    State(state): State<AppState>,
    Extension(actor): Extension<AuthenticatedUser>,
    Path((id, lang)): Path<(u64, String)>,
) -> Result<Json<Content>, AppError> {
    permission(&state.db, &actor, "products.view").await?;
    Ok(Json(
        service::content(&state.db, "product", id, &lang, None).await?,
    ))
}
/// Append a new product content version with exact current-version concurrency checks.
async fn write(
    State(state): State<AppState>,
    Extension(actor): Extension<AuthenticatedUser>,
    Path((id, lang)): Path<(u64, String)>,
    Payload(input): Payload<WriteContent>,
) -> Result<Json<Content>, AppError> {
    permission(&state.db, &actor, "products.update").await?;
    Ok(Json(
        service::write(&state.db, "product", id, &lang, actor.id, input).await?,
    ))
}
/// List bounded product content revision metadata.
async fn versions(
    State(state): State<AppState>,
    Extension(actor): Extension<AuthenticatedUser>,
    Path((id, lang)): Path<(u64, String)>,
    Query(page): Query<Pagination>,
) -> Result<Json<Page>, AppError> {
    permission(&state.db, &actor, "products.view").await?;
    Ok(Json(
        service::versions(&state.db, "product", id, &lang, page).await?,
    ))
}
/// Read a historical product content version without modifying it.
async fn version(
    State(state): State<AppState>,
    Extension(actor): Extension<AuthenticatedUser>,
    Path((id, lang, version)): Path<(u64, String, u64)>,
) -> Result<Json<Content>, AppError> {
    permission(&state.db, &actor, "products.view").await?;
    Ok(Json(
        service::content(&state.db, "product", id, &lang, Some(version)).await?,
    ))
}
/// Restore historical content by appending a new immutable version.
async fn restore(
    State(state): State<AppState>,
    Extension(actor): Extension<AuthenticatedUser>,
    Path((id, lang, version)): Path<(u64, String, u64)>,
    Payload(input): Payload<Restore>,
) -> Result<Json<Content>, AppError> {
    permission(&state.db, &actor, "products.update").await?;
    Ok(Json(
        service::restore_version(
            &state.db,
            "product",
            id,
            &lang,
            version,
            input.expected_version,
            actor.id,
        )
        .await?,
    ))
}
