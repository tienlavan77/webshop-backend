use sqlx::MySqlPool;

use crate::{config::AuthSettings, modules::auth::service::AuthService};

/// Trạng thái dùng chung của toàn bộ ứng dụng.
/// Shared application state available to all application components.
#[derive(Clone)]
pub struct AppState {
    /// Connection pool dùng để truy cập MariaDB.
    /// Database connection pool used to access MariaDB.
    pub db: MySqlPool,

    /// Service quản lý xác thực.
    /// Service for managing authentication.
    pub auth: AuthService,
}

impl AppState {
    /// Tạo application state từ database pool và cấu hình xác thực.
    /// Create application state from a database pool and authentication settings.
    pub fn new(db: MySqlPool, auth_settings: AuthSettings) -> Self {
        let auth = AuthService::new(db.clone(), auth_settings);

        Self { db, auth }
    }
}
