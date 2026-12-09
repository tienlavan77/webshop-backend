//! Commerce API DTOs.
//! DTO API cho commerce.
use super::model::Order;
use serde::Serialize;

/// Order response returned to administrators.
/// Response đơn hàng trả về quản trị viên.
#[derive(Debug, Serialize)]
pub struct OrderResponse {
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

/// Convert an order model into an API response.
/// Chuyển model order thành response API.
impl From<Order> for OrderResponse {
    fn from(o: Order) -> Self {
        Self {
            id: o.id,
            order_number: o.order_number,
            customer_id: o.customer_id,
            customer_email: o.customer_email,
            currency_code: o.currency_code,
            subtotal_amount: o.subtotal_amount,
            total_amount: o.total_amount,
            payment_status: o.payment_status,
            order_status: o.order_status,
        }
    }
}
