//! Unified registered user and customer profile contracts.
//! Hợp đồng user và hồ sơ customer hợp nhất.
use sqlx::MySqlPool;

use crate::modules::users::model::{NewUser, User};

/// Repository cung cấp các thao tác truy cập bảng users.
/// Repository provides database operations for the users table.
pub struct UserRepository;

impl UserRepository {
    /// Tạo tài khoản người dùng mới.
    /// Create a new user account.
    pub async fn create(pool: &MySqlPool, user: &NewUser) -> Result<User, sqlx::Error> {
        let result = sqlx::query(
            r#"
            INSERT INTO users (username, email, password_hash)
            VALUES (?, ?, ?)
            "#,
        )
        .bind(&user.username)
        .bind(&user.email)
        .bind(&user.password_hash)
        .execute(pool)
        .await?;

        Self::find_by_id(pool, result.last_insert_id())
            .await?
            .ok_or(sqlx::Error::RowNotFound)
    }

    /// Tìm tài khoản theo ID.
    /// Find a user account by ID.
    pub async fn find_by_id(pool: &MySqlPool, id: u64) -> Result<Option<User>, sqlx::Error> {
        sqlx::query_as::<_, User>(
            r#"
            SELECT u.id, u.username, u.email, u.password_hash, p.full_name, p.phone, p.customer_code, u.is_active, u.account_status
            FROM users u LEFT JOIN user_profiles p ON p.user_id=u.id
            WHERE u.id = ?
            LIMIT 1
            "#,
        )
        .bind(id)
        .fetch_optional(pool)
        .await
    }

    /// Tìm tài khoản theo username.
    /// Find a user account by username.
    pub async fn find_by_username(
        pool: &MySqlPool,
        username: &str,
    ) -> Result<Option<User>, sqlx::Error> {
        sqlx::query_as::<_, User>(
            r#"
            SELECT u.id, u.username, u.email, u.password_hash, p.full_name, p.phone, p.customer_code, u.is_active, u.account_status
            FROM users u LEFT JOIN user_profiles p ON p.user_id=u.id
            WHERE username = ?
            LIMIT 1
            "#,
        )
        .bind(username)
        .fetch_optional(pool)
        .await
    }

    /// Tìm tài khoản theo email.
    /// Find a user account by email.
    pub async fn find_by_email(pool: &MySqlPool, email: &str) -> Result<Option<User>, sqlx::Error> {
        sqlx::query_as::<_, User>(
            r#"
            SELECT u.id, u.username, u.email, u.password_hash, p.full_name, p.phone, p.customer_code, u.is_active, u.account_status
            FROM users u LEFT JOIN user_profiles p ON p.user_id=u.id
            WHERE email = ?
            LIMIT 1
            "#,
        )
        .bind(email)
        .fetch_optional(pool)
        .await
    }

    /// Lấy danh sách tất cả tài khoản người dùng.
    /// Retrieve all user accounts.
    pub async fn find_all(pool: &MySqlPool) -> Result<Vec<User>, sqlx::Error> {
        sqlx::query_as::<_, User>(
            r#"
            SELECT u.id, u.username, u.email, u.password_hash, p.full_name, p.phone, p.customer_code, u.is_active, u.account_status
            FROM users u LEFT JOIN user_profiles p ON p.user_id=u.id
            ORDER BY u.id ASC
            "#,
        )
        .fetch_all(pool)
        .await
    }

    /// Cập nhật trạng thái hoạt động của tài khoản.
    /// Update the active status of a user account.
    pub async fn update_active_status(
        pool: &MySqlPool,
        id: u64,
        is_active: bool,
    ) -> Result<bool, sqlx::Error> {
        let result = sqlx::query(
            r#"
            UPDATE users
            SET is_active = ?
            WHERE id = ?
            "#,
        )
        .bind(is_active)
        .bind(id)
        .execute(pool)
        .await?;

        Ok(result.rows_affected() > 0)
    }

    /// Cập nhật mật khẩu đã được hash của tài khoản.
    /// Update the hashed password of a user account.
    pub async fn update_password_hash(
        pool: &MySqlPool,
        id: u64,
        password_hash: &str,
    ) -> Result<bool, sqlx::Error> {
        let result = sqlx::query(
            r#"
            UPDATE users
            SET password_hash = ?
            WHERE id = ?
            "#,
        )
        .bind(password_hash)
        .bind(id)
        .execute(pool)
        .await?;

        Ok(result.rows_affected() > 0)
    }
    /// Persist profile fields without changing credentials or identity email.
    /// Lưu hồ sơ mà không đổi credential hoặc email identity.
    pub async fn update_profile(
        pool: &MySqlPool,
        id: u64,
        profile: &super::model::UserProfileFields,
    ) -> Result<(), sqlx::Error> {
        sqlx::query("UPDATE user_profiles SET full_name=?,phone=?,customer_code=? WHERE user_id=?")
            .bind(&profile.full_name)
            .bind(&profile.phone)
            .bind(&profile.customer_code)
            .bind(id)
            .execute(pool)
            .await?;
        Ok(())
    }
}
