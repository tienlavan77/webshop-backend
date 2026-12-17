//! Order command contracts use exact amounts, explicit idempotency UUIDs and parent-scoped IDs.
use crate::modules::accounts::dto::Pagination;
use serde::Deserialize;

/// Order collection filters combine bounded pagination with an optional exact status.
#[derive(Deserialize, Default)]
#[serde(deny_unknown_fields)]
pub struct OrderFilter {
    pub page: Option<u64>,
    pub per_page: Option<u64>,
    pub status: Option<String>,
}
impl OrderFilter {
    /// Validate the requested status and delegate page bounds to the shared pagination contract.
    pub fn bounds(&self) -> Result<(u64, u64, u64), crate::shared::error::AppError> {
        if let Some(status) = &self.status {
            if !matches!(
                status.as_str(),
                "draft"
                    | "pending"
                    | "on-hold"
                    | "processing"
                    | "paid"
                    | "completed"
                    | "cancelled"
                    | "refunded"
                    | "failed"
            ) {
                return Err(crate::shared::error::AppError::BadRequest(
                    "Invalid order status".into(),
                ));
            }
        }
        Pagination {
            page: self.page,
            per_page: self.per_page,
        }
        .bounds()
    }
}

/// Create a draft from server-priced variants; customer and guest identities are explicit.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NewOrder {
    pub request_id: String,
    pub user_id: Option<String>,
    pub customer_email: Option<String>,
    pub currency_code: String,
    pub items: Vec<Item>,
    pub customer_note: Option<String>,
}
/// Requested quantity is decimal; all unit prices are resolved by the server.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Item {
    pub variant_id: String,
    pub quantity: String,
}
/// State transitions require the previous state to reject stale administration requests.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Transition {
    pub expected_status: String,
    pub status: String,
}
/// Append-only order notes distinguish public/customer-visible content from internal notes.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Note {
    pub content: String,
    pub is_customer_visible: Option<bool>,
}
/// Manual payment records are idempotent under the locked order; no external gateway is called.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Payment {
    pub request_id: String,
    pub amount: String,
    pub method_code: String,
    pub method_title: Option<String>,
}
/// Refund allocations can refer to an order item; ownership is verified transactionally.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RefundItem {
    pub order_item_id: String,
    pub amount: String,
    pub quantity: Option<String>,
}
/// Manual refund recordings must match collected funds and their item allocation totals.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Refund {
    pub request_id: String,
    pub payment_id: Option<String>,
    pub amount: String,
    pub reason: Option<String>,
    pub items: Vec<RefundItem>,
}
/// A whole-order shipment record; partial shipment items require additional schema before support.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Shipment {
    pub request_id: String,
    pub method_code: String,
    pub carrier: Option<String>,
    pub tracking_number: Option<String>,
}

/// Draft line quantity changes do not accept client-controlled unit price or totals.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Quantity {
    pub quantity: String,
}
