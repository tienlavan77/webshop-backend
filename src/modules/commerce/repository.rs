//! SQLx repository for orders.
//! Repository SQLx cho đơn hàng.
use super::model::Order;
use sqlx::MySqlPool;

/// Order repository operations.
/// Các thao tác repository đơn hàng.
pub struct OrderRepository;
impl OrderRepository {
    /// List orders in deterministic order for administration.
    /// Liệt kê đơn hàng theo thứ tự ổn định cho quản trị.
    pub async fn find_all(pool: &MySqlPool) -> Result<Vec<Order>, sqlx::Error> {
        sqlx::query_as("SELECT id,order_number,customer_id,customer_email,currency_code,subtotal_amount,total_amount,payment_status,order_status FROM orders ORDER BY id DESC").fetch_all(pool).await
    }
}
