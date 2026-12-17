//! Shop settings HTTP endpoints expose reviewed configuration and share validation with CLI/install.
pub mod dto;
pub mod registry;
pub mod repository;
pub mod service;
use crate::{
    app_state::AppState,
    modules::{
        accounts::service::permission,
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
use dto::{Batch, Setting, SettingsError, SettingsPayload};
use serde::Deserialize;
use serde_json::{Value, json};

/// Optional settings group restricts list output without accepting unknown query parameters.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Filter {
    group: Option<String>,
}

/// Mount public metadata separately from authenticated settings administration.
pub fn routes(state: AppState) -> Router<AppState> {
    Router::new()
        .merge(
            Router::new()
                .route("/api/admin/settings", get(list).patch(batch))
                .route("/api/admin/settings/schema", get(schema))
                .route("/api/admin/settings/{key}", get(detail).patch(update))
                .route_layer(middleware::from_fn_with_state(
                    state,
                    authenticate_with_app_state,
                )),
        )
        .route("/api/settings/public", get(public))
}
/// Read public allowlisted site values without internal installation keys.
async fn public(State(state): State<AppState>) -> Result<Json<Value>, AppError> {
    Ok(Json(service::values(&state.db, None, true).await?))
}
/// List reviewed effective configuration after checking settings administration permission.
async fn list(
    State(state): State<AppState>,
    Extension(actor): Extension<AuthenticatedUser>,
    Query(filter): Query<Filter>,
) -> Result<Json<Value>, AppError> {
    permission(&state.db, &actor, "settings.manage").await?;
    Ok(Json(
        service::values(&state.db, filter.group.as_deref(), false).await?,
    ))
}
/// Expose catalog metadata and configuration diagnostics to authorized administrators.
async fn schema(
    State(state): State<AppState>,
    Extension(actor): Extension<AuthenticatedUser>,
) -> Result<Json<Value>, AppError> {
    permission(&state.db, &actor, "settings.manage").await?;
    Ok(Json(service::schema(&state.db).await?))
}
/// Return one reviewed key while preserving the original data envelope.
async fn detail(
    State(state): State<AppState>,
    Extension(actor): Extension<AuthenticatedUser>,
    Path(key): Path<String>,
) -> Result<Json<Value>, AppError> {
    permission(&state.db, &actor, "settings.manage").await?;
    let all = service::values(&state.db, None, false).await?;
    let data = all.get(&key).ok_or(AppError::NotFound)?;
    Ok(Json(json!({"key":key,"data":data})))
}
/// Validate and atomically replace one reviewed configuration value.
async fn update(
    State(state): State<AppState>,
    Extension(actor): Extension<AuthenticatedUser>,
    Path(key): Path<String>,
    SettingsPayload(input): SettingsPayload<Setting>,
) -> Result<Json<Value>, SettingsError> {
    permission(&state.db, &actor, "settings.manage").await?;
    let mut values = serde_json::Map::new();
    values.insert(key.clone(), input.data);
    let result = service::apply(&state.db, values, false, false).await?;
    Ok(Json(json!({"key":key,"data":result["settings"][&key]})))
}
/// Validate every field before committing a multi-key settings update.
async fn batch(
    State(state): State<AppState>,
    Extension(actor): Extension<AuthenticatedUser>,
    SettingsPayload(input): SettingsPayload<Batch>,
) -> Result<Json<Value>, SettingsError> {
    permission(&state.db, &actor, "settings.manage").await?;
    Ok(Json(
        service::apply(&state.db, input.settings, false, false).await?,
    ))
}

#[cfg(test)]
mod tests;
