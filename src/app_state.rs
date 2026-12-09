use sqlx::MySqlPool;

use crate::{
    config::AuthSettings,
    modules::{
        auth::service::AuthService, catalog::service::ProductService,
        customers::service::CustomerService,
    },
};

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
    /// Service quản lý customer.
    /// Service for managing customer profiles.
    pub customers: CustomerService,
    /// Service quản lý catalog sản phẩm.
    /// Service for managing the product catalog.
    pub products: ProductService,
}

impl AppState {
    /// Tạo application state từ database pool và cấu hình xác thực.
    /// Create application state from a database pool and authentication settings.
    pub fn new(db: MySqlPool, auth_settings: AuthSettings) -> Self {
        let auth = AuthService::new(db.clone(), auth_settings);
        let customers = CustomerService::new(db.clone());
        let products = ProductService::new(db.clone());

        Self {
            db,
            auth,
            customers,
            products,
        }
    }
}
