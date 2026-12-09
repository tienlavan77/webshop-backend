// HTTP router configuration
// Cấu hình các HTTP route của ứng dụng.

use axum::{Router, http::StatusCode, middleware, routing::get};

use crate::{
    app_state::AppState,
    modules::auth::middleware::{authenticate_with_app_state, require_role},
    modules::{auth, catalog, commerce, customers, health, inventory, platform, variants},
    server::middleware::request_id::request_id_middleware,
};

/// Tạo HTTP router và gắn application state.
/// Create the HTTP router and attach shared application state.
pub fn create_router(state: AppState) -> Router {
    Router::<AppState>::new()
        // Health endpoint.
        // Endpoint kiểm tra trạng thái ứng dụng.
        .merge(health::routes())
        .merge(auth::routes())
        .merge(customers::routes(state.clone()))
        .merge(catalog::routes(state.clone()))
        .merge(commerce::routes(state.clone()))
        .merge(inventory::routes(state.clone()))
        .merge(variants::routes(state.clone()))
        .merge(platform::routes(state.clone()))
        .merge(create_admin_router(state.clone()))
        // Apply request ID middleware.
        // Áp dụng middleware quản lý Request ID.
        .layer(middleware::from_fn(request_id_middleware))
        // Attach shared application state.
        // Gắn trạng thái dùng chung của ứng dụng.
        .with_state(state)
}
/// Tạo các API dành riêng cho Admin.
/// Create routes accessible only by Admin users.
fn create_admin_router(state: AppState) -> Router<AppState> {
    Router::new()
        .route("/api/admin/example", get(admin_handler))
        // Authorization checks the AuthenticatedUser inserted by the
        // authentication layer below. Layers are applied in reverse order.
        .route_layer(middleware::from_fn_with_state(
            "Admin".to_string(),
            require_role,
        ))
        // Authentication must run before authorization so that the
        // authorization middleware can inspect AuthenticatedUser.
        .route_layer(middleware::from_fn_with_state(
            state,
            authenticate_with_app_state,
        ))
}

/// Return success for an authenticated administrator example endpoint.
async fn admin_handler() -> StatusCode {
    StatusCode::OK
}
