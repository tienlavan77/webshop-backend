//! Customer management module for the Webshop.
//! Module quản lý hồ sơ khách hàng của Webshop.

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

/// Build authenticated customer management routes.
/// Tạo route quản lý customer có xác thực và yêu cầu role Admin.
pub fn routes(state: AppState) -> Router<AppState> {
    Router::new()
        .route("/api/customers", get(handler::list).post(handler::create))
        .route("/api/customers/{id}", get(handler::get_by_id))
        .route(
            "/api/customers/{id}/addresses",
            get(handler::list_addresses).post(handler::create_address),
        )
        .route_layer(middleware::from_fn_with_state(
            "Admin".to_string(),
            require_role,
        ))
        .route_layer(middleware::from_fn_with_state(
            state,
            authenticate_with_app_state,
        ))
}
