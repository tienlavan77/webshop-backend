//! Unified registered user and customer profile contracts.
//! Hợp đồng user và hồ sơ customer hợp nhất.
use serde::{Deserialize, Serialize};

/// Đại diện cho tài khoản người dùng trong database.
/// Represents a user account stored in the database.
#[derive(Debug, Clone, Serialize, Deserialize, sqlx::FromRow)]
pub struct User {
    pub id: u64,
    pub username: String,
    pub email: String,
    pub password_hash: String,
    pub full_name: Option<String>,
    pub phone: Option<String>,
    pub customer_code: Option<String>,
    pub is_active: bool,
    pub account_status: String,
}

/// Dữ liệu cần thiết để tạo tài khoản người dùng mới.
/// Data required to create a new user account.
#[derive(Debug, Clone)]
pub struct NewUser {
    pub username: String,
    pub email: String,
    pub password_hash: String,
}

/// Optional profile fields for a registered customer account.
/// Các trường hồ sơ tùy chọn của tài khoản customer đã đăng ký.
#[derive(Debug, Clone, Default)]
pub struct UserProfileFields {
    pub full_name: Option<String>,
    pub phone: Option<String>,
    pub customer_code: Option<String>,
}
