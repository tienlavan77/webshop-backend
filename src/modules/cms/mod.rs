//! Shared blog/shop CMS routes for post/page aggregates and immutable content versions.
mod handler;
pub(crate) mod service;
use crate::{app_state::AppState, modules::auth::middleware::authenticate_with_app_state};
use axum::{
    Router, middleware,
    routing::{get, post},
};

/// Mount public published content and authenticated permission-checked editorial APIs.
pub fn routes(state: AppState) -> Router<AppState> {
    let admin = Router::new()
        .route(
            "/api/admin/posts",
            get(handler::list_admin).post(handler::create),
        )
        .route(
            "/api/admin/posts/status/counts",
            get(handler::status_counts),
        )
        .route(
            "/api/admin/posts/{id}",
            get(handler::detail_admin)
                .patch(handler::patch)
                .delete(handler::delete),
        )
        .route("/api/admin/posts/{id}/restore", post(handler::restore))
        .route("/api/admin/posts/{id}/publish", post(handler::publish))
        .route("/api/admin/posts/{id}/unpublish", post(handler::unpublish))
        .route(
            "/api/admin/posts/{id}/content/{language}",
            get(handler::content).put(handler::write_content),
        )
        .route(
            "/api/admin/posts/{id}/content/{language}/versions",
            get(handler::versions),
        )
        .route(
            "/api/admin/posts/{id}/content/{language}/compare",
            post(handler::compare),
        )
        .route(
            "/api/admin/posts/{id}/content/{language}/versions/{version}",
            get(handler::version).delete(handler::delete_version),
        )
        .route(
            "/api/admin/posts/{id}/content/{language}/versions/{version}/restore",
            post(handler::restore_version),
        )
        .route(
            "/api/admin/content-blocks/validate",
            post(handler::validate_content),
        )
        .route(
            "/api/admin/content-blocks/preview",
            post(handler::preview_content),
        )
        .route_layer(middleware::from_fn_with_state(
            state,
            authenticate_with_app_state,
        ));
    Router::new()
        .merge(admin)
        .route("/api/posts", get(handler::list_public))
        .route("/api/posts/{id}", get(handler::detail_public))
        .route("/api/pages", get(handler::pages))
        .route("/api/pages/{id}", get(handler::page))
        .route("/api/content/blocks/registry", get(handler::registry))
}
