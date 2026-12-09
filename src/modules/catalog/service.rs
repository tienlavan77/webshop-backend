//! Product catalog business validation service.
//! Service validation nghiệp vụ catalog sản phẩm.
use super::{
    model::{NewProduct, Product},
    repository::ProductRepository,
};
use crate::shared::error::AppError;
use sqlx::MySqlPool;

/// Product catalog service.
/// Service catalog sản phẩm.
#[derive(Clone)]
pub struct ProductService {
    pool: MySqlPool,
}
impl ProductService {
    /// Create the catalog service.
    /// Tạo service catalog.
    pub fn new(pool: MySqlPool) -> Self {
        Self { pool }
    }
    /// Validate and create a product.
    /// Kiểm tra và tạo sản phẩm.
    pub async fn create(&self, p: NewProduct) -> Result<Product, AppError> {
        if p.product_code.trim().is_empty() || p.name.trim().is_empty() || p.slug.trim().is_empty()
        {
            return Err(AppError::BadRequest(
                "Product code, name and slug are required".into(),
            ));
        }
        if p.product_code.len() > 100 || p.name.len() > 255 || p.slug.len() > 255 {
            return Err(AppError::BadRequest(
                "Product field exceeds allowed length".into(),
            ));
        }
        ProductRepository::create(&self.pool, &p)
            .await
            .map_err(Self::map)
    }
    /// Find a product by ID.
    /// Tìm sản phẩm theo ID.
    pub async fn find_by_id(&self, id: u64) -> Result<Product, AppError> {
        ProductRepository::find_by_id(&self.pool, id)
            .await
            .map_err(Self::map)?
            .ok_or(AppError::NotFound)
    }
    /// List catalog products.
    /// Liệt kê sản phẩm catalog.
    pub async fn find_all(&self) -> Result<Vec<Product>, AppError> {
        ProductRepository::find_all(&self.pool)
            .await
            .map_err(Self::map)
    }
    /// Map database errors to safe application errors.
    /// Chuyển lỗi database thành lỗi ứng dụng an toàn.
    fn map(e: sqlx::Error) -> AppError {
        match e {
            sqlx::Error::Database(d) if d.is_unique_violation() => {
                AppError::Conflict("Product code or slug already exists".into())
            }
            other => {
                tracing::error!(error=%other,"Product database operation failed");
                AppError::InternalServerError("Database operation failed".into())
            }
        }
    }
}
