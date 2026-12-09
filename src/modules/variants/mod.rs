//! Product variant and pricing module.
//! Module biến thể và giá sản phẩm.
pub mod dto;
pub mod handler;
pub mod service;

use crate::{
    app_state::AppState,
    modules::auth::middleware::{authenticate_with_app_state, require_role},
};
use axum::{Router, middleware, routing::post};

/// Build authenticated product variant routes.
/// Tạo route biến thể sản phẩm có xác thực và RBAC.
pub fn routes(state: AppState) -> Router<AppState> {
    Router::new()
        .route("/api/product-variants", post(handler::create))
        .route_layer(middleware::from_fn_with_state(
            "Admin".to_string(),
            require_role,
        ))
        .route_layer(middleware::from_fn_with_state(
            state,
            authenticate_with_app_state,
        ))
}
