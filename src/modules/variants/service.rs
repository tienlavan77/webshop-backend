//! Product variant persistence service.
//! Service persistence biến thể sản phẩm.
use super::dto::{CreateVariantRequest, VariantResponse};
use crate::shared::error::AppError;
use sqlx::MySqlPool;
/// Variant service.
/// Service biến thể.
#[derive(Clone)]
pub struct VariantService {
    pool: MySqlPool,
}
impl VariantService {
    /// Create a variant service.
    /// Tạo service biến thể.
    pub fn new(pool: MySqlPool) -> Self {
        Self { pool }
    }
    /// Validate and create a product variant.
    /// Kiểm tra và tạo biến thể sản phẩm.
    pub async fn create(&self, r: CreateVariantRequest) -> Result<VariantResponse, AppError> {
        if r.sku.trim().is_empty()
            || r.variant_name.trim().is_empty()
            || r.price < 0.0
            || !r.price.is_finite()
        {
            return Err(AppError::BadRequest(
                "SKU, variant name and non-negative price are required".into(),
            ));
        }
        let id=sqlx::query("INSERT INTO product_variants (product_id,sku,variant_name,price,compare_at_price,cost_price) VALUES (?,?,?,?,?,?)").bind(r.product_id).bind(&r.sku).bind(&r.variant_name).bind(r.price).bind(r.compare_at_price).bind(r.cost_price).execute(&self.pool).await.map_err(|e|match e{sqlx::Error::Database(d) if d.is_unique_violation()=>AppError::Conflict("SKU already exists".into()),_=>AppError::InternalServerError("Database operation failed".into())})?.last_insert_id();
        sqlx::query_as("SELECT id,product_id,sku,variant_name,price,compare_at_price,cost_price,status FROM product_variants WHERE id=?").bind(id).fetch_one(&self.pool).await.map_err(|_|AppError::InternalServerError("Database operation failed".into()))
    }
}
