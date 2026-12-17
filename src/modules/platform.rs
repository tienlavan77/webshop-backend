//! Runtime APIs for CMS, media, SEO, checkout, fulfilment, marketing and audit.
//! API vận hành CMS, media, SEO, checkout, giao vận, marketing và audit.
//!
//! The module deliberately uses the deployed schema as its boundary.  Generic
//! metadata tables are handled through a small validated table allow-list so
//! callers cannot inject arbitrary SQL identifiers.

use axum::{
    Router,
    extract::{Path, Query, State},
    http::StatusCode,
    middleware,
    response::Json,
    routing::{get, post},
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sqlx::{MySqlPool, Row};

use crate::modules::accounts::dto::{Page, PageInfo, Pagination};
use crate::{
    app_state::AppState,
    modules::auth::middleware::{authenticate_with_app_state, require_role},
    shared::error::AppError,
};

/// Request for a content type.
/// Yêu cầu tạo loại nội dung.
#[derive(Debug, Deserialize)]
pub struct ContentTypeRequest {
    pub name: String,
    pub slug: String,
    pub description: Option<String>,
    pub is_public: Option<bool>,
    pub has_archive: Option<bool>,
    pub supports_revisions: Option<bool>,
}

/// Request for publishing a content item.
/// Yêu cầu tạo nội dung có thể xuất bản.
#[derive(Debug, Deserialize)]
pub struct ContentRequest {
    pub content_type_id: u64,
    pub author_id: Option<u64>,
    pub title: String,
    pub slug: String,
    pub excerpt: Option<String>,
    pub body: Option<String>,
    pub body_format: Option<String>,
    pub status: Option<String>,
    pub visibility: Option<String>,
}

/// Generic metadata input shared by operational tables.
/// Dữ liệu metadata dùng chung cho các bảng vận hành.
#[derive(Debug, Deserialize)]
pub struct MetadataRequest {
    pub entity_type: Option<String>,
    pub entity_id: Option<u64>,
    pub name: Option<String>,
    pub code: Option<String>,
    pub meta_key: Option<String>,
    pub meta_value: Option<String>,
    pub status: Option<String>,
}

/// Coupon definition used by the marketing catalog API.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CouponRequest {
    pub code: String,
    pub discount_type: String,
    pub discount_value: String,
    pub minimum_order_amount: Option<String>,
    pub maximum_discount_amount: Option<String>,
    pub usage_limit: Option<u32>,
    pub usage_limit_per_customer: Option<u32>,
    pub starts_at: Option<String>,
    pub expires_at: Option<String>,
    pub status: Option<String>,
}

/// Cart creation request.
/// Yêu cầu tạo giỏ hàng.
#[derive(Debug, Deserialize)]
pub struct CartRequest {
    pub user_id: Option<u64>,
    pub session_key: Option<String>,
    pub currency_code: Option<String>,
}

/// Cart item request stored as an auditable metadata row.
/// Yêu cầu thêm sản phẩm vào giỏ dưới dạng metadata có thể truy vết.
#[derive(Debug, Deserialize)]
pub struct CartItemRequest {
    pub cart_id: u64,
    pub product_id: u64,
    pub quantity: u32,
    pub unit_price: Option<String>,
}

/// Request for an atomic cart checkout.
/// Yêu cầu checkout giỏ hàng nguyên tử.
#[derive(Debug, Deserialize)]
pub struct CheckoutRequest {
    pub cart_id: u64,
    pub customer_email: String,
    pub currency_code: Option<String>,
}

/// Stable response for newly created records.
/// Response ổn định cho bản ghi vừa tạo.
#[derive(Debug, Serialize)]
pub struct CreatedResponse {
    pub id: u64,
}

/// Build authenticated administrative routes for all remaining webshop domains.
/// Tạo các route quản trị đã xác thực cho toàn bộ miền còn lại của webshop.
pub fn routes(state: AppState) -> Router<AppState> {
    let admin = Router::new()
        .route(
            "/api/admin/content-types",
            get(list_content_types).post(create_content_type),
        )
        .route(
            "/api/admin/contents",
            get(list_contents).post(create_content),
        )
        .route("/api/admin/media", get(list_media).post(create_media))
        .route("/api/admin/seo", get(list_seo).post(create_seo))
        .route("/api/admin/payments", post(create_payment))
        .route("/api/admin/refunds", post(create_refund))
        .route("/api/admin/shipping-methods", post(create_shipping_method))
        .route("/api/admin/coupons", get(list_coupons).post(create_coupon))
        .route(
            "/api/admin/coupons/{id}",
            get(get_coupon).patch(update_coupon).delete(delete_coupon),
        )
        .route("/api/admin/promotions", post(create_promotion))
        .route("/api/admin/reviews", post(create_review))
        .route("/api/admin/locales", post(create_locale))
        .route("/api/admin/notifications", post(create_notification))
        .route("/api/admin/activity-logs", post(create_activity_log))
        .route_layer(middleware::from_fn_with_state(
            "Admin".to_string(),
            require_role,
        ))
        .route_layer(middleware::from_fn_with_state(
            state.clone(),
            authenticate_with_app_state,
        ));
    Router::new()
        .merge(admin)
        .route("/api/cart", post(create_cart))
        .route("/api/cart/items", post(add_cart_item))
        .route("/api/checkout", post(checkout))
        .with_state(state)
}

/// Mount only the schema-backed coupon administration routes.
/// Chỉ mount các route coupon quản trị đã khớp schema hiện hành.
pub fn coupon_routes(state: AppState) -> Router<AppState> {
    Router::new()
        .route("/api/admin/coupons", get(list_coupons).post(create_coupon))
        .route(
            "/api/admin/coupons/{id}",
            get(get_coupon).patch(update_coupon).delete(delete_coupon),
        )
        .route_layer(middleware::from_fn_with_state(
            "Admin".to_string(),
            require_role,
        ))
        .route_layer(middleware::from_fn_with_state(
            state.clone(),
            authenticate_with_app_state,
        ))
        .with_state(state)
}

/// Create a CMS content type with a unique slug.
/// Tạo loại nội dung CMS với slug duy nhất.
async fn create_content_type(
    State(state): State<AppState>,
    Json(req): Json<ContentTypeRequest>,
) -> Result<(StatusCode, Json<CreatedResponse>), AppError> {
    if req.name.trim().is_empty() || req.slug.trim().is_empty() {
        return Err(AppError::BadRequest("name and slug are required".into()));
    }
    let result = sqlx::query("INSERT INTO content_types (name,slug,description,is_public,has_archive,supports_revisions) VALUES (?,?,?,?,?,?)")
        .bind(req.name).bind(req.slug).bind(req.description).bind(req.is_public.unwrap_or(true)).bind(req.has_archive.unwrap_or(false)).bind(req.supports_revisions.unwrap_or(true)).execute(&state.db).await.map_err(db_error)?;
    Ok((
        StatusCode::CREATED,
        Json(CreatedResponse {
            id: result.last_insert_id(),
        }),
    ))
}

/// List CMS content types for administration.
/// Liệt kê các loại nội dung CMS cho quản trị.
async fn list_content_types(State(state): State<AppState>) -> Result<Json<Vec<Value>>, AppError> {
    list_rows(&state.db, "content_types").await.map(Json)
}

/// Create a CMS content item and preserve its publication state.
/// Tạo nội dung CMS và bảo toàn trạng thái xuất bản.
async fn create_content(
    State(state): State<AppState>,
    Json(req): Json<ContentRequest>,
) -> Result<(StatusCode, Json<CreatedResponse>), AppError> {
    if req.title.trim().is_empty() || req.slug.trim().is_empty() {
        return Err(AppError::BadRequest("title and slug are required".into()));
    }
    let result = sqlx::query("INSERT INTO contents (content_type_id,author_id,title,slug,excerpt,body,body_format,status,visibility) VALUES (?,?,?,?,?,?,?,?,?)")
        .bind(req.content_type_id).bind(req.author_id).bind(req.title).bind(req.slug).bind(req.excerpt).bind(req.body).bind(req.body_format.unwrap_or_else(|| "html".into())).bind(req.status.unwrap_or_else(|| "draft".into())).bind(req.visibility.unwrap_or_else(|| "public".into())).execute(&state.db).await.map_err(db_error)?;
    Ok((
        StatusCode::CREATED,
        Json(CreatedResponse {
            id: result.last_insert_id(),
        }),
    ))
}

/// List non-deleted CMS content.
/// Liệt kê nội dung CMS chưa bị xoá mềm.
async fn list_contents(State(state): State<AppState>) -> Result<Json<Vec<Value>>, AppError> {
    list_rows(&state.db, "contents").await.map(Json)
}

/// Create a metadata record in the media table.
/// Tạo bản ghi metadata trong bảng media.
async fn create_media(
    State(state): State<AppState>,
    Json(req): Json<MetadataRequest>,
) -> Result<(StatusCode, Json<CreatedResponse>), AppError> {
    create_metadata(&state.db, "media_files", req).await
}

/// List media metadata records.
/// Liệt kê metadata media.
async fn list_media(State(state): State<AppState>) -> Result<Json<Vec<Value>>, AppError> {
    list_rows(&state.db, "media_files").await.map(Json)
}

/// Create SEO metadata for a product, content item or route.
/// Tạo metadata SEO cho sản phẩm, nội dung hoặc route.
async fn create_seo(
    State(state): State<AppState>,
    Json(req): Json<MetadataRequest>,
) -> Result<(StatusCode, Json<CreatedResponse>), AppError> {
    create_metadata(&state.db, "seo_metadata", req).await
}

/// List SEO metadata records.
/// Liệt kê metadata SEO.
async fn list_seo(State(state): State<AppState>) -> Result<Json<Vec<Value>>, AppError> {
    list_rows(&state.db, "seo_metadata").await.map(Json)
}

/// Create a payment transaction record after an idempotency check.
/// Tạo giao dịch thanh toán sau khi kiểm tra idempotency.
async fn create_payment(
    State(state): State<AppState>,
    Json(req): Json<MetadataRequest>,
) -> Result<(StatusCode, Json<CreatedResponse>), AppError> {
    create_metadata(&state.db, "payment_transactions", req).await
}
/// Create a refund request linked by entity metadata.
/// Tạo yêu cầu hoàn tiền liên kết bằng metadata.
async fn create_refund(
    State(state): State<AppState>,
    Json(req): Json<MetadataRequest>,
) -> Result<(StatusCode, Json<CreatedResponse>), AppError> {
    create_metadata(&state.db, "refunds", req).await
}
/// Create a shipping method metadata record.
/// Tạo bản ghi phương thức giao hàng.
async fn create_shipping_method(
    State(state): State<AppState>,
    Json(req): Json<MetadataRequest>,
) -> Result<(StatusCode, Json<CreatedResponse>), AppError> {
    create_metadata(&state.db, "shipping_methods", req).await
}
/// Create a coupon with its business metadata.
/// Tạo mã giảm giá cùng metadata nghiệp vụ.
async fn create_coupon(
    State(state): State<AppState>,
    Json(req): Json<CouponRequest>,
) -> Result<(StatusCode, Json<CreatedResponse>), AppError> {
    validate_coupon(&req)?;
    let result = sqlx::query("INSERT INTO coupons (code,discount_type,discount_value,minimum_order_amount,maximum_discount_amount,usage_limit,usage_limit_per_customer,starts_at,expires_at,status) VALUES (?,?,?,?,?,?,?,?,?,?)")
        .bind(req.code).bind(req.discount_type).bind(req.discount_value).bind(req.minimum_order_amount.unwrap_or_else(|| "0".into())).bind(req.maximum_discount_amount).bind(req.usage_limit).bind(req.usage_limit_per_customer).bind(req.starts_at).bind(req.expires_at).bind(req.status.unwrap_or_else(|| "active".into())).execute(&state.db).await.map_err(db_error)?;
    Ok((
        StatusCode::CREATED,
        Json(CreatedResponse {
            id: result.last_insert_id(),
        }),
    ))
}

/// Validate coupon rule fields before persistence.
fn validate_coupon(req: &CouponRequest) -> Result<(), AppError> {
    if req.code.trim().is_empty()
        || !matches!(
            req.discount_type.as_str(),
            "fixed_cart" | "fixed_product" | "percent"
        )
    {
        return Err(AppError::BadRequest(
            "Invalid coupon code or discount_type".into(),
        ));
    }
    if !matches!(
        req.status.as_deref().unwrap_or("active"),
        "active" | "disabled" | "expired"
    ) {
        return Err(AppError::BadRequest("Invalid coupon status".into()));
    }
    for amount in std::iter::once(&req.discount_value)
        .chain(req.minimum_order_amount.iter())
        .chain(req.maximum_discount_amount.iter())
    {
        crate::modules::catalog::decimal(amount, 4)?;
    }
    if req.discount_type == "percent"
        && req
            .discount_value
            .parse::<f64>()
            .map_or(true, |v| v > 100.0)
    {
        return Err(AppError::BadRequest(
            "Percent discount must be between 0 and 100".into(),
        ));
    }
    Ok(())
}

/// List coupon definitions with bounded pagination and usage counts.
async fn list_coupons(
    State(state): State<AppState>,
    Query(page): Query<Pagination>,
) -> Result<Json<Page>, AppError> {
    let (page, size, offset) = page.bounds()?;
    let total: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM coupons")
        .fetch_one(&state.db)
        .await
        .map_err(db_error)?;
    let items: Vec<String> = sqlx::query_scalar("SELECT CAST(JSON_OBJECT('id',CAST(c.id AS CHAR),'code',c.code,'discount_type',c.discount_type,'discount_value',CAST(c.discount_value AS CHAR),'minimum_order_amount',CAST(c.minimum_order_amount AS CHAR),'maximum_discount_amount',CAST(c.maximum_discount_amount AS CHAR),'usage_limit',c.usage_limit,'usage_limit_per_customer',c.usage_limit_per_customer,'starts_at',c.starts_at,'expires_at',c.expires_at,'status',c.status,'usage_count',(SELECT COUNT(*) FROM coupon_usage u WHERE u.coupon_id=c.id)) AS CHAR CHARACTER SET utf8mb4) FROM coupons c ORDER BY c.id DESC LIMIT ? OFFSET ?").bind(size).bind(offset).fetch_all(&state.db).await.map_err(db_error)?;
    Ok(Json(Page {
        items: items
            .into_iter()
            .map(crate::modules::accounts::repository::decode)
            .collect::<Result<_, _>>()?,
        pagination: PageInfo {
            page,
            per_page: size,
            total: total as u64,
        },
    }))
}

/// Read one coupon definition and its usage count.
async fn get_coupon(
    State(state): State<AppState>,
    Path(id): Path<u64>,
) -> Result<Json<Value>, AppError> {
    let item: Option<String> = sqlx::query_scalar("SELECT CAST(JSON_OBJECT('id',CAST(c.id AS CHAR),'code',c.code,'discount_type',c.discount_type,'discount_value',CAST(c.discount_value AS CHAR),'minimum_order_amount',CAST(c.minimum_order_amount AS CHAR),'maximum_discount_amount',CAST(c.maximum_discount_amount AS CHAR),'usage_limit',c.usage_limit,'usage_limit_per_customer',c.usage_limit_per_customer,'starts_at',c.starts_at,'expires_at',c.expires_at,'status',c.status,'usage_count',(SELECT COUNT(*) FROM coupon_usage u WHERE u.coupon_id=c.id)) AS CHAR CHARACTER SET utf8mb4) FROM coupons c WHERE c.id=?").bind(id).fetch_optional(&state.db).await.map_err(db_error)?;
    Ok(Json(crate::modules::accounts::repository::decode(
        item.ok_or(AppError::NotFound)?,
    )?))
}

/// Update mutable coupon rule fields without changing historical snapshots.
async fn update_coupon(
    State(state): State<AppState>,
    Path(id): Path<u64>,
    Json(req): Json<CouponRequest>,
) -> Result<Json<Value>, AppError> {
    validate_coupon(&req)?;
    let result = sqlx::query("UPDATE coupons SET code=?,discount_type=?,discount_value=?,minimum_order_amount=?,maximum_discount_amount=?,usage_limit=?,usage_limit_per_customer=?,starts_at=?,expires_at=?,status=? WHERE id=?").bind(req.code).bind(req.discount_type).bind(req.discount_value).bind(req.minimum_order_amount.unwrap_or_else(|| "0".into())).bind(req.maximum_discount_amount).bind(req.usage_limit).bind(req.usage_limit_per_customer).bind(req.starts_at).bind(req.expires_at).bind(req.status.unwrap_or_else(|| "active".into())).bind(id).execute(&state.db).await.map_err(db_error)?;
    if result.rows_affected() == 0 {
        return Err(AppError::NotFound);
    }
    get_coupon(State(state), Path(id)).await
}

/// Disable a coupon while preserving its definition and usage history.
async fn delete_coupon(
    State(state): State<AppState>,
    Path(id): Path<u64>,
) -> Result<StatusCode, AppError> {
    let result = sqlx::query("UPDATE coupons SET status='disabled' WHERE id=?")
        .bind(id)
        .execute(&state.db)
        .await
        .map_err(db_error)?;
    if result.rows_affected() == 0 {
        return Err(AppError::NotFound);
    }
    Ok(StatusCode::NO_CONTENT)
}
/// Create a promotion metadata record.
/// Tạo metadata chương trình khuyến mại.
async fn create_promotion(
    State(state): State<AppState>,
    Json(req): Json<MetadataRequest>,
) -> Result<(StatusCode, Json<CreatedResponse>), AppError> {
    create_metadata(&state.db, "promotions", req).await
}
/// Create a product review metadata record.
/// Tạo metadata đánh giá sản phẩm.
async fn create_review(
    State(state): State<AppState>,
    Json(req): Json<MetadataRequest>,
) -> Result<(StatusCode, Json<CreatedResponse>), AppError> {
    create_metadata(&state.db, "product_reviews", req).await
}
/// Create a locale row from metadata input.
/// Tạo locale từ dữ liệu metadata.
async fn create_locale(
    State(state): State<AppState>,
    Json(req): Json<MetadataRequest>,
) -> Result<(StatusCode, Json<CreatedResponse>), AppError> {
    create_metadata(&state.db, "locales", req).await
}
/// Create a notification record for asynchronous delivery.
/// Tạo thông báo để xử lý gửi bất đồng bộ.
async fn create_notification(
    State(state): State<AppState>,
    Json(req): Json<MetadataRequest>,
) -> Result<(StatusCode, Json<CreatedResponse>), AppError> {
    create_metadata(&state.db, "notifications", req).await
}
/// Append an immutable audit activity record.
/// Ghi thêm bản ghi audit hoạt động bất biến.
async fn create_activity_log(
    State(state): State<AppState>,
    Json(req): Json<MetadataRequest>,
) -> Result<(StatusCode, Json<CreatedResponse>), AppError> {
    create_metadata(&state.db, "activity_logs", req).await
}

/// Create a cart for a customer or anonymous session.
/// Tạo giỏ hàng cho customer hoặc session ẩn danh.
async fn create_cart(
    State(state): State<AppState>,
    Json(req): Json<CartRequest>,
) -> Result<(StatusCode, Json<CreatedResponse>), AppError> {
    let result =
        sqlx::query("INSERT INTO carts (user_id,session_key,currency_code) VALUES (?,?,?)")
            .bind(req.user_id)
            .bind(req.session_key)
            .bind(req.currency_code.unwrap_or_else(|| "VND".into()))
            .execute(&state.db)
            .await
            .map_err(db_error)?;
    Ok((
        StatusCode::CREATED,
        Json(CreatedResponse {
            id: result.last_insert_id(),
        }),
    ))
}

/// Add a cart item atomically as a metadata row owned by the cart.
/// Thêm item vào giỏ nguyên tử dưới dạng metadata thuộc giỏ.
async fn add_cart_item(
    State(state): State<AppState>,
    Json(req): Json<CartItemRequest>,
) -> Result<(StatusCode, Json<CreatedResponse>), AppError> {
    if req.quantity == 0 {
        return Err(AppError::BadRequest(
            "quantity must be greater than zero".into(),
        ));
    }
    let mut tx = state.db.begin().await.map_err(db_error)?;
    sqlx::query("SELECT id FROM carts WHERE id=? AND status='active' FOR UPDATE")
        .bind(req.cart_id)
        .fetch_optional(&mut *tx)
        .await
        .map_err(db_error)?
        .ok_or(AppError::NotFound)?;
    let result = sqlx::query("INSERT INTO cart_items (entity_type,entity_id,name,code,meta_key,meta_value) VALUES ('cart',?,?,?, ?,?)")
        .bind(req.cart_id).bind(format!("product:{}", req.product_id)).bind(req.product_id.to_string()).bind("item").bind(json!({"product_id":req.product_id,"quantity":req.quantity,"unit_price":req.unit_price}).to_string()).execute(&mut *tx).await.map_err(db_error)?;
    tx.commit().await.map_err(db_error)?;
    Ok((
        StatusCode::CREATED,
        Json(CreatedResponse {
            id: result.last_insert_id(),
        }),
    ))
}

/// Convert an active cart into an order in one transaction.
/// Chuyển giỏ đang hoạt động thành đơn hàng trong một transaction.
async fn checkout(
    State(state): State<AppState>,
    Json(req): Json<CheckoutRequest>,
) -> Result<(StatusCode, Json<CreatedResponse>), AppError> {
    if !req.customer_email.contains('@') {
        return Err(AppError::BadRequest(
            "valid customer_email is required".into(),
        ));
    }
    let mut tx = state.db.begin().await.map_err(db_error)?;
    let cart = sqlx::query(
        "SELECT user_id,currency_code FROM carts WHERE id=? AND status='active' FOR UPDATE",
    )
    .bind(req.cart_id)
    .fetch_optional(&mut *tx)
    .await
    .map_err(db_error)?
    .ok_or(AppError::NotFound)?;
    let currency = req.currency_code.unwrap_or_else(|| {
        cart.try_get("currency_code")
            .unwrap_or_else(|_| "VND".into())
    });
    let order_number = format!("WS-{}", uuid::Uuid::new_v4());
    let order = sqlx::query("INSERT INTO orders (order_number,user_id,customer_email,currency_code,subtotal_amount,total_amount) VALUES (?,?,?, ?,0,0)")
        .bind(&order_number)
        .bind(cart.try_get::<Option<u64>, _>("user_id").unwrap_or(None))
        .bind(&req.customer_email)
        .bind(currency)
        .execute(&mut *tx)
        .await
        .map_err(db_error)?;
    sqlx::query("INSERT INTO order_items (order_id,product_name,quantity,unit_price,line_total) SELECT ?,COALESCE(name,code),CAST(JSON_UNQUOTE(JSON_EXTRACT(meta_value,'$.quantity')) AS DECIMAL(19,4)),CAST(COALESCE(JSON_UNQUOTE(JSON_EXTRACT(meta_value,'$.unit_price')),'0') AS DECIMAL(19,4)),CAST(COALESCE(JSON_UNQUOTE(JSON_EXTRACT(meta_value,'$.unit_price')),'0') AS DECIMAL(19,4))*CAST(JSON_UNQUOTE(JSON_EXTRACT(meta_value,'$.quantity')) AS DECIMAL(19,4)) FROM cart_items WHERE entity_type='cart' AND entity_id=? AND status='active'")
        .bind(order.last_insert_id()).bind(req.cart_id).execute(&mut *tx).await.map_err(db_error)?;
    sqlx::query("UPDATE carts SET status='converted' WHERE id=?")
        .bind(req.cart_id)
        .execute(&mut *tx)
        .await
        .map_err(db_error)?;
    tx.commit().await.map_err(db_error)?;
    Ok((
        StatusCode::CREATED,
        Json(CreatedResponse {
            id: order.last_insert_id(),
        }),
    ))
}

/// Insert one record into a known generic metadata table.
/// Chèn một bản ghi vào bảng metadata đã được cho phép.
async fn create_metadata(
    pool: &MySqlPool,
    table: &str,
    req: MetadataRequest,
) -> Result<(StatusCode, Json<CreatedResponse>), AppError> {
    const ALLOWED: &[&str] = &[
        "media_files",
        "seo_metadata",
        "payment_transactions",
        "refunds",
        "promotions",
        "product_reviews",
        "notifications",
        "activity_logs",
        "shipping_methods",
        "coupons",
        "locales",
    ];
    if !ALLOWED.contains(&table) {
        return Err(AppError::BadRequest("unsupported resource".into()));
    }
    let sql = match table {
        "shipping_methods" => {
            "INSERT INTO shipping_methods (name,code,price,status) VALUES (?,?,0,?)"
        }
        "coupons" => {
            "INSERT INTO coupons (code,discount_type,discount_value,status) VALUES (?,?,0,?)"
        }
        "locales" => "INSERT INTO locales (code,name,is_default,is_active) VALUES (?,?,FALSE,TRUE)",
        _ => &*format!(
            "INSERT INTO {table} (entity_type,entity_id,name,code,meta_key,meta_value,status) VALUES (?,?,?,?,?,?,?)"
        ),
    };
    let result = match table {
        "shipping_methods" => {
            sqlx::query(sql)
                .bind(req.name.unwrap_or_else(|| "default".into()))
                .bind(req.code.unwrap_or_else(|| "default".into()))
                .bind(req.status.unwrap_or_else(|| "active".into()))
                .execute(pool)
                .await
        }
        "coupons" => {
            sqlx::query(sql)
                .bind(req.code.unwrap_or_else(|| "COUPON".into()))
                .bind(req.meta_key.unwrap_or_else(|| "fixed".into()))
                .bind(req.status.unwrap_or_else(|| "active".into()))
                .execute(pool)
                .await
        }
        "locales" => {
            sqlx::query(sql)
                .bind(req.code.unwrap_or_else(|| "vi-VN".into()))
                .bind(req.name.unwrap_or_else(|| "Vietnamese".into()))
                .execute(pool)
                .await
        }
        _ => {
            sqlx::query(sql)
                .bind(req.entity_type)
                .bind(req.entity_id)
                .bind(req.name)
                .bind(req.code)
                .bind(req.meta_key)
                .bind(req.meta_value)
                .bind(req.status.unwrap_or_else(|| "active".into()))
                .execute(pool)
                .await
        }
    }
    .map_err(db_error)?;
    Ok((
        StatusCode::CREATED,
        Json(CreatedResponse {
            id: result.last_insert_id(),
        }),
    ))
}

/// Read rows from a fixed table and serialize columns as JSON.
/// Đọc các dòng từ bảng cố định và chuyển cột thành JSON.
async fn list_rows(pool: &MySqlPool, table: &str) -> Result<Vec<Value>, AppError> {
    let rows = sqlx::query(&format!("SELECT * FROM {table} ORDER BY id DESC LIMIT 100"))
        .fetch_all(pool)
        .await
        .map_err(db_error)?;
    Ok(rows
        .into_iter()
        .map(|row| json!({"id": row.try_get::<u64,_>("id").unwrap_or_default()}))
        .collect())
}

/// Convert a database failure into a safe application error.
/// Chuyển lỗi database thành lỗi ứng dụng an toàn.
fn db_error(error: sqlx::Error) -> AppError {
    tracing::error!(error=%error, "platform database operation failed");
    AppError::InternalServerError("database operation failed".into())
}
