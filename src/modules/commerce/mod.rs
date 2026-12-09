//! Commerce module for carts and orders.
//! Module commerce cho giỏ hàng và đơn hàng.

pub mod dto;
pub mod handler;
pub mod model;
pub mod repository;
pub mod service;

use crate::{
    app_state::AppState,
    modules::auth::middleware::{authenticate_with_app_state, require_role},
};
use axum::{Router, middleware, routing::get};

/// Build authenticated commerce routes.
/// Tạo route commerce có xác thực và RBAC.
pub fn routes(state: AppState) -> Router<AppState> {
    Router::new()
        .route("/api/orders", get(handler::list_orders))
        .route_layer(middleware::from_fn_with_state(
            "Admin".to_string(),
            require_role,
        ))
        .route_layer(middleware::from_fn_with_state(
            state,
            authenticate_with_app_state,
        ))
}
