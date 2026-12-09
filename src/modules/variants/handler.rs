//! Product variant HTTP handlers.
//! Handler HTTP biến thể sản phẩm.
use super::{
    dto::{CreateVariantRequest, VariantResponse},
    service::VariantService,
};
use crate::{app_state::AppState, shared::error::AppError};
use axum::{extract::State, response::Json};
/// Create a product variant.
/// Tạo biến thể sản phẩm.
pub async fn create(
    State(state): State<AppState>,
    Json(request): Json<CreateVariantRequest>,
) -> Result<Json<VariantResponse>, AppError> {
    Ok(Json(
        VariantService::new(state.db.clone())
            .create(request)
            .await?,
    ))
}
