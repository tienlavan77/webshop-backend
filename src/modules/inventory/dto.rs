//! Inventory API DTOs.
//! DTO API tồn kho.
use serde::{Deserialize, Serialize};

/// Request to adjust stock for one warehouse/variant row.
/// Request điều chỉnh tồn kho cho một warehouse/variant.
#[derive(Debug, Deserialize)]
pub struct AdjustStockRequest {
    pub warehouse_id: u64,
    pub product_variant_id: u64,
    pub quantity: f64,
    pub movement_type: String,
    pub note: Option<String>,
}
/// Result of an inventory adjustment.
/// Kết quả điều chỉnh tồn kho.
#[derive(Debug, Serialize)]
pub struct StockResponse {
    pub warehouse_id: u64,
    pub product_variant_id: u64,
    pub quantity_on_hand: f64,
    pub quantity_reserved: f64,
}
