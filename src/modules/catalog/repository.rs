//! SQLx repository for product catalog records.
//! Repository SQLx cho sản phẩm catalog.
use super::model::{NewProduct, Product};
use sqlx::MySqlPool;

/// Product repository operations.
/// Các thao tác repository sản phẩm.
pub struct ProductRepository;
impl ProductRepository {
    /// Insert a product and return the persisted row.
    /// Thêm sản phẩm và trả về bản ghi đã lưu.
    pub async fn create(pool: &MySqlPool, p: &NewProduct) -> Result<Product, sqlx::Error> {
        let r=sqlx::query("INSERT INTO products (product_code,name,slug,product_type,description,brand_id,status,visibility,is_featured) VALUES (?,?,?,?,?,?,?,?,?)").bind(&p.product_code).bind(&p.name).bind(&p.slug).bind(&p.product_type).bind(&p.description).bind(p.brand_id).bind(&p.status).bind(&p.visibility).bind(p.is_featured).execute(pool).await?;
        Self::find_by_id(pool, r.last_insert_id())
            .await?
            .ok_or(sqlx::Error::RowNotFound)
    }
    /// Find a product by ID.
    /// Tìm sản phẩm theo ID.
    pub async fn find_by_id(pool: &MySqlPool, id: u64) -> Result<Option<Product>, sqlx::Error> {
        sqlx::query_as("SELECT id,product_code,name,slug,product_type,description,brand_id,status,visibility,is_featured FROM products WHERE id=? LIMIT 1").bind(id).fetch_optional(pool).await
    }
    /// List products in stable order.
    /// Liệt kê sản phẩm theo thứ tự ổn định.
    pub async fn find_all(pool: &MySqlPool) -> Result<Vec<Product>, sqlx::Error> {
        sqlx::query_as("SELECT id,product_code,name,slug,product_type,description,brand_id,status,visibility,is_featured FROM products ORDER BY id ASC").fetch_all(pool).await
    }
}
