//! HTTP handlers for commerce administration.
//! Handler HTTP cho quản trị commerce.
use super::{dto::OrderResponse, service::CommerceService};
use crate::{app_state::AppState, shared::error::AppError};
use axum::{extract::State, response::Json};

/// List orders for authenticated administrators.
/// Liệt kê đơn hàng cho quản trị viên đã xác thực.
pub async fn list_orders(
    State(state): State<AppState>,
) -> Result<Json<Vec<OrderResponse>>, AppError> {
    let service = CommerceService::new(state.db.clone());
    Ok(Json(
        service
            .list_orders()
            .await?
            .into_iter()
            .map(OrderResponse::from)
            .collect(),
    ))
}
