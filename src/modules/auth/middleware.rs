//! JWT authentication loads current account state and roles and returns the shared AppError contract.
use axum::{
    extract::State,
    http::{Request, header::AUTHORIZATION},
    middleware::Next,
    response::{IntoResponse, Response},
};
use jsonwebtoken::{Algorithm, DecodingKey, Validation, decode};
use serde::Deserialize;
use sqlx::MySqlPool;

use crate::{app_state::AppState, config::AuthSettings, shared::error::AppError};

/// Thông tin xác thực của user được gắn vào request.
/// Authenticated user information attached to the request.
#[derive(Debug, Clone)]
pub struct AuthenticatedUser {
    pub id: u64,
    pub username: String,
    pub email: String,
    pub roles: Vec<String>,
}

/// JWT claims dùng để xác minh Access Token.
/// JWT claims used to validate an Access Token.
#[derive(Debug, Deserialize)]
struct AccessTokenClaims {
    sub: String,
    iss: String,
    aud: String,
    exp: usize,
}

/// Xác thực Access Token và nạp thông tin user.
/// Authenticate the Access Token and load user information.
pub async fn authenticate(
    State((pool, settings)): State<(MySqlPool, AuthSettings)>,
    request: Request<axum::body::Body>,
    next: Next,
) -> Response {
    authenticate_inner(pool, settings, request, next).await
}

/// Authentication adapter for the application router.
/// Xác thực dùng trực tiếp AppState của router chính.
pub async fn authenticate_with_app_state(
    State(state): State<AppState>,
    request: Request<axum::body::Body>,
    next: Next,
) -> Response {
    authenticate_inner(state.db, state.auth.settings().clone(), request, next).await
}

/// Verify JWT claims and reload a currently active identity before forwarding the request.
async fn authenticate_inner(
    pool: MySqlPool,
    settings: AuthSettings,
    mut request: Request<axum::body::Body>,
    next: Next,
) -> Response {
    let unauthorized = || AppError::Unauthorized.into_response();

    // 1. Đọc Authorization header.
    // Read the Authorization header.
    let Some(auth_header) = request
        .headers()
        .get(AUTHORIZATION)
        .and_then(|value| value.to_str().ok())
    else {
        return unauthorized();
    };

    let Some(access_token) = auth_header.strip_prefix("Bearer ") else {
        return unauthorized();
    };

    if access_token.trim().is_empty() {
        return unauthorized();
    }

    // 2. Xác minh chữ ký và các JWT claims.
    // Verify JWT signature and claims.
    let mut validation = Validation::new(Algorithm::HS256);
    validation.set_issuer(&[settings.jwt_issuer.as_str()]);
    validation.set_audience(&[settings.jwt_audience.as_str()]);
    validation.validate_exp = true;

    let claims = match decode::<AccessTokenClaims>(
        access_token,
        &DecodingKey::from_secret(settings.jwt_secret.as_bytes()),
        &validation,
    ) {
        Ok(token) => token.claims,
        Err(_) => return unauthorized(),
    };

    // 3. Chuyển subject thành user ID.
    // Convert subject into user ID.
    let Ok(user_id) = claims.sub.parse::<u64>() else {
        return unauthorized();
    };

    if user_id == 0 {
        return unauthorized();
    }

    // 4. Kiểm tra user tồn tại và đang active.
    // Ensure the user exists and is active.
    let user = match sqlx::query_as::<_, (u64, String, String)>(
        r#"
        SELECT id, username, email
        FROM users
        WHERE id = ?
          AND is_active = 1
          AND account_status = 'active'
        LIMIT 1
        "#,
    )
    .bind(user_id)
    .fetch_optional(&pool)
    .await
    {
        Ok(Some(user)) => user,
        Ok(None) => return unauthorized(),
        Err(error) => {
            tracing::error!("Could not authenticate user: {error}");
            return AppError::InternalServerError(
                "Authentication database operation failed".into(),
            )
            .into_response();
        }
    };

    // 5. Load roles trực tiếp từ database.
    // Load roles directly from the database.
    let roles = match sqlx::query_scalar::<_, String>(
        r#"
        SELECT r.role_key
        FROM roles r
        INNER JOIN user_roles ur ON ur.role_id = r.id
        WHERE ur.user_id = ?
        ORDER BY r.name
        "#,
    )
    .bind(user_id)
    .fetch_all(&pool)
    .await
    {
        Ok(roles) => roles,
        Err(error) => {
            tracing::error!("Could not load user roles: {error}");
            return AppError::InternalServerError(
                "Authentication database operation failed".into(),
            )
            .into_response();
        }
    };

    // 6. Gắn authenticated user vào request extensions.
    // Attach authenticated user to request extensions.
    request.extensions_mut().insert(AuthenticatedUser {
        id: user.0,
        username: user.1,
        email: user.2,
        roles,
    });

    // 7. Chuyển request đến handler tiếp theo.
    // Forward the request to the next handler.
    next.run(request).await
}

/// Kiểm tra user có role được yêu cầu hay không.
/// Check whether the authenticated user has the required role.
pub async fn require_role(
    axum::extract::State(required_role): axum::extract::State<String>,
    request: axum::http::Request<axum::body::Body>,
    next: axum::middleware::Next,
) -> axum::response::Response {
    // User chưa được Authentication Middleware xác thực.
    // User has not been authenticated by the Authentication Middleware.
    let Some(user) = request.extensions().get::<AuthenticatedUser>() else {
        return AppError::Unauthorized.into_response();
    };

    // Kiểm tra role từ dữ liệu đã load trong database.
    // Check the role loaded from the database.
    let has_role = user
        .roles
        .iter()
        .any(|role| role.eq_ignore_ascii_case(&required_role));

    if !has_role {
        return AppError::Forbidden.into_response();
    }

    next.run(request).await
}
