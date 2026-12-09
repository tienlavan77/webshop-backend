//! Product variant API DTOs.
//! DTO API biến thể sản phẩm.
use serde::{Deserialize, Serialize};
/// Create variant request.
/// Request tạo biến thể.
#[derive(Debug, Deserialize)]
pub struct CreateVariantRequest {
    pub product_id: u64,
    pub sku: String,
    pub variant_name: String,
    pub price: f64,
    pub compare_at_price: Option<f64>,
    pub cost_price: Option<f64>,
}
/// Variant response.
/// Response biến thể.
#[derive(Debug, Serialize, sqlx::FromRow)]
pub struct VariantResponse {
    pub id: u64,
    pub product_id: u64,
    pub sku: String,
    pub variant_name: String,
    pub price: f64,
    pub compare_at_price: Option<f64>,
    pub cost_price: Option<f64>,
    pub status: String,
}
