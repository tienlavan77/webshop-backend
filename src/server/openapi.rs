//! Serve the compiled route/request OpenAPI inventory; generation rejects drift before publication.
use crate::shared::error::AppError;
use axum::Json;
use serde_json::Value;

/// Return source-controlled API documentation without querying database records or credentials.
pub async fn document() -> Result<Json<Value>, AppError> {
    let value = serde_json::from_str(include_str!("openapi.json"))
        .map_err(|_| AppError::InternalServerError("Invalid compiled API contract".into()))?;
    Ok(Json(value))
}
