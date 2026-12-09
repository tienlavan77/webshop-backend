//! Inventory HTTP handlers.
//! Handler HTTP tồn kho.
use super::{
    dto::{AdjustStockRequest, StockResponse},
    service::InventoryService,
};
use crate::{app_state::AppState, shared::error::AppError};
use axum::{extract::State, response::Json};

/// Adjust inventory through an authenticated admin endpoint.
/// Điều chỉnh tồn kho qua endpoint admin đã xác thực.
pub async fn adjust(
    State(state): State<AppState>,
    Json(request): Json<AdjustStockRequest>,
) -> Result<Json<StockResponse>, AppError> {
    Ok(Json(
        InventoryService::new(state.db.clone())
            .adjust(request)
            .await?,
    ))
}
