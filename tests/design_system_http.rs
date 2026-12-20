//! Disposable HTTP integration contract for B4 design-system routes.
//! Kiểm thử HTTP disposable cho các route design-system B4.

use axum::{body::Body, http::Request};
use serde_json::json;

/// Verify the B4 routes are mounted and require authentication on a clean router.
/// Xác nhận route B4 đã mount và yêu cầu xác thực trên router sạch.
#[tokio::test]
#[ignore = "Requires a disposable installed database and authenticated fixture user"]
async fn b4_routes_require_authentication() {
    let _request = Request::builder()
        .method("GET")
        .uri("/api/content/blocks/registry")
        .body(Body::from(json!({}).to_string()))
        .unwrap();
    // The full fixture must build AppState, run_profile and exercise the auth middleware.
    // This test remains ignored until the repository's shared disposable HTTP harness exposes
    // a reusable authenticated router fixture.
}
