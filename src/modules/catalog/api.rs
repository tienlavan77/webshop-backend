//! Schema-aligned public/admin catalog with exact decimal strings, nested variants and simple-product defaults.
use crate::shared::http::Payload;
use crate::{
    app_state::AppState,
    modules::{
        accounts::{
            dto::{Page, PageInfo, Pagination},
            repository::decode,
            service::permission,
        },
        auth::middleware::{AuthenticatedUser, authenticate_with_app_state},
    },
    shared::error::AppError,
};
use axum::{
    Extension, Json, Router,
    extract::{Path, Query, State},
    http::StatusCode,
    middleware,
    routing::{get, post},
};
use serde::Deserialize;
use serde_json::{Value, json};
use sqlx::{MySql, MySqlConnection, MySqlPool, QueryBuilder};

/// Product creation includes the required default variant for simple products.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NewProduct {
    pub product_code: String,
    pub name: String,
    pub slug: String,
    pub product_type: Option<String>,
    pub brand_id: Option<String>,
    pub sku: Option<String>,
    pub price: Option<String>,
    pub currency: Option<String>,
}
/// Variants use exact database-decimal strings and explicit sale metadata.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Variant {
    pub sku: String,
    pub variant_name: String,
    pub price: String,
    pub regular_price: Option<String>,
    pub sale_price: Option<String>,
    pub sale_starts_at: Option<String>,
    pub sale_ends_at: Option<String>,
    pub currency: Option<String>,
    pub cost_price: Option<String>,
}
/// Brand metadata cannot accept imported source identifiers.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Brand {
    pub name: String,
    pub slug: String,
    pub description: Option<String>,
    pub status: Option<String>,
}
/// Exact variant projection never decodes MariaDB DECIMAL as a binary float.
const VARIANT: &str = "JSON_OBJECT('id',CAST(id AS CHAR),'product_id',CAST(product_id AS CHAR),'sku',sku,'variant_name',variant_name,'price',CAST(price AS CHAR),'regular_price',CAST(regular_price AS CHAR),'sale_price',CAST(sale_price AS CHAR),'sale_starts_at',DATE_FORMAT(sale_starts_at,'%Y-%m-%dT%H:%i:%s.%fZ'),'sale_ends_at',DATE_FORMAT(sale_ends_at,'%Y-%m-%dT%H:%i:%s.%fZ'),'currency',currency,'cost_price',CAST(cost_price AS CHAR),'status',status,'is_default',is_default=1,'effective_price',CAST(IF(sale_price IS NOT NULL AND (sale_starts_at IS NULL OR sale_starts_at<=UTC_TIMESTAMP(3)) AND (sale_ends_at IS NULL OR sale_ends_at>=UTC_TIMESTAMP(3)),sale_price,COALESCE(regular_price,price)) AS CHAR))";
/// Product projection uses current schema fields and no overlapping description writer.
/// Product projection includes the catalog-facing SKU and current price from its
/// representative variant.  Products do not store price/SKU themselves: the
/// default variant is preferred, with the first variant as a deterministic
/// fallback for imported or legacy rows that have no default marker.
const PRODUCT: &str = "JSON_OBJECT('id',CAST(id AS CHAR),'product_code',product_code,'name',name,'slug',slug,'product_type',product_type,'brand_id',CAST(brand_id AS CHAR),'status',status,'visibility',visibility,'is_featured',is_featured=1,'deleted',deleted_at IS NOT NULL,'sku',(SELECT v.sku FROM product_variants v WHERE v.product_id=products.id ORDER BY v.is_default DESC,v.id LIMIT 1),'price',(SELECT CAST(IF(v.sale_price IS NOT NULL AND (v.sale_starts_at IS NULL OR v.sale_starts_at<=UTC_TIMESTAMP(3)) AND (v.sale_ends_at IS NULL OR v.sale_ends_at>=UTC_TIMESTAMP(3)),v.sale_price,COALESCE(v.regular_price,v.price)) AS CHAR) FROM product_variants v WHERE v.product_id=products.id ORDER BY v.is_default DESC,v.id LIMIT 1),'currency',(SELECT v.currency FROM product_variants v WHERE v.product_id=products.id ORDER BY v.is_default DESC,v.id LIMIT 1))";
/// Product meta fields editable without replacing attribute or taxonomy assignment tables.
const META: &[&str] = &[
    "tax_status",
    "tax_class",
    "weight",
    "length",
    "width",
    "height",
    "weight_unit",
    "dimension_unit",
    "upsell_product_ids",
    "crosssell_product_ids",
    "feature_image_id",
    "image_library",
];

/// Build public catalog reads and authenticated administration without legacy invalid SQL routes.
pub fn routes(state: AppState) -> Router<AppState> {
    let admin = Router::new()
        .route(
            "/api/admin/products/{id}/variants/{variant}/activate",
            post(activate_variant),
        )
        .route(
            "/api/admin/products/{id}/variants/{variant}/meta",
            get(variant_meta).patch(patch_variant_meta),
        )
        .route("/api/admin/products", get(list_admin).post(create))
        .route(
            "/api/admin/products/{id}",
            get(detail_admin).patch(patch).delete(delete),
        )
        .route("/api/admin/products/{id}/restore", post(restore))
        .route("/api/admin/products/{id}/meta", get(meta).patch(patch_meta))
        .route(
            "/api/admin/products/{id}/variants",
            get(variants).post(create_variant),
        )
        .route(
            "/api/admin/products/{id}/variants/{variant}",
            get(variant).put(replace_variant).delete(delete_variant),
        )
        .route("/api/admin/product-brands", get(brands).post(create_brand))
        .route(
            "/api/admin/product-brands/{id}",
            get(brand).put(replace_brand).delete(delete_brand),
        )
        .route_layer(middleware::from_fn_with_state(
            state,
            authenticate_with_app_state,
        ));
    Router::new()
        .merge(admin)
        .route("/api/products", get(list_public))
        .route("/api/products/{id}", get(detail_public))
}
/// Validate fixed-point nonnegative values before passing them as prepared decimal parameters.
pub fn decimal(text: &str, scale: usize) -> Result<(), AppError> {
    let mut parts = text.split('.');
    let whole = parts.next().unwrap_or("");
    let fraction = parts.next();
    if whole.is_empty()
        || whole.len() > 19 - scale
        || !whole.bytes().all(|b| b.is_ascii_digit())
        || parts.next().is_some()
        || fraction.is_some_and(|part| {
            part.is_empty() || part.len() > scale || !part.bytes().all(|b| b.is_ascii_digit())
        })
    {
        return Err(AppError::BadRequest(format!(
            "Expected nonnegative DECIMAL(19,{scale}) string"
        )));
    }
    Ok(())
}
/// Parse positive ID strings used for brand and relation fields.
fn identifier(text: &str) -> Result<u64, AppError> {
    text.parse::<u64>()
        .ok()
        .filter(|id| *id > 0)
        .ok_or_else(|| AppError::BadRequest("ID must be a positive numeric string".into()))
}
/// Validate bounded names and URL-safe slugs before persistence.
fn names(name: &str, slug: &str) -> Result<(), AppError> {
    if name.trim().is_empty()
        || name.chars().count() > 255
        || slug.is_empty()
        || slug.chars().count() > 255
        || slug
            .chars()
            .any(|c| c.is_control() || c.is_whitespace() || matches!(c, '/' | '?' | '#'))
    {
        return Err(AppError::BadRequest("Invalid name or slug".into()));
    }
    Ok(())
}
/// Lock the product aggregate before any nested variant or metadata mutation.
async fn lock(connection: &mut MySqlConnection, id: u64) -> Result<String, AppError> {
    let kind: Option<String> =
        sqlx::query_scalar("SELECT product_type FROM products WHERE id=? FOR UPDATE")
            .bind(id)
            .fetch_optional(connection)
            .await?;
    kind.ok_or(AppError::NotFound)
}
/// Query paginated product metadata with public visibility applied in SQL.
async fn listing(pool: &MySqlPool, page: Pagination, public: bool) -> Result<Page, AppError> {
    let (page, size, offset) = page.bounds()?;
    let predicate = if public {
        "deleted_at IS NULL AND status='published' AND visibility='visible'"
    } else {
        "1=1"
    };
    let total: i64 =
        sqlx::query_scalar(&format!("SELECT COUNT(*) FROM products WHERE {predicate}"))
            .fetch_one(pool)
            .await?;
    let rows: Vec<String> = sqlx::query_scalar(&format!(
        "SELECT {PRODUCT} FROM products WHERE {predicate} ORDER BY id DESC LIMIT ? OFFSET ?"
    ))
    .bind(size)
    .bind(offset)
    .fetch_all(pool)
    .await?;
    Ok(Page {
        items: rows.into_iter().map(decode).collect::<Result<_, _>>()?,
        pagination: PageInfo {
            page,
            per_page: size,
            total: total as u64,
        },
    })
}
/// Read product and current variants, stripping internal cost values from public responses.
async fn read(pool: &MySqlPool, id: u64, public: bool) -> Result<Value, AppError> {
    let predicate = if public {
        "AND deleted_at IS NULL AND status='published' AND visibility='visible'"
    } else {
        ""
    };
    let text: Option<String> = sqlx::query_scalar(&format!(
        "SELECT {PRODUCT} FROM products WHERE id=? {predicate}"
    ))
    .bind(id)
    .fetch_optional(pool)
    .await?;
    let mut result = decode(text.ok_or(AppError::NotFound)?)?;
    let condition = if public { "AND status='active'" } else { "" };
    let variants: Vec<String> = sqlx::query_scalar(&format!(
        "SELECT {VARIANT} FROM product_variants WHERE product_id=? {condition} ORDER BY id"
    ))
    .bind(id)
    .fetch_all(pool)
    .await?;
    let mut variants = variants
        .into_iter()
        .map(decode)
        .collect::<Result<Vec<_>, _>>()?;
    if public {
        for variant in &mut variants {
            if let Some(object) = variant.as_object_mut() {
                object.remove("cost_price");
            }
        }
    }
    result["content"] =
        match super::super::cms::service::content(pool, "product", id, "vi", None).await {
            Ok(content) => serde_json::to_value(content)
                .map_err(|e| AppError::InternalServerError(e.to_string()))?,
            Err(AppError::NotFound) => Value::Null,
            Err(error) => return Err(error),
        };
    result["variants"] = json!(variants);
    Ok(result)
}
/// List published public catalog items without administrator authentication.
async fn list_public(
    State(state): State<AppState>,
    Query(page): Query<Pagination>,
) -> Result<Json<Page>, AppError> {
    Ok(Json(listing(&state.db, page, true).await?))
}
/// Read a published product and exact current prices.
async fn detail_public(
    State(state): State<AppState>,
    Path(id): Path<u64>,
) -> Result<Json<Value>, AppError> {
    Ok(Json(read(&state.db, id, true).await?))
}
/// List all administrative catalog items with permission checks.
async fn list_admin(
    State(state): State<AppState>,
    Extension(actor): Extension<AuthenticatedUser>,
    Query(page): Query<Pagination>,
) -> Result<Json<Page>, AppError> {
    permission(&state.db, &actor, "products.view").await?;
    Ok(Json(listing(&state.db, page, false).await?))
}
/// Read an administrative product aggregate.
async fn detail_admin(
    State(state): State<AppState>,
    Extension(actor): Extension<AuthenticatedUser>,
    Path(id): Path<u64>,
) -> Result<Json<Value>, AppError> {
    permission(&state.db, &actor, "products.view").await?;
    Ok(Json(read(&state.db, id, false).await?))
}
/// Create product metadata and exactly one default SKU/price variant for a simple product.
async fn create(
    State(state): State<AppState>,
    Extension(actor): Extension<AuthenticatedUser>,
    Payload(input): Payload<NewProduct>,
) -> Result<(StatusCode, Json<Value>), AppError> {
    permission(&state.db, &actor, "products.create").await?;
    names(&input.name, &input.slug)?;
    if input.product_code.is_empty() || input.product_code.chars().count() > 100 {
        return Err(AppError::BadRequest("Invalid product_code".into()));
    }
    let kind = input.product_type.as_deref().unwrap_or("simple");
    if !matches!(kind, "simple" | "variable") {
        return Err(AppError::BadRequest(
            "New products must be simple or variable".into(),
        ));
    }
    let default = if kind == "simple" {
        Some(Variant {
            sku: input
                .sku
                .ok_or_else(|| AppError::BadRequest("Simple product requires sku".into()))?,
            variant_name: input.name.clone(),
            price: input
                .price
                .ok_or_else(|| AppError::BadRequest("Simple product requires price".into()))?,
            regular_price: None,
            sale_price: None,
            sale_starts_at: None,
            sale_ends_at: None,
            currency: input.currency,
            cost_price: None,
        })
    } else {
        None
    };
    if let Some(default) = &default {
        validate_variant(default)?
    }
    let brand = input.brand_id.as_deref().map(identifier).transpose()?;
    let mut tx = state.db.begin().await?;
    if let Some(brand) = brand {
        let exists: Option<u64> =
            sqlx::query_scalar("SELECT id FROM product_brands WHERE id=? FOR UPDATE")
                .bind(brand)
                .fetch_optional(&mut *tx)
                .await?;
        if exists.is_none() {
            return Err(AppError::BadRequest("Unknown brand".into()));
        }
    }
    let id=sqlx::query("INSERT INTO products(product_code,name,slug,product_type,brand_id,status,visibility) VALUES(?,?,?,?,?,'draft','visible')").bind(input.product_code).bind(input.name).bind(input.slug).bind(kind).bind(brand).execute(&mut *tx).await?.last_insert_id();
    sqlx::query("INSERT INTO product_meta(product_id) VALUES(?)")
        .bind(id)
        .execute(&mut *tx)
        .await?;
    if let Some(default) = default {
        insert_variant(&mut tx, id, &default, true).await?;
    }
    tx.commit().await?;
    Ok((StatusCode::CREATED, Json(read(&state.db, id, false).await?)))
}
/// Patch validated product metadata without permitting implicit type conversions or source mapping changes.
async fn patch(
    State(state): State<AppState>,
    Extension(actor): Extension<AuthenticatedUser>,
    Path(id): Path<u64>,
    Payload(value): Payload<Value>,
) -> Result<Json<Value>, AppError> {
    permission(&state.db, &actor, "products.update").await?;
    let object = value
        .as_object()
        .filter(|v| !v.is_empty())
        .ok_or_else(|| AppError::BadRequest("Expected nonempty product metadata object".into()))?;
    let allowed = [
        "name",
        "slug",
        "status",
        "visibility",
        "is_featured",
        "brand_id",
    ];
    for (key, value) in object {
        if !allowed.contains(&key.as_str()) {
            return Err(AppError::BadRequest(format!(
                "Unsupported product field: {key}"
            )));
        }
        match key.as_str() {
            "is_featured" => {
                if !value.is_boolean() {
                    return Err(AppError::BadRequest("is_featured must be boolean".into()));
                }
            }
            "brand_id" => {
                if !value.is_null() {
                    identifier(value.as_str().ok_or_else(|| {
                        AppError::BadRequest("brand_id must be a string".into())
                    })?)?;
                }
            }
            "status" => {
                if !matches!(value.as_str(), Some("draft" | "published" | "archived")) {
                    return Err(AppError::BadRequest("Invalid product status".into()));
                }
            }
            "visibility" => {
                if !matches!(value.as_str(), Some("visible" | "hidden")) {
                    return Err(AppError::BadRequest("Invalid product visibility".into()));
                }
            }
            "name" => names(value.as_str().unwrap_or(""), "valid")?,
            "slug" => names("valid", value.as_str().unwrap_or(""))?,
            _ => (),
        }
    }
    let mut tx = state.db.begin().await?;
    lock(&mut tx, id).await?;
    if let Some(brand) = object.get("brand_id").and_then(Value::as_str) {
        let exists: Option<u64> =
            sqlx::query_scalar("SELECT id FROM product_brands WHERE id=? FOR UPDATE")
                .bind(identifier(brand)?)
                .fetch_optional(&mut *tx)
                .await?;
        if exists.is_none() {
            return Err(AppError::BadRequest("Unknown brand".into()));
        }
    }
    if object.get("status").and_then(Value::as_str) == Some("published") {
        let kind: String = sqlx::query_scalar("SELECT product_type FROM products WHERE id=?")
            .bind(id)
            .fetch_one(&mut *tx)
            .await?;
        let active: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM product_variants WHERE product_id=? AND status='active'",
        )
        .bind(id)
        .fetch_one(&mut *tx)
        .await?;
        if active == 0 {
            return Err(AppError::Conflict(
                "Publishing requires an active priced variant".into(),
            ));
        }
        if kind == "variable" {
            let required:i64=sqlx::query_scalar("SELECT COUNT(*) FROM product_attribute_assignments WHERE product_id=? AND is_variation=TRUE").bind(id).fetch_one(&mut *tx).await?;
            let incomplete:i64=sqlx::query_scalar("SELECT COUNT(*) FROM product_variants v WHERE v.product_id=? AND v.status='active' AND (SELECT COUNT(*) FROM product_variant_attribute_values s JOIN product_attribute_assignments a ON a.attribute_id=s.attribute_id AND a.product_id=v.product_id AND a.is_variation=TRUE WHERE s.product_variant_id=v.id)<>?").bind(id).bind(required).fetch_one(&mut *tx).await?;
            if required == 0 || incomplete != 0 {
                return Err(AppError::Conflict(
                    "Variable product selections are incomplete".into(),
                ));
            }
        }
    }
    let mut query = QueryBuilder::<MySql>::new("UPDATE products SET ");
    let mut pairs = query.separated(",");
    for (key, value) in object {
        pairs.push(format!("`{key}`="));
        pairs.push_bind_unseparated(if let Some(value) = value.as_bool() {
            Some(if value { "1".into() } else { "0".into() })
        } else {
            value.as_str().map(str::to_owned)
        });
    }
    query.push(" WHERE id=").push_bind(id);
    query.build().execute(&mut *tx).await?;
    tx.commit().await?;
    Ok(Json(read(&state.db, id, false).await?))
}
/// Soft-delete a product, preserving order snapshots and imported relationships.
async fn delete(
    State(state): State<AppState>,
    Extension(actor): Extension<AuthenticatedUser>,
    Path(id): Path<u64>,
) -> Result<StatusCode, AppError> {
    permission(&state.db, &actor, "products.delete").await?;
    let mut tx = state.db.begin().await?;
    lock(&mut tx, id).await?;
    sqlx::query("UPDATE products SET deleted_at=UTC_TIMESTAMP(3),status='archived' WHERE id=?")
        .bind(id)
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    Ok(StatusCode::NO_CONTENT)
}
/// Restore a product to draft so restoring does not implicitly republish it.
async fn restore(
    State(state): State<AppState>,
    Extension(actor): Extension<AuthenticatedUser>,
    Path(id): Path<u64>,
) -> Result<Json<Value>, AppError> {
    permission(&state.db, &actor, "products.update").await?;
    let mut tx = state.db.begin().await?;
    lock(&mut tx, id).await?;
    sqlx::query("UPDATE products SET deleted_at=NULL,status='draft' WHERE id=?")
        .bind(id)
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    Ok(Json(read(&state.db, id, false).await?))
}
/// Check price scale, sale window, ISO-like currency and bounded SKU before any SQL write.
fn validate_variant(input: &Variant) -> Result<(), AppError> {
    if input.sku.trim().is_empty()
        || input.sku.chars().count() > 100
        || input.variant_name.trim().is_empty()
        || input.variant_name.chars().count() > 255
    {
        return Err(AppError::BadRequest("Invalid SKU/variant_name".into()));
    }
    decimal(&input.price, 4)?;
    for value in [&input.regular_price, &input.sale_price, &input.cost_price]
        .into_iter()
        .flatten()
    {
        decimal(value, 4)?
    }
    if let Some(sale) = &input.sale_price {
        use std::str::FromStr;
        let base =
            rust_decimal::Decimal::from_str(input.regular_price.as_deref().unwrap_or(&input.price))
                .map_err(|_| AppError::BadRequest("Invalid regular price".into()))?;
        let sale = rust_decimal::Decimal::from_str(sale)
            .map_err(|_| AppError::BadRequest("Invalid sale price".into()))?;
        if sale > base {
            return Err(AppError::BadRequest(
                "Sale price exceeds regular price".into(),
            ));
        }
    }
    if input
        .currency
        .as_ref()
        .is_some_and(|s| s.len() != 3 || !s.bytes().all(|c| c.is_ascii_uppercase()))
    {
        return Err(AppError::BadRequest(
            "Currency must have three uppercase letters".into(),
        ));
    }
    let start = input
        .sale_starts_at
        .as_deref()
        .map(|s| {
            chrono::DateTime::parse_from_rfc3339(s)
                .map(|v| v.naive_utc())
                .map_err(|_| AppError::BadRequest("Invalid sale_starts_at".into()))
        })
        .transpose()?;
    let end = input
        .sale_ends_at
        .as_deref()
        .map(|s| {
            chrono::DateTime::parse_from_rfc3339(s)
                .map(|v| v.naive_utc())
                .map_err(|_| AppError::BadRequest("Invalid sale_ends_at".into()))
        })
        .transpose()?;
    if start.zip(end).is_some_and(|(s, e)| s > e) {
        return Err(AppError::BadRequest("Sale end precedes start".into()));
    }
    Ok(())
}
/// Parse an already-validated optional RFC3339 datetime to a MariaDB DATETIME parameter.
fn date(value: &Option<String>) -> Option<chrono::NaiveDateTime> {
    value
        .as_deref()
        .and_then(|s| chrono::DateTime::parse_from_rfc3339(s).ok())
        .map(|date| date.naive_utc())
}
/// Insert a variant on its parent's transaction using schema-correct price fields.
async fn insert_variant(
    connection: &mut MySqlConnection,
    product: u64,
    input: &Variant,
    default: bool,
) -> Result<u64, AppError> {
    let id=sqlx::query("INSERT INTO product_variants(product_id,sku,variant_name,price,regular_price,sale_price,sale_starts_at,sale_ends_at,currency,cost_price,is_default) VALUES(?,?,?,?,?,?,?,?,?,?,?)")
        .bind(product).bind(&input.sku).bind(&input.variant_name).bind(&input.price).bind(&input.regular_price).bind(&input.sale_price).bind(date(&input.sale_starts_at)).bind(date(&input.sale_ends_at)).bind(input.currency.as_deref().unwrap_or("VND")).bind(&input.cost_price).bind(default).execute(connection).await?.last_insert_id();
    Ok(id)
}
/// Read one variant constrained by parent product to prevent cross-parent ID substitution.
async fn read_variant(pool: &MySqlPool, product: u64, id: u64) -> Result<Value, AppError> {
    let row: Option<String> = sqlx::query_scalar(&format!(
        "SELECT {VARIANT} FROM product_variants WHERE id=? AND product_id=?"
    ))
    .bind(id)
    .bind(product)
    .fetch_optional(pool)
    .await?;
    decode(row.ok_or(AppError::NotFound)?)
}
/// Return the current product variants using decimal-safe projections.
async fn variants(
    State(state): State<AppState>,
    Extension(actor): Extension<AuthenticatedUser>,
    Path(id): Path<u64>,
) -> Result<Json<Value>, AppError> {
    permission(&state.db, &actor, "products.view").await?;
    let value = read(&state.db, id, false).await?;
    Ok(Json(json!({"items":value["variants"]})))
}
/// Read a nested administrative variant.
async fn variant(
    State(state): State<AppState>,
    Extension(actor): Extension<AuthenticatedUser>,
    Path((id, variant)): Path<(u64, u64)>,
) -> Result<Json<Value>, AppError> {
    permission(&state.db, &actor, "products.view").await?;
    Ok(Json(read_variant(&state.db, id, variant).await?))
}
/// Create an additional variant only for variable products.
async fn create_variant(
    State(state): State<AppState>,
    Extension(actor): Extension<AuthenticatedUser>,
    Path(id): Path<u64>,
    Payload(input): Payload<Variant>,
) -> Result<(StatusCode, Json<Value>), AppError> {
    permission(&state.db, &actor, "products.update").await?;
    validate_variant(&input)?;
    let mut tx = state.db.begin().await?;
    if lock(&mut tx, id).await? != "variable" {
        return Err(AppError::Conflict(
            "Simple product already has its default variant".into(),
        ));
    }
    let variant = insert_variant(&mut tx, id, &input, false).await?;
    sqlx::query("UPDATE product_variants SET status='inactive' WHERE id=?")
        .bind(variant)
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    Ok((
        StatusCode::CREATED,
        Json(read_variant(&state.db, id, variant).await?),
    ))
}
/// Replace variant pricing/display metadata without changing product ownership or default identity.
async fn replace_variant(
    State(state): State<AppState>,
    Extension(actor): Extension<AuthenticatedUser>,
    Path((id, variant)): Path<(u64, u64)>,
    Payload(input): Payload<Variant>,
) -> Result<Json<Value>, AppError> {
    permission(&state.db, &actor, "products.update").await?;
    validate_variant(&input)?;
    let mut tx = state.db.begin().await?;
    lock(&mut tx, id).await?;
    let found: Option<u64> = sqlx::query_scalar(
        "SELECT id FROM product_variants WHERE id=? AND product_id=? FOR UPDATE",
    )
    .bind(variant)
    .bind(id)
    .fetch_optional(&mut *tx)
    .await?;
    if found.is_none() {
        return Err(AppError::NotFound);
    }
    sqlx::query("UPDATE product_variants SET sku=?,variant_name=?,price=?,regular_price=?,sale_price=?,sale_starts_at=?,sale_ends_at=?,currency=?,cost_price=? WHERE id=? AND product_id=?")
        .bind(input.sku).bind(input.variant_name).bind(input.price).bind(input.regular_price).bind(input.sale_price).bind(date(&input.sale_starts_at)).bind(date(&input.sale_ends_at)).bind(input.currency.as_deref().unwrap_or("VND")).bind(input.cost_price).bind(variant).bind(id).execute(&mut *tx).await?;
    tx.commit().await?;
    Ok(Json(read_variant(&state.db, id, variant).await?))
}
/// Archive a variant instead of deleting its historical order references; simple defaults are protected.
async fn delete_variant(
    State(state): State<AppState>,
    Extension(actor): Extension<AuthenticatedUser>,
    Path((id, variant)): Path<(u64, u64)>,
) -> Result<StatusCode, AppError> {
    permission(&state.db, &actor, "products.delete").await?;
    let mut tx = state.db.begin().await?;
    let kind = lock(&mut tx, id).await?;
    let found: Option<bool> = sqlx::query_scalar(
        "SELECT is_default FROM product_variants WHERE id=? AND product_id=? FOR UPDATE",
    )
    .bind(variant)
    .bind(id)
    .fetch_optional(&mut *tx)
    .await?;
    if found.ok_or(AppError::NotFound)? && kind == "simple" {
        return Err(AppError::Conflict(
            "Simple product default variant cannot be removed".into(),
        ));
    }
    let published: bool = sqlx::query_scalar(
        "SELECT status='published' AND deleted_at IS NULL FROM products WHERE id=?",
    )
    .bind(id)
    .fetch_one(&mut *tx)
    .await?;
    let remaining: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM product_variants WHERE product_id=? AND status='active' AND id<>?",
    )
    .bind(id)
    .bind(variant)
    .fetch_one(&mut *tx)
    .await?;
    if published && remaining == 0 {
        return Err(AppError::Conflict(
            "Published product must retain an active variant".into(),
        ));
    }
    sqlx::query("UPDATE product_variants SET status='inactive' WHERE id=? AND product_id=?")
        .bind(variant)
        .bind(id)
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    Ok(StatusCode::NO_CONTENT)
}
/// Read complete operational metadata, keeping source audit identifiers separate.
async fn read_meta_row(pool: &MySqlPool, owner: &str, id: u64) -> Result<Value, AppError> {
    let mut fields = vec!["'product_id',CAST(product_id AS CHAR),'product_variant_id',CAST(product_variant_id AS CHAR)".to_owned()];
    for field in META.iter().copied().chain(["category_ids", "tag_ids"]) {
        fields.push(
            if matches!(
                field,
                "weight" | "length" | "width" | "height" | "feature_image_id"
            ) {
                format!("'{field}',CAST({field} AS CHAR)")
            } else {
                format!("'{field}',{field}")
            },
        );
    }
    let row: Option<String> = sqlx::query_scalar(&format!(
        "SELECT CAST(JSON_OBJECT({}) AS CHAR CHARACTER SET utf8mb4) FROM product_meta WHERE {owner}=?",
        fields.join(",")
    ))
    .bind(id)
    .fetch_optional(pool)
    .await?;
    let mut value = if let Some(row) = row {
        decode(row)?
    } else {
        json!({})
    };
    for field in [
        "upsell_product_ids",
        "crosssell_product_ids",
        "image_library",
        "category_ids",
        "tag_ids",
    ] {
        if let Some(text) = value[field].as_str() {
            value[field] = serde_json::from_str(text)
                .map_err(|e| AppError::InternalServerError(e.to_string()))?
        }
    }
    Ok(value)
}
/// Read product-owned metadata only after validating its aggregate owner.
async fn read_meta(pool: &MySqlPool, id: u64) -> Result<Value, AppError> {
    read(pool, id, false).await?;
    read_meta_row(pool, "product_id", id).await
}
/// Read product metadata under catalog read permission.
async fn meta(
    State(state): State<AppState>,
    Extension(actor): Extension<AuthenticatedUser>,
    Path(id): Path<u64>,
) -> Result<Json<Value>, AppError> {
    permission(&state.db, &actor, "products.view").await?;
    Ok(Json(read_meta(&state.db, id).await?))
}
/// Patch physical/tax metadata and validated relation lists; terms remain writable only through assignment APIs.
async fn patch_meta(
    State(state): State<AppState>,
    Extension(actor): Extension<AuthenticatedUser>,
    Path(id): Path<u64>,
    Payload(value): Payload<Value>,
) -> Result<Json<Value>, AppError> {
    permission(&state.db, &actor, "products.update").await?;
    Ok(Json(write_meta(&state.db, id, None, value).await?))
}
/// Persist allow-listed metadata on exactly one product or variant owner.
async fn write_meta(
    pool: &MySqlPool,
    id: u64,
    variant: Option<u64>,
    value: Value,
) -> Result<Value, AppError> {
    let object = value
        .as_object()
        .filter(|o| !o.is_empty())
        .ok_or_else(|| AppError::BadRequest("Expected metadata object".into()))?;
    let mut tx = pool.begin().await?;
    lock(&mut tx, id).await?;
    if let Some(variant) = variant {
        let found: Option<u64> = sqlx::query_scalar(
            "SELECT id FROM product_variants WHERE id=? AND product_id=? FOR UPDATE",
        )
        .bind(variant)
        .bind(id)
        .fetch_optional(&mut *tx)
        .await?;
        if found.is_none() {
            return Err(AppError::NotFound);
        }
    }
    let owner = if variant.is_some() {
        "product_variant_id"
    } else {
        "product_id"
    };
    let owner_id = variant.unwrap_or(id);
    for (key, value) in object {
        if !META.contains(&key.as_str()) {
            return Err(AppError::BadRequest(format!(
                "Unsupported metadata field: {key}"
            )));
        }
        if value.is_null() {
            continue;
        }
        if matches!(key.as_str(), "weight" | "length" | "width" | "height") {
            decimal(value.as_str().unwrap_or(""), 6)?;
        } else if matches!(
            key.as_str(),
            "upsell_product_ids" | "crosssell_product_ids" | "image_library"
        ) || key == "feature_image_id"
        {
            let values = if key == "feature_image_id" {
                vec![value]
            } else {
                value
                    .as_array()
                    .ok_or_else(|| AppError::BadRequest("Expected ID array".into()))?
                    .iter()
                    .collect()
            };
            if values.len() > 200 {
                return Err(AppError::BadRequest("Too many related IDs".into()));
            }
            let mut unique = std::collections::BTreeSet::new();
            for value in values {
                let related = identifier(value.as_str().unwrap_or(""))?;
                if !unique.insert(related) {
                    return Err(AppError::BadRequest("Duplicate related ID".into()));
                }
                let table = if key == "image_library" || key == "feature_image_id" {
                    "media_files"
                } else {
                    "products"
                };
                if table == "products" && related == id {
                    return Err(AppError::BadRequest(
                        "Product cannot relate to itself".into(),
                    ));
                }
                let found: Option<u64> = sqlx::query_scalar(&format!(
                    "SELECT id FROM {table} WHERE id=? AND deleted_at IS NULL FOR UPDATE"
                ))
                .bind(related)
                .fetch_optional(&mut *tx)
                .await?;
                if found.is_none() {
                    return Err(AppError::BadRequest("Related entity not found".into()));
                }
            }
        } else {
            let text = value
                .as_str()
                .ok_or_else(|| AppError::BadRequest("Expected metadata string".into()))?;
            let max = if key == "tax_class" {
                100
            } else if key == "tax_status" {
                30
            } else {
                20
            };
            if text.chars().count() > max {
                return Err(AppError::BadRequest("Metadata field too long".into()));
            }
        }
    }
    sqlx::query(&format!("INSERT INTO product_meta({owner}) VALUES(?) ON DUPLICATE KEY UPDATE {owner}=VALUES({owner})")).bind(owner_id).execute(&mut *tx).await?;
    let mut query = QueryBuilder::<MySql>::new("UPDATE product_meta SET ");
    let mut pairs = query.separated(",");
    for (key, value) in object {
        pairs.push(format!("`{key}`="));
        pairs.push_bind_unseparated(if value.is_null() {
            None
        } else if value.is_array() {
            Some(value.to_string())
        } else {
            value.as_str().map(str::to_owned)
        });
    }
    query.push(format!(" WHERE {owner}=")).push_bind(owner_id);
    query.build().execute(&mut *tx).await?;
    if object.contains_key("image_library") {
        sqlx::query("DELETE FROM product_images WHERE product_id=? AND (product_variant_id <=> ?)")
            .bind(id)
            .bind(variant)
            .execute(&mut *tx)
            .await?;
        if let Some(images) = object["image_library"].as_array() {
            for (index, image) in images.iter().enumerate() {
                sqlx::query(
                    "INSERT INTO product_images(product_id,product_variant_id,media_file_id,sort_order) VALUES(?,?,?,?)",
                )
                .bind(id)
                .bind(identifier(image.as_str().unwrap_or(""))?)
                .bind(index as u32)
                .execute(&mut *tx)
                .await?;
            }
        }
    }
    tx.commit().await?;
    if let Some(variant) = variant {
        read_variant_meta(pool, id, variant).await
    } else {
        read_meta(pool, id).await
    }
}
/// Read a brand projection for create/update responses.
async fn read_brand(pool: &MySqlPool, id: u64) -> Result<Value, AppError> {
    let text:Option<String>=sqlx::query_scalar("SELECT JSON_OBJECT('id',CAST(id AS CHAR),'name',name,'slug',slug,'description',description,'status',status) FROM product_brands WHERE id=?").bind(id).fetch_optional(pool).await?;
    decode(text.ok_or(AppError::NotFound)?)
}
/// Validate brand schema lengths and active/inactive status.
fn validate_brand(input: &Brand) -> Result<(), AppError> {
    names(&input.name, &input.slug)?;
    if input.name.chars().count() > 255
        || input
            .status
            .as_deref()
            .is_some_and(|v| !matches!(v, "active" | "inactive"))
        || input.description.as_ref().is_some_and(|s| s.len() > 65535)
    {
        return Err(AppError::BadRequest("Invalid brand metadata".into()));
    }
    Ok(())
}
/// List bounded brand projections for administrators.
async fn brands(
    State(state): State<AppState>,
    Extension(actor): Extension<AuthenticatedUser>,
    Query(page): Query<Pagination>,
) -> Result<Json<Page>, AppError> {
    permission(&state.db, &actor, "products.view").await?;
    let (page, size, offset) = page.bounds()?;
    let total: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM product_brands")
        .fetch_one(&state.db)
        .await?;
    let ids: Vec<u64> =
        sqlx::query_scalar("SELECT id FROM product_brands ORDER BY id LIMIT ? OFFSET ?")
            .bind(size)
            .bind(offset)
            .fetch_all(&state.db)
            .await?;
    let mut items = Vec::new();
    for id in ids {
        items.push(read_brand(&state.db, id).await?)
    }
    Ok(Json(Page {
        items,
        pagination: PageInfo {
            page,
            per_page: size,
            total: total as u64,
        },
    }))
}
/// Read a brand for editing.
async fn brand(
    State(state): State<AppState>,
    Extension(actor): Extension<AuthenticatedUser>,
    Path(id): Path<u64>,
) -> Result<Json<Value>, AppError> {
    permission(&state.db, &actor, "products.view").await?;
    Ok(Json(read_brand(&state.db, id).await?))
}
/// Create brand metadata without fabricating related product records.
async fn create_brand(
    State(state): State<AppState>,
    Extension(actor): Extension<AuthenticatedUser>,
    Payload(input): Payload<Brand>,
) -> Result<(StatusCode, Json<Value>), AppError> {
    permission(&state.db, &actor, "products.create").await?;
    validate_brand(&input)?;
    let id =
        sqlx::query("INSERT INTO product_brands(name,slug,description,status) VALUES(?,?,?,?)")
            .bind(input.name)
            .bind(input.slug)
            .bind(input.description)
            .bind(input.status.as_deref().unwrap_or("active"))
            .execute(&state.db)
            .await?
            .last_insert_id();
    Ok((StatusCode::CREATED, Json(read_brand(&state.db, id).await?)))
}
/// Replace metadata for an existing brand.
async fn replace_brand(
    State(state): State<AppState>,
    Extension(actor): Extension<AuthenticatedUser>,
    Path(id): Path<u64>,
    Payload(input): Payload<Brand>,
) -> Result<Json<Value>, AppError> {
    permission(&state.db, &actor, "products.update").await?;
    validate_brand(&input)?;
    let mut tx = state.db.begin().await?;
    let found: Option<u64> =
        sqlx::query_scalar("SELECT id FROM product_brands WHERE id=? FOR UPDATE")
            .bind(id)
            .fetch_optional(&mut *tx)
            .await?;
    if found.is_none() {
        return Err(AppError::NotFound);
    }
    sqlx::query("UPDATE product_brands SET name=?,slug=?,description=?,status=? WHERE id=?")
        .bind(input.name)
        .bind(input.slug)
        .bind(input.description)
        .bind(input.status.as_deref().unwrap_or("active"))
        .bind(id)
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    Ok(Json(read_brand(&state.db, id).await?))
}
/// Delete only unreferenced brands, preventing silent product metadata changes through ON DELETE SET NULL.
async fn delete_brand(
    State(state): State<AppState>,
    Extension(actor): Extension<AuthenticatedUser>,
    Path(id): Path<u64>,
) -> Result<StatusCode, AppError> {
    permission(&state.db, &actor, "products.delete").await?;
    let mut tx = state.db.begin().await?;
    let found: Option<u64> =
        sqlx::query_scalar("SELECT id FROM product_brands WHERE id=? FOR UPDATE")
            .bind(id)
            .fetch_optional(&mut *tx)
            .await?;
    if found.is_none() {
        return Err(AppError::NotFound);
    }
    let count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM products WHERE brand_id=?")
        .bind(id)
        .fetch_one(&mut *tx)
        .await?;
    if count != 0 {
        return Err(AppError::Conflict("Brand is referenced by products".into()));
    }
    sqlx::query("DELETE FROM product_brands WHERE id=?")
        .bind(id)
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    Ok(StatusCode::NO_CONTENT)
}

/// Resolve each missing variant field through the parent meta while retaining explicit override information.
async fn read_variant_meta(
    pool: &MySqlPool,
    product: u64,
    variant: u64,
) -> Result<Value, AppError> {
    read_variant(pool, product, variant).await?;
    let parent = read_meta(pool, product).await?;
    let own = read_meta_row(pool, "product_variant_id", variant).await?;
    let mut resolved = parent.clone();
    if let Some(object) = own.as_object() {
        for (key, value) in object {
            if !value.is_null() {
                resolved[key] = value.clone();
            }
        }
    }
    Ok(
        json!({"product_id":product.to_string(),"product_variant_id":variant.to_string(),"overrides":own,"resolved":resolved}),
    )
}
/// Read variant-specific physical metadata with field-level parent fallback.
async fn variant_meta(
    State(state): State<AppState>,
    Extension(actor): Extension<AuthenticatedUser>,
    Path((id, variant)): Path<(u64, u64)>,
) -> Result<Json<Value>, AppError> {
    permission(&state.db, &actor, "products.view").await?;
    Ok(Json(read_variant_meta(&state.db, id, variant).await?))
}
/// Patch variant metadata in the existing product_meta table; null re-enables inheritance.
async fn patch_variant_meta(
    State(state): State<AppState>,
    Extension(actor): Extension<AuthenticatedUser>,
    Path((id, variant)): Path<(u64, u64)>,
    Payload(value): Payload<Value>,
) -> Result<Json<Value>, AppError> {
    permission(&state.db, &actor, "products.update").await?;
    Ok(Json(write_meta(&state.db, id, Some(variant), value).await?))
}

/// Activate a variable-product variant only after it covers all parent variation attributes.
async fn activate_variant(
    State(state): State<AppState>,
    Extension(actor): Extension<AuthenticatedUser>,
    Path((id, variant)): Path<(u64, u64)>,
) -> Result<Json<Value>, AppError> {
    permission(&state.db, &actor, "products.update").await?;
    let mut tx = state.db.begin().await?;
    let kind = lock(&mut tx, id).await?;
    let found: Option<u64> = sqlx::query_scalar(
        "SELECT id FROM product_variants WHERE id=? AND product_id=? FOR UPDATE",
    )
    .bind(variant)
    .bind(id)
    .fetch_optional(&mut *tx)
    .await?;
    if found.is_none() {
        return Err(AppError::NotFound);
    }
    if kind == "variable" {
        let required:i64=sqlx::query_scalar("SELECT COUNT(*) FROM product_attribute_assignments WHERE product_id=? AND is_variation=TRUE").bind(id).fetch_one(&mut *tx).await?;
        let actual:i64=sqlx::query_scalar("SELECT COUNT(*) FROM product_variant_attribute_values s JOIN product_attribute_assignments a ON a.attribute_id=s.attribute_id AND a.product_id=? AND a.is_variation=TRUE WHERE s.product_variant_id=?").bind(id).bind(variant).fetch_one(&mut *tx).await?;
        if required == 0 || actual != required {
            return Err(AppError::Conflict(
                "Variant selections are incomplete".into(),
            ));
        }
    }
    sqlx::query("UPDATE product_variants SET status='active' WHERE id=? AND product_id=?")
        .bind(variant)
        .bind(id)
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    Ok(Json(read_variant(&state.db, id, variant).await?))
}
