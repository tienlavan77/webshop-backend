//! Account, profile, address and role HTTP APIs shared by blog and shop installations.
pub mod dto;
mod handler;
mod permissions;
mod rbac;
pub(crate) mod repository;
pub mod service;
#[cfg(test)]
mod tests;

use crate::{app_state::AppState, modules::auth::middleware::authenticate_with_app_state};
use axum::{
    Router, middleware,
    routing::{get, post},
};

/// Mount account endpoints behind database-backed identity authentication.
pub fn routes(state: AppState) -> Router<AppState> {
    Router::new()
        .route("/api/me", get(handler::me).patch(handler::patch_me))
        .route("/api/me/sessions", get(handler::sessions))
        .route(
            "/api/me/sessions/{id}",
            axum::routing::delete(handler::revoke_session),
        )
        .route(
            "/api/me/profile",
            get(handler::my_profile).patch(handler::patch_my_profile),
        )
        .route("/api/me/password/change", post(handler::change_password))
        .route(
            "/api/me/addresses",
            get(handler::my_addresses).post(handler::create_my_address),
        )
        .route(
            "/api/me/addresses/{id}",
            get(handler::my_address)
                .patch(handler::patch_my_address)
                .delete(handler::delete_my_address),
        )
        .route(
            "/api/me/addresses/{id}/make-default",
            post(handler::default_my_address),
        )
        .route(
            "/api/admin/users",
            get(handler::users).post(handler::create_user),
        )
        .route(
            "/api/admin/users/{id}",
            get(handler::user)
                .patch(handler::patch_user)
                .delete(handler::delete_user),
        )
        .route(
            "/api/admin/users/{id}/profile",
            get(handler::profile).patch(handler::patch_profile),
        )
        .route(
            "/api/admin/users/{id}/roles",
            get(handler::user_roles).put(handler::replace_user_roles),
        )
        .route(
            "/api/admin/users/{id}/addresses",
            get(handler::addresses).post(handler::create_address),
        )
        .route(
            "/api/admin/users/{user}/addresses/{id}",
            get(handler::address)
                .patch(handler::patch_address)
                .delete(handler::delete_address),
        )
        .route(
            "/api/admin/users/{user}/addresses/{id}/make-default",
            post(handler::default_address),
        )
        .route(
            "/api/admin/roles",
            get(handler::roles).post(handler::create_role),
        )
        .route(
            "/api/admin/roles/{id}",
            get(handler::role)
                .patch(handler::patch_role)
                .delete(handler::delete_role),
        )
        .route(
            "/api/admin/roles/{id}/permissions",
            get(handler::permissions).put(handler::replace_permissions),
        )
        .route("/api/admin/permissions", get(handler::permission_catalog))
        .route_layer(middleware::from_fn_with_state(
            state,
            authenticate_with_app_state,
        ))
}
