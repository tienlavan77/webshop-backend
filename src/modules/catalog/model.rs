//! Product catalog persistence models.
//! Model persistence cho catalog sản phẩm.
use serde::{Deserialize, Serialize};

/// Product record stored in the catalog.
/// Bản ghi sản phẩm trong catalog.
#[derive(Debug, Clone, Serialize, Deserialize, sqlx::FromRow)]
pub struct Product {
    pub id: u64,
    pub product_code: String,
    pub name: String,
    pub slug: String,
    pub product_type: String,
    pub description: Option<String>,
    pub brand_id: Option<u64>,
    pub status: String,
    pub visibility: String,
    pub is_featured: bool,
}

/// New product input for persistence.
/// Dữ liệu tạo sản phẩm mới.
#[derive(Debug, Clone)]
pub struct NewProduct {
    pub product_code: String,
    pub name: String,
    pub slug: String,
    pub product_type: String,
    pub description: Option<String>,
    pub brand_id: Option<u64>,
    pub status: String,
    pub visibility: String,
    pub is_featured: bool,
}
