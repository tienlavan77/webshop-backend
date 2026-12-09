//! HTTP handlers for product catalog administration.
//! Handler HTTP cho quản trị catalog sản phẩm.
use super::{
    dto::{CreateProductRequest, ProductResponse},
    model::NewProduct,
};
use crate::{app_state::AppState, shared::error::AppError};
use axum::{
    extract::{Path, State},
    http::StatusCode,
    response::Json,
};

/// Create a product through the authenticated catalog API.
/// Tạo sản phẩm qua API catalog đã xác thực.
pub async fn create(
    State(s): State<AppState>,
    Json(r): Json<CreateProductRequest>,
) -> Result<(StatusCode, Json<ProductResponse>), AppError> {
    let p = s
        .products
        .create(NewProduct {
            product_code: r.product_code,
            name: r.name,
            slug: r.slug,
            product_type: r.product_type.unwrap_or_else(|| "simple".into()),
            description: r.description,
            brand_id: r.brand_id,
            status: r.status.unwrap_or_else(|| "draft".into()),
            visibility: r.visibility.unwrap_or_else(|| "visible".into()),
            is_featured: r.is_featured.unwrap_or(false),
        })
        .await?;
    Ok((StatusCode::CREATED, Json(to_response(p))))
}
/// List products in the catalog.
/// Liệt kê sản phẩm trong catalog.
pub async fn list(State(s): State<AppState>) -> Result<Json<Vec<ProductResponse>>, AppError> {
    Ok(Json(
        s.products
            .find_all()
            .await?
            .into_iter()
            .map(to_response)
            .collect(),
    ))
}
/// Return one product by ID.
/// Trả về một sản phẩm theo ID.
pub async fn get_by_id(
    State(s): State<AppState>,
    Path(id): Path<u64>,
) -> Result<Json<ProductResponse>, AppError> {
    Ok(Json(to_response(s.products.find_by_id(id).await?)))
}
/// Convert a product model into its API response.
/// Chuyển model sản phẩm thành response API.
fn to_response(p: super::model::Product) -> ProductResponse {
    ProductResponse {
        id: p.id,
        product_code: p.product_code,
        name: p.name,
        slug: p.slug,
        product_type: p.product_type,
        description: p.description,
        brand_id: p.brand_id,
        status: p.status,
        visibility: p.visibility,
        is_featured: p.is_featured,
    }
}
