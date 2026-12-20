//! HTTP routes gated by the installed database profile.
//! Route HTTP giới hạn theo profile database đã cài.

use axum::{Router, http::StatusCode, middleware, routing::get};

use crate::{
    app_state::AppState,
    modules::auth::middleware::{authenticate_with_app_state, require_role},
    modules::{
        accounts, attributes, auth, catalog, cms, comments, design_system, health, media,
        migration_api, orders, seo, settings, taxonomy,
    },
    server::middleware::request_id::request_id_middleware,
};

/// Tạo HTTP router và gắn application state.
/// Create the HTTP router and attach shared application state.
pub fn create_router(state: AppState) -> Router {
    create_router_for_profile(
        state,
        crate::infrastructure::database::profile::SiteProfile::Shop,
    )
}

/// Mount commerce only for sites with its schema installed.
/// Chỉ gắn commerce cho site đã cài schema tương ứng.
pub fn create_router_for_profile(
    state: AppState,
    profile: crate::infrastructure::database::profile::SiteProfile,
) -> Router {
    let mut router = Router::<AppState>::new()
        .route("/api/openapi.json", get(super::openapi::document))
        .merge(health::routes())
        .merge(auth::routes())
        .merge(accounts::routes(state.clone()))
        .merge(cms::routes(state.clone()))
        .merge(design_system::routes(state.clone()))
        .merge(comments::routes(state.clone()))
        .merge(taxonomy::routes(state.clone()))
        .merge(settings::routes(state.clone()))
        .merge(media::routes(state.clone()))
        .merge(seo::routes(state.clone()))
        .merge(migration_api::routes(state.clone()));
    if cfg!(debug_assertions) {
        router = router.merge(create_admin_router(state.clone()));
    }
    if profile == crate::infrastructure::database::profile::SiteProfile::Shop {
        router = router
            .merge(catalog::routes(state.clone()))
            .merge(orders::routes(state.clone()))
            .merge(crate::modules::platform::coupon_routes(state.clone()))
            .merge(taxonomy::shop_routes(state.clone()))
            .merge(attributes::routes(state.clone()));
    }
    router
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
