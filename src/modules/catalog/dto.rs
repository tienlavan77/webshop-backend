//! Product catalog API DTOs.
//! DTO API cho catalog sản phẩm.
use serde::{Deserialize, Serialize};

/// Product creation request.
/// Request tạo sản phẩm.
#[derive(Debug, Deserialize)]
pub struct CreateProductRequest {
    pub product_code: String,
    pub name: String,
    pub slug: String,
    pub product_type: Option<String>,
    pub description: Option<String>,
    pub brand_id: Option<u64>,
    pub status: Option<String>,
    pub visibility: Option<String>,
    pub is_featured: Option<bool>,
}

/// Product response returned by catalog APIs.
/// Response sản phẩm trả về từ API catalog.
#[derive(Debug, Serialize)]
pub struct ProductResponse {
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
