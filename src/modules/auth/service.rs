//! Authentication service coordinating password checks, tokens and legacy password upgrades.
//! Service xác thực: kiểm tra mật khẩu, cấp token và nâng cấp hash WordPress an toàn.

use sqlx::MySqlPool;

use crate::{
    config::AuthSettings,
    modules::{
        auth::{
            dto::{
                LoginRequest, LoginResponse, RefreshTokenRequest, RefreshTokenResponse,
                RegisterRequest, RegisterResponse,
            },
            refresh_service::RefreshTokenService,
            token::generate_access_token,
        },
        users::repository::UserRepository,
    },
    shared::{
        error::AppError,
        security::password::{hash_password, verify_password},
    },
};

#[derive(Clone)]
pub struct AuthService {
    pool: MySqlPool,
    settings: AuthSettings,
}

impl AuthService {
    /// Khởi tạo AuthService với database pool và cấu hình JWT.
    /// Initialize AuthService with the database pool and JWT settings.
    pub fn new(pool: MySqlPool, settings: AuthSettings) -> Self {
        Self { pool, settings }
    }

    /// Return a copy of the JWT settings used by authentication middleware.
    pub fn settings(&self) -> &AuthSettings {
        &self.settings
    }

    /// Xác thực tài khoản và tạo access token cùng refresh token.
    /// Authenticate a user and issue both access and refresh tokens.
    pub async fn login(&self, request: &LoginRequest) -> Result<LoginResponse, AppError> {
        if request.username.trim().is_empty() || request.password.is_empty() {
            tracing::warn!("Login rejected: empty username or password");

            return Err(AppError::BadRequest(
                "Username and password cannot be empty".to_string(),
            ));
        }

        // Tìm tài khoản theo username.
        // Find the account by username.
        let user = UserRepository::find_by_username(&self.pool, request.username.trim())
            .await
            .map_err(|error| {
                tracing::error!("Database user lookup failed: {}", error);
                AppError::InternalServerError("Could not retrieve user".to_string())
            })?;

        let user = match user {
            Some(user) => user,
            None => {
                tracing::warn!("Login rejected: username not found");
                return Err(AppError::Unauthorized);
            }
        };

        // Kiểm tra trạng thái tài khoản.
        // Check whether the account is active.
        if !user.is_active {
            tracing::warn!("Login rejected: account is inactive");
            return Err(AppError::Unauthorized);
        }

        // Kiểm tra mật khẩu.
        // Verify the password.
        let password_matches =
            verify_password(&request.password, &user.password_hash).map_err(|error| {
                tracing::error!("Password verification failed: {}", error);
                AppError::InternalServerError("Password verification failed".to_string())
            })?;

        if !password_matches {
            tracing::warn!("Login rejected: password does not match");
            return Err(AppError::Unauthorized);
        }

        // Upgrade only after a successful legacy verification and never overwrite a concurrent password change.
        // Chỉ nâng cấp khi xác minh thành công; không ghi đè thay đổi mật khẩu đồng thời.
        if !user.password_hash.starts_with("$argon2id$") {
            let upgraded = hash_password(&request.password)
                .map_err(|_| AppError::InternalServerError("Password upgrade failed".into()))?;
            let changed = sqlx::query("UPDATE users SET password_hash=? WHERE id=? AND BINARY password_hash=BINARY ? AND is_active=TRUE")
                .bind(upgraded).bind(user.id).bind(&user.password_hash).execute(&self.pool).await.map_err(Self::map_database_error)?;
            if changed.rows_affected() != 1 {
                return Err(AppError::Unauthorized);
            }
        }

        tracing::info!("Login credentials verified for user_id={}", user.id);

        // Tạo JWT access token.
        // Generate a JWT access token.
        let access_token = generate_access_token(user.id, &self.settings).map_err(|error| {
            tracing::error!(error = ?error, "Access token generation failed");
            error
        })?;

        // Phát hành refresh token và lưu hash vào database.
        // Issue a refresh token and persist only its hash in the database.
        let refresh_token_service =
            RefreshTokenService::new(self.pool.clone(), self.settings.clone());

        let refresh_token = refresh_token_service.issue(user.id).await?;

        // Trả cả hai token cho client.
        // Return both tokens to the client.
        Ok(LoginResponse {
            access_token: access_token.access_token,
            refresh_token: refresh_token.refresh_token,
            token_type: access_token.token_type,
            expires_in: access_token.expires_in,
            refresh_expires_in: refresh_token.expires_in,
        })
    }
    /// Refresh access and refresh tokens using a valid refresh token.
    /// Cấp lại access token và refresh token bằng refresh token hợp lệ.
    pub async fn refresh(
        &self,
        request: &RefreshTokenRequest,
    ) -> Result<RefreshTokenResponse, AppError> {
        // Reject an empty refresh token.
        // Từ chối refresh token rỗng.
        if request.refresh_token.trim().is_empty() {
            return Err(AppError::Unauthorized);
        }

        let refresh_service = RefreshTokenService::new(self.pool.clone(), self.settings.clone());

        // Validate the old refresh token to retrieve its owner.
        // Xác thực refresh token cũ để lấy user_id.
        let old_token = refresh_service.validate(&request.refresh_token).await?;

        let user_id = old_token.user_id;

        // Rotate the old refresh token and issue a new one.
        // Thu hồi refresh token cũ và cấp refresh token mới.
        let new_refresh_token = refresh_service.rotate(&request.refresh_token).await?;

        // Generate a new access token for the same user.
        // Tạo access token mới cho cùng người dùng.
        let access_token = generate_access_token(user_id, &self.settings).map_err(|error| {
            tracing::error!(error = ?error, "Access token generation failed");
            error
        })?;

        // Return the newly issued tokens.
        // Trả về hai token vừa được cấp.
        Ok(RefreshTokenResponse {
            access_token: access_token.access_token,
            refresh_token: new_refresh_token.refresh_token,
            token_type: access_token.token_type,
            expires_in: access_token.expires_in,
            refresh_expires_in: new_refresh_token.expires_in,
        })
    }

    /// Revoke the refresh token when a user logs out.
    /// Thu hồi refresh token khi người dùng đăng xuất.
    pub async fn logout(&self, request: &RefreshTokenRequest) -> Result<(), AppError> {
        // Reject an empty refresh token.
        // Từ chối refresh token rỗng.
        if request.refresh_token.trim().is_empty() {
            return Err(AppError::Unauthorized);
        }

        // Create the refresh token service.
        // Khởi tạo refresh token service.
        let refresh_service = RefreshTokenService::new(self.pool.clone(), self.settings.clone());

        // Revoke the supplied refresh token.
        // Thu hồi refresh token được gửi lên.
        refresh_service.revoke(&request.refresh_token).await?;

        tracing::info!("User logout completed");

        Ok(())
    }

    /// Revoke all active refresh tokens belonging to the user.
    /// Thu hồi tất cả refresh token còn hiệu lực của người dùng.
    pub async fn logout_all(&self, request: &RefreshTokenRequest) -> Result<(), AppError> {
        // Reject an empty refresh token.
        // Từ chối refresh token rỗng.
        if request.refresh_token.trim().is_empty() {
            return Err(AppError::Unauthorized);
        }

        // Create the refresh token service.
        // Khởi tạo refresh token service.
        let refresh_service = RefreshTokenService::new(self.pool.clone(), self.settings.clone());

        // Validate the supplied token to identify its owner.
        // Xác thực token được gửi lên để xác định chủ sở hữu.
        let token = refresh_service.validate(&request.refresh_token).await?;

        // Revoke every active refresh token belonging to this user.
        // Thu hồi toàn bộ refresh token còn hiệu lực của người dùng này.
        refresh_service.revoke_all_for_user(token.user_id).await?;

        tracing::info!(user_id = token.user_id, "All user sessions revoked");

        Ok(())
    }

    /// Đăng ký tài khoản mới và gán role customer nguyên tử.
    /// Register an account and atomically assign the customer role.
    pub async fn register(&self, request: &RegisterRequest) -> Result<RegisterResponse, AppError> {
        let username = request.username.trim();
        let email = request.email.trim();

        if username.is_empty() {
            return Err(AppError::BadRequest("Username cannot be empty".to_string()));
        }

        if email.is_empty() {
            return Err(AppError::BadRequest("Email cannot be empty".to_string()));
        }

        if request.password.is_empty() {
            return Err(AppError::BadRequest("Password cannot be empty".to_string()));
        }

        if username.len() > 100 {
            return Err(AppError::BadRequest(
                "Username must not exceed 100 bytes".to_string(),
            ));
        }

        if email.len() > 191 || !email.contains('@') {
            return Err(AppError::BadRequest("Invalid email address".to_string()));
        }

        if request
            .full_name
            .as_ref()
            .is_some_and(|s| s.chars().count() > 255)
            || request
                .phone
                .as_ref()
                .is_some_and(|s| s.chars().count() > 40)
        {
            return Err(AppError::BadRequest(
                "Profile field exceeds allowed length".into(),
            ));
        }

        // Hash mật khẩu trước khi lưu vào database.
        // Hash the password before storing it in the database.
        let password_hash = hash_password(&request.password).map_err(|error| {
            tracing::error!("Password hashing failed: {}", error);
            AppError::InternalServerError("Could not hash password".to_string())
        })?;
        tracing::debug!(
            password_length = request.password.len(),
            hash_length = password_hash.len(),
            "Registration password processed"
        );
        // Bắt đầu transaction để tạo user và gán role nguyên tử.
        // Start a transaction to atomically create the user and assign a role.
        let mut transaction = self
            .pool
            .begin()
            .await
            .map_err(|error| Self::map_database_error(error))?;

        // Tạo tài khoản mới.
        // Create the new user account.
        let insert_result = sqlx::query(
            r#"
            INSERT INTO users (
                username,
                email,
                password_hash,
                account_status,
                is_active
            )
            VALUES (?, ?, ?, 'active', TRUE)
            "#,
        )
        .bind(username)
        .bind(email)
        .bind(&password_hash)
        .execute(&mut *transaction)
        .await
        .map_err(Self::map_database_error)?;

        let user_id = insert_result.last_insert_id();
        sqlx::query("INSERT INTO user_profiles(user_id,full_name,phone) VALUES(?,?,?)")
            .bind(user_id)
            .bind(request.full_name.as_deref())
            .bind(request.phone.as_deref())
            .execute(&mut *transaction)
            .await
            .map_err(Self::map_database_error)?;

        // Tìm role mặc định dành cho tài khoản mới.
        // Find the default role for newly registered accounts.
        let role_id: u64 = sqlx::query_scalar("SELECT id FROM roles WHERE role_key = ?")
            .bind("customer")
            .fetch_one(&mut *transaction)
            .await
            .map_err(Self::map_database_error)?;

        // Gán role user cho tài khoản vừa tạo.
        // Assign the user role to the newly created account.
        sqlx::query(
            r#"
            INSERT INTO user_roles (user_id, role_id)
            VALUES (?, ?)
            "#,
        )
        .bind(user_id)
        .bind(role_id)
        .execute(&mut *transaction)
        .await
        .map_err(Self::map_database_error)?;

        // Hoàn tất transaction.
        // Commit the transaction.
        transaction
            .commit()
            .await
            .map_err(Self::map_database_error)?;

        Ok(RegisterResponse {
            id: user_id,
            username: username.to_string(),
            email: email.to_string(),
        })
    }

    /// Chuyển lỗi SQLx thành lỗi ứng dụng.
    /// Map SQLx errors into application errors.
    fn map_database_error(error: sqlx::Error) -> AppError {
        match error {
            sqlx::Error::Database(database_error) if database_error.is_unique_violation() => {
                AppError::Conflict("Username or email already exists".to_string())
            }

            sqlx::Error::RowNotFound => {
                AppError::InternalServerError("Required database record was not found".to_string())
            }

            other => {
                tracing::error!("Database operation failed: {}", other);

                AppError::InternalServerError("Database operation failed".to_string())
            }
        }
    }
}
