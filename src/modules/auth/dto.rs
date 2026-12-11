//! Unified registered user and customer profile contracts.
//! Hợp đồng user và hồ sơ customer hợp nhất.
use serde::{Deserialize, Serialize};

use crate::modules::users::model::User;

/// Dữ liệu client gửi lên khi đăng nhập.
/// Client request payload for login.
#[derive(Debug, Deserialize)]
pub struct LoginRequest {
    pub username: String,
    pub password: String,
}

/// Dữ liệu trả về sau khi đăng nhập thành công.
/// Response payload returned after successful login.
#[derive(Debug, Serialize)]
pub struct LoginResponse {
    /// JWT access token.
    /// JWT access token.
    pub access_token: String,

    /// Refresh token dạng raw chỉ trả về cho client.
    /// Raw refresh token returned only to the client.
    pub refresh_token: String,

    /// Loại access token.
    /// Access token type.
    pub token_type: String,

    /// Thời gian sống của access token, tính bằng giây.
    /// Access token lifetime in seconds.
    pub expires_in: u64,

    /// Thời gian sống của refresh token, tính bằng giây.
    /// Refresh token lifetime in seconds.
    pub refresh_expires_in: u64,
}

/// Dữ liệu client gửi lên khi đăng ký tài khoản.
/// Client request payload for user registration.
#[derive(Debug, Deserialize)]
pub struct RegisterRequest {
    pub username: String,
    pub email: String,
    pub password: String,
    pub full_name: Option<String>,
    pub phone: Option<String>,
}

/// Dữ liệu trả về sau khi đăng ký tài khoản thành công.
/// Response payload returned after successful user registration.
#[derive(Debug, Clone, Serialize)]
pub struct RegisterResponse {
    pub id: u64,
    pub username: String,
    pub email: String,
}

impl From<User> for RegisterResponse {
    /// Chuyển User model thành RegisterResponse an toàn.
    /// Convert a User model into a safe RegisterResponse.
    fn from(user: User) -> Self {
        Self {
            id: user.id,
            username: user.username,
            email: user.email,
        }
    }
}

/// Dữ liệu client gửi lên để yêu cầu cấp token mới.
/// Client request payload for refreshing authentication tokens.
#[derive(Debug, Deserialize)]
pub struct RefreshTokenRequest {
    pub refresh_token: String,
}

/// Dữ liệu trả về sau khi refresh token thành công.
/// Response returned after successful token refresh.
#[derive(Debug, Clone, Serialize)]
pub struct RefreshTokenResponse {
    /// JWT access token mới.
    /// New JWT access token.
    pub access_token: String,

    /// Refresh token mới sau rotation.
    /// New refresh token issued after rotation.
    pub refresh_token: String,

    /// Loại access token.
    /// Access token type.
    pub token_type: String,

    /// Thời gian sống của access token, tính bằng giây.
    /// Access token lifetime in seconds.
    pub expires_in: u64,

    /// Thời gian sống của refresh token, tính bằng giây.
    /// Refresh token lifetime in seconds.
    pub refresh_expires_in: u64,
}
