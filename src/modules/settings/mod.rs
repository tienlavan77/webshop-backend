//! Single-site settings API exposes only reviewed public/editorial keys; installation secrets stay private.
use crate::shared::http::Payload;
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
    extract::{Path, State},
    middleware,
    routing::get,
};
use serde::Deserialize;
use serde_json::{Value, json};

/// A typed JSON settings value; changing keys through request payloads is forbidden.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Setting {
    pub data: Value,
}
/// Site-facing settings explicitly allowed for public and administrative editing.
const KEYS: &[&str] = &[
    "site.name",
    "site.description",
    "site.url",
    "site.logo_media_id",
    "site.locale",
    "site.timezone",
    "comments.enabled",
];
/// Mount safe public settings and authenticated administration for both profiles.
pub fn routes(state: AppState) -> Router<AppState> {
    let admin = Router::new()
        .route("/api/admin/settings", get(list))
        .route("/api/admin/settings/{key}", get(detail).patch(update))
        .route_layer(middleware::from_fn_with_state(
            state,
            authenticate_with_app_state,
        ));
    Router::new()
        .merge(admin)
        .route("/api/settings/public", get(public))
}
/// Return only allow-listed values; database connection settings and installation IDs are excluded in SQL.
async fn values(state: &AppState) -> Result<Value, AppError> {
    let mut result = serde_json::Map::new();
    for key in KEYS {
        let text: Option<String> = sqlx::query_scalar(
            "SELECT CAST(data AS CHAR CHARACTER SET utf8mb4) FROM settings WHERE `key`=?",
        )
        .bind(key)
        .fetch_optional(&state.db)
        .await?;
        if let Some(text) = text {
            result.insert(
                (*key).into(),
                serde_json::from_str(&text)
                    .map_err(|e| AppError::InternalServerError(e.to_string()))?,
            );
        }
    }
    Ok(Value::Object(result))
}
/// Read public site metadata without exposing arbitrary settings keys.
async fn public(State(state): State<AppState>) -> Result<Json<Value>, AppError> {
    Ok(Json(values(&state).await?))
}
/// List the reviewed settings catalog for an authorized administrator.
async fn list(
    State(state): State<AppState>,
    Extension(actor): Extension<AuthenticatedUser>,
) -> Result<Json<Value>, AppError> {
    permission(&state.db, &actor, "settings.manage").await?;
    Ok(Json(values(&state).await?))
}
/// Read one reviewed setting and reject internal/unknown keys.
async fn detail(
    State(state): State<AppState>,
    Extension(actor): Extension<AuthenticatedUser>,
    Path(key): Path<String>,
) -> Result<Json<Value>, AppError> {
    permission(&state.db, &actor, "settings.manage").await?;
    if !KEYS.contains(&key.as_str()) {
        return Err(AppError::NotFound);
    }
    let all = values(&state).await?;
    Ok(Json(
        json!({"key":key,"data":all.get(&key).cloned().ok_or(AppError::NotFound)?}),
    ))
}
/// Validate and upsert one setting, never accepting installation or secret keys.
async fn update(
    State(state): State<AppState>,
    Extension(actor): Extension<AuthenticatedUser>,
    Path(key): Path<String>,
    Payload(input): Payload<Setting>,
) -> Result<Json<Value>, AppError> {
    permission(&state.db, &actor, "settings.manage").await?;
    if !KEYS.contains(&key.as_str()) {
        return Err(AppError::BadRequest("Setting is not editable".into()));
    }
    match key.as_str() {
        "comments.enabled" => {
            if !input.data.is_boolean() {
                return Err(AppError::BadRequest("Expected boolean".into()));
            }
        }
        "site.logo_media_id" => {
            if !input.data.is_null() {
                let id = input
                    .data
                    .as_str()
                    .and_then(|s| s.parse::<u64>().ok())
                    .filter(|id| *id > 0)
                    .ok_or_else(|| {
                        AppError::BadRequest("Expected media ID string or null".into())
                    })?;
                let found: Option<u64> = sqlx::query_scalar(
                    "SELECT id FROM media_files WHERE id=? AND deleted_at IS NULL",
                )
                .bind(id)
                .fetch_optional(&state.db)
                .await?;
                if found.is_none() {
                    return Err(AppError::BadRequest("Unknown logo media".into()));
                }
            }
        }
        _ => {
            let text = input
                .data
                .as_str()
                .filter(|s| s.len() <= 2000 && !s.contains('\0'))
                .ok_or_else(|| AppError::BadRequest("Expected bounded string".into()))?;
            if key == "site.name" && text.trim().is_empty() {
                return Err(AppError::BadRequest("Site name is required".into()));
            }
            if key == "site.locale"
                && (text.is_empty()
                    || text.len() > 20
                    || !text
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_'))
            {
                return Err(AppError::BadRequest("Invalid language".into()));
            }
            if key == "site.timezone" {
                text.parse::<chrono_tz::Tz>()
                    .map_err(|_| AppError::BadRequest("Invalid timezone".into()))?;
            }
            if key == "site.url" {
                let url = url::Url::parse(text)
                    .map_err(|_| AppError::BadRequest("Invalid site URL".into()))?;
                if !matches!(url.scheme(), "https" | "http")
                    || url.host_str().is_none()
                    || !url.username().is_empty()
                    || url.password().is_some()
                {
                    return Err(AppError::BadRequest("Invalid site URL".into()));
                }
            }
        }
    }
    sqlx::query(
        "INSERT INTO settings(`key`,data) VALUES(?,?) ON DUPLICATE KEY UPDATE data=VALUES(data)",
    )
    .bind(&key)
    .bind(&input.data)
    .execute(&state.db)
    .await?;
    Ok(Json(json!({"key":key,"data":input.data})))
}
