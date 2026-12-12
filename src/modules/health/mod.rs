//! Health and readiness routes; diagnostic failure endpoints are restricted to debug builds.
// Health module
// Module kiểm tra tình trạng hoạt động của backend.

pub mod dto;
pub mod handler;

use crate::app_state::AppState;
use axum::{Router, routing::get};

/// Create health routes and expose debug failures only in debug builds.
/// Khởi tạo health routes; debug endpoint chỉ có trong debug build.
pub fn routes() -> Router<AppState> {
    let router = Router::<AppState>::new()
        .route("/api/health", get(handler::health))
        .route("/api/health/live", get(handler::live))
        .route("/api/health/ready", get(handler::ready));
    if cfg!(debug_assertions) {
        router
            .route("/api/debug/error", get(handler::error_test))
            .route(
                "/api/debug/internal-error",
                get(handler::internal_error_test),
            )
    } else {
        router
    }
}
