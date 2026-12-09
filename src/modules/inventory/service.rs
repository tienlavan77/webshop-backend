//! Inventory transaction service with row-level locking.
//! Service transaction tồn kho với khóa dòng.
use super::dto::{AdjustStockRequest, StockResponse};
use crate::shared::error::AppError;
use sqlx::MySqlPool;

/// Inventory service coordinating atomic stock changes.
/// Service inventory điều phối thay đổi stock nguyên tử.
#[derive(Clone)]
pub struct InventoryService {
    pool: MySqlPool,
}
impl InventoryService {
    /// Create inventory service from the shared pool.
    /// Tạo service inventory từ pool dùng chung.
    pub fn new(pool: MySqlPool) -> Self {
        Self { pool }
    }
    /// Adjust stock while locking the target row and recording the movement.
    /// Khóa dòng stock, cập nhật nguyên tử và ghi movement.
    pub async fn adjust(&self, r: AdjustStockRequest) -> Result<StockResponse, AppError> {
        if r.quantity == 0.0 || !r.quantity.is_finite() || r.movement_type.trim().is_empty() {
            return Err(AppError::BadRequest(
                "Quantity and movement type are required".into(),
            ));
        }
        let mut tx = self
            .pool
            .begin()
            .await
            .map_err(|_| AppError::InternalServerError("Database operation failed".into()))?;
        let row:Option<(f64,f64)>=sqlx::query_as("SELECT quantity_on_hand,quantity_reserved FROM inventory_stocks WHERE warehouse_id=? AND product_variant_id=? FOR UPDATE").bind(r.warehouse_id).bind(r.product_variant_id).fetch_optional(&mut *tx).await.map_err(|_|AppError::InternalServerError("Database operation failed".into()))?;
        let Some((on_hand, reserved)) = row else {
            return Err(AppError::NotFound);
        };
        let next = on_hand + r.quantity;
        if next < reserved || next < 0.0 {
            return Err(AppError::Conflict("Insufficient available stock".into()));
        }
        sqlx::query("UPDATE inventory_stocks SET quantity_on_hand=? WHERE warehouse_id=? AND product_variant_id=?").bind(next).bind(r.warehouse_id).bind(r.product_variant_id).execute(&mut *tx).await.map_err(|_|AppError::InternalServerError("Database operation failed".into()))?;
        sqlx::query("INSERT INTO inventory_movements (entity_type,entity_id,name,code,meta_key,meta_value,status) VALUES ('stock',?,? ,?,?,?,'active')").bind(r.product_variant_id).bind(r.movement_type).bind(r.warehouse_id.to_string()).bind("quantity").bind(r.quantity.to_string()).execute(&mut *tx).await.map_err(|_|AppError::InternalServerError("Database operation failed".into()))?;
        tx.commit()
            .await
            .map_err(|_| AppError::InternalServerError("Database operation failed".into()))?;
        Ok(StockResponse {
            warehouse_id: r.warehouse_id,
            product_variant_id: r.product_variant_id,
            quantity_on_hand: next,
            quantity_reserved: reserved,
        })
    }
}
