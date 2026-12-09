//! Commerce persistence models.
//! Model persistence cho commerce.
use serde::{Deserialize, Serialize};

/// Order snapshot exposed by the commerce module.
/// Bản snapshot đơn hàng của commerce.
#[derive(Debug, Clone, Serialize, Deserialize, sqlx::FromRow)]
pub struct Order {
    pub id: u64,
    pub order_number: String,
    pub customer_id: Option<u64>,
    pub customer_email: String,
    pub currency_code: String,
    pub subtotal_amount: f64,
    pub total_amount: f64,
    pub payment_status: String,
    pub order_status: String,
}
