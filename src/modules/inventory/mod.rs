//! Inventory module with transactional stock adjustments.
//! Module tồn kho với cập nhật stock theo transaction và row lock.
pub mod dto;
pub mod handler;
pub mod service;

use crate::{
    app_state::AppState,
    modules::auth::middleware::{authenticate_with_app_state, require_role},
};
use axum::{Router, middleware, routing::post};

/// Build authenticated inventory routes.
/// Tạo route inventory có xác thực và RBAC.
pub fn routes(state: AppState) -> Router<AppState> {
    Router::new()
        .route("/api/inventory/adjust", post(handler::adjust))
        .route_layer(middleware::from_fn_with_state(
            "Admin".to_string(),
            require_role,
        ))
        .route_layer(middleware::from_fn_with_state(
            state,
            authenticate_with_app_state,
        ))
}
