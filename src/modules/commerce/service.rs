//! Commerce business service.
//! Service nghiệp vụ commerce.
use super::{model::Order, repository::OrderRepository};
use crate::shared::error::AppError;
use sqlx::MySqlPool;

/// Commerce service for order queries.
/// Service commerce cho truy vấn đơn hàng.
#[derive(Clone)]
pub struct CommerceService {
    pool: MySqlPool,
}
impl CommerceService {
    /// Create commerce service from the shared database pool.
    /// Tạo service commerce từ database pool.
    pub fn new(pool: MySqlPool) -> Self {
        Self { pool }
    }
    /// List orders for administrative reporting.
    /// Liệt kê đơn hàng cho báo cáo quản trị.
    pub async fn list_orders(&self) -> Result<Vec<Order>, AppError> {
        OrderRepository::find_all(&self.pool).await.map_err(|e| {
            tracing::error!(error=%e,"Order query failed");
            AppError::InternalServerError("Database operation failed".into())
        })
    }
}
