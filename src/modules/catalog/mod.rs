//! Product catalog module for products and catalog routes.
//! Module catalog sản phẩm và các route catalog.
pub mod dto;
pub mod handler;
pub mod model;
pub mod repository;
pub mod service;

#[cfg(test)]
mod tests;

use crate::{
    app_state::AppState,
    modules::auth::middleware::{authenticate_with_app_state, require_role},
};
use axum::{Router, middleware, routing::get};

/// Build authenticated product catalog routes.
/// Tạo route catalog sản phẩm có xác thực và RBAC.
pub fn routes(state: AppState) -> Router<AppState> {
    Router::new()
        .route("/api/products", get(handler::list).post(handler::create))
        .route("/api/products/{id}", get(handler::get_by_id))
        .route_layer(middleware::from_fn_with_state(
            "Admin".to_string(),
            require_role,
        ))
        .route_layer(middleware::from_fn_with_state(
            state,
            authenticate_with_app_state,
        ))
}
