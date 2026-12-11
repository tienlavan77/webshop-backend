//! User identity and registered customer profile service.
//! Service identity và hồ sơ customer đã đăng ký.
use sqlx::MySqlPool;

use crate::{
    modules::users::{
        model::{NewUser, User},
        repository::UserRepository,
    },
    shared::error::AppError,
};

/// Service xử lý nghiệp vụ quản lý tài khoản người dùng.
/// Service handles user account management business logic.
#[derive(Clone)]
pub struct UserService {
    pool: MySqlPool,
}

impl UserService {
    /// Khởi tạo UserService với kết nối database.
    /// Initialize UserService with a database connection.
    pub fn new(pool: MySqlPool) -> Self {
        Self { pool }
    }

    /// Tạo tài khoản người dùng mới.
    /// Create a new user account.
    pub async fn create(&self, user: &NewUser) -> Result<User, AppError> {
        if user.username.trim().is_empty() {
            return Err(AppError::BadRequest("Username cannot be empty".to_string()));
        }

        if user.email.trim().is_empty() {
            return Err(AppError::BadRequest("Email cannot be empty".to_string()));
        }

        if user.password_hash.trim().is_empty() {
            return Err(AppError::BadRequest(
                "Password hash cannot be empty".to_string(),
            ));
        }

        UserRepository::create(&self.pool, user)
            .await
            .map_err(Self::map_database_error)
    }

    /// Tìm tài khoản theo ID.
    /// Find a user account by ID.
    pub async fn find_by_id(&self, id: u64) -> Result<User, AppError> {
        UserRepository::find_by_id(&self.pool, id)
            .await
            .map_err(Self::map_database_error)?
            .ok_or(AppError::NotFound)
    }

    /// Tìm tài khoản theo username.
    /// Find a user account by username.
    pub async fn find_by_username(&self, username: &str) -> Result<User, AppError> {
        UserRepository::find_by_username(&self.pool, username)
            .await
            .map_err(Self::map_database_error)?
            .ok_or(AppError::NotFound)
    }

    /// Tìm tài khoản theo email.
    /// Find a user account by email.
    pub async fn find_by_email(&self, email: &str) -> Result<User, AppError> {
        UserRepository::find_by_email(&self.pool, email)
            .await
            .map_err(Self::map_database_error)?
            .ok_or(AppError::NotFound)
    }

    /// Lấy danh sách tất cả tài khoản người dùng.
    /// Retrieve all user accounts.
    pub async fn find_all(&self) -> Result<Vec<User>, AppError> {
        UserRepository::find_all(&self.pool)
            .await
            .map_err(Self::map_database_error)
    }

    /// Cập nhật trạng thái hoạt động của tài khoản.
    /// Update the active status of a user account.
    pub async fn update_active_status(&self, id: u64, is_active: bool) -> Result<(), AppError> {
        let updated = UserRepository::update_active_status(&self.pool, id, is_active)
            .await
            .map_err(Self::map_database_error)?;

        if !updated {
            return Err(AppError::NotFound);
        }

        Ok(())
    }

    /// Cập nhật password hash của tài khoản.
    /// Update the password hash of a user account.
    pub async fn update_password_hash(&self, id: u64, password_hash: &str) -> Result<(), AppError> {
        if password_hash.trim().is_empty() {
            return Err(AppError::BadRequest(
                "Password hash cannot be empty".to_string(),
            ));
        }

        let updated = UserRepository::update_password_hash(&self.pool, id, password_hash)
            .await
            .map_err(Self::map_database_error)?;

        if !updated {
            return Err(AppError::NotFound);
        }

        Ok(())
    }

    /// Validate and update the registered customer profile through AppError.
    /// Kiểm tra và cập nhật hồ sơ customer qua AppError thống nhất.
    pub async fn update_profile(
        &self,
        id: u64,
        profile: &super::model::UserProfileFields,
    ) -> Result<User, AppError> {
        if profile
            .full_name
            .as_ref()
            .is_some_and(|s| s.chars().count() > 255)
            || profile
                .phone
                .as_ref()
                .is_some_and(|s| s.chars().count() > 40)
            || profile
                .customer_code
                .as_ref()
                .is_some_and(|s| s.is_empty() || s.chars().count() > 64)
        {
            return Err(AppError::BadRequest("Invalid profile field length".into()));
        }
        self.find_by_id(id).await?;
        UserRepository::update_profile(&self.pool, id, profile)
            .await
            .map_err(AppError::from)?;
        self.find_by_id(id).await
    }

    /// Chuyển lỗi SQLx thành lỗi ứng dụng.
    /// Convert SQLx errors into application errors.
    fn map_database_error(error: sqlx::Error) -> AppError {
        match error {
            sqlx::Error::Database(database_error) => {
                if database_error.is_unique_violation() {
                    tracing::warn!("User creation failed because username or email already exists");

                    AppError::Conflict("Username or email already exists".to_string())
                } else {
                    tracing::error!(
                        error = %database_error,
                        "User database operation failed"
                    );

                    AppError::InternalServerError("Database operation failed".to_string())
                }
            }

            sqlx::Error::RowNotFound => AppError::NotFound,

            other => {
                tracing::error!(
                    error = %other,
                    "User database operation failed"
                );

                AppError::InternalServerError("Database operation failed".to_string())
            }
        }
    }
}
