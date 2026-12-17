//! Order records and financial commands preserve snapshots and serialize idempotent writes by order row.
use super::dto::*;
use crate::{
    modules::accounts::{
        dto::{Page, PageInfo, Pagination},
        repository::decode,
    },
    shared::error::AppError,
};
use rust_decimal::{Decimal, RoundingStrategy};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use sqlx::{MySqlConnection, MySqlPool, Row};
use std::str::FromStr;

/// Exact, nullable-safe order header projection with customer identity and order date.
const ORDER: &str = "JSON_OBJECT('id',CAST(orders.id AS CHAR),'order_number',orders.order_number,'user_id',CAST(orders.user_id AS CHAR),'customer_email',orders.customer_email,'first_name',COALESCE((SELECT NULLIF(oa.first_name,'') FROM order_addresses oa WHERE oa.order_id=orders.id AND oa.address_type='billing'),(SELECT up.first_name FROM user_profiles up WHERE up.user_id=orders.user_id)),'last_name',COALESCE((SELECT NULLIF(oa.last_name,'') FROM order_addresses oa WHERE oa.order_id=orders.id AND oa.address_type='billing'),(SELECT up.last_name FROM user_profiles up WHERE up.user_id=orders.user_id)),'currency_code',orders.currency_code,'order_status',orders.order_status,'payment_status',orders.payment_status,'subtotal_amount',CAST(orders.subtotal_amount AS CHAR),'discount_amount',CAST(orders.discount_amount AS CHAR),'shipping_amount',CAST(orders.shipping_amount AS CHAR),'fee_amount',CAST(orders.fee_amount AS CHAR),'tax_amount',CAST(orders.tax_amount AS CHAR),'total_amount',CAST(orders.total_amount AS CHAR),'refunded_amount',CAST(orders.refunded_amount AS CHAR),'customer_note',orders.customer_note,'order_date',DATE_FORMAT(orders.placed_at,'%Y-%m-%dT%H:%i:%s.%fZ'),'placed_at',DATE_FORMAT(orders.placed_at,'%Y-%m-%dT%H:%i:%s.%fZ'))";
/// Readable child record groups use fixed projections, never arbitrary request table names.
const CHILDREN: &[(&str, &str)] = &[
    (
        "items",
        "SELECT CAST(JSON_OBJECT('id',CAST(id AS CHAR),'product_id',CAST(product_id AS CHAR),'product_variant_id',CAST(product_variant_id AS CHAR),'product_name',product_name,'sku',sku,'selected_attributes',selected_attributes,'quantity',CAST(quantity AS CHAR),'unit_price',CAST(unit_price AS CHAR),'subtotal_amount',CAST(subtotal_amount AS CHAR),'discount_amount',CAST(discount_amount AS CHAR),'tax_amount',CAST(tax_amount AS CHAR),'line_total',CAST(line_total AS CHAR)) AS CHAR CHARACTER SET utf8mb4) FROM order_items WHERE order_id=? ORDER BY sort_order,id LIMIT ? OFFSET ?",
    ),
    (
        "addresses",
        "SELECT JSON_OBJECT('id',CAST(id AS CHAR),'address_type',address_type,'first_name',first_name,'last_name',last_name,'recipient_name',recipient_name,'company_name',company_name,'email',email,'phone',phone,'address_line',address_line,'address_line_2',address_line_2,'ward',ward,'district',district,'city',city,'province',province,'country_code',country_code,'postal_code',postal_code) FROM order_addresses WHERE order_id=? ORDER BY id LIMIT ? OFFSET ?",
    ),
    (
        "adjustments",
        "SELECT JSON_OBJECT('id',CAST(id AS CHAR),'adjustment_type',adjustment_type,'name',name,'amount',CAST(amount AS CHAR),'tax_amount',CAST(tax_amount AS CHAR)) FROM order_adjustments WHERE order_id=? ORDER BY id LIMIT ? OFFSET ?",
    ),
    (
        "coupons",
        "SELECT JSON_OBJECT('id',CAST(id AS CHAR),'coupon_code',coupon_code,'discount_amount',CAST(discount_amount AS CHAR),'discount_tax_amount',CAST(discount_tax_amount AS CHAR)) FROM order_coupons WHERE order_id=? ORDER BY id LIMIT ? OFFSET ?",
    ),
    (
        "notes",
        "SELECT JSON_OBJECT('id',CAST(id AS CHAR),'author_id',CAST(author_id AS CHAR),'author_name',author_name,'content',content,'is_customer_visible',is_customer_visible=1,'created_at',DATE_FORMAT(created_at,'%Y-%m-%dT%H:%i:%s.%fZ')) FROM order_notes WHERE order_id=? ORDER BY id LIMIT ? OFFSET ?",
    ),
    (
        "payments",
        "SELECT JSON_OBJECT('id',CAST(id AS CHAR),'method_code',method_code,'method_title',method_title,'transaction_id',transaction_id,'amount',CAST(amount AS CHAR),'currency_code',currency_code,'status',status,'paid_at',DATE_FORMAT(paid_at,'%Y-%m-%dT%H:%i:%s.%fZ')) FROM payments WHERE order_id=? ORDER BY id LIMIT ? OFFSET ?",
    ),
    (
        "shipments",
        "SELECT JSON_OBJECT('id',CAST(id AS CHAR),'method_code',method_code,'carrier',carrier,'tracking_number',tracking_number,'status',status,'shipping_amount',CAST(shipping_amount AS CHAR),'tax_amount',CAST(tax_amount AS CHAR),'shipped_at',DATE_FORMAT(shipped_at,'%Y-%m-%dT%H:%i:%s.%fZ'),'delivered_at',DATE_FORMAT(delivered_at,'%Y-%m-%dT%H:%i:%s.%fZ')) FROM shipments WHERE order_id=? ORDER BY id LIMIT ? OFFSET ?",
    ),
    (
        "refunds",
        "SELECT JSON_OBJECT('id',CAST(id AS CHAR),'payment_id',CAST(payment_id AS CHAR),'amount',CAST(amount AS CHAR),'currency_code',currency_code,'reason',reason,'status',status,'transaction_id',transaction_id,'created_at',DATE_FORMAT(created_at,'%Y-%m-%dT%H:%i:%s.%fZ')) FROM refunds WHERE order_id=? ORDER BY id LIMIT ? OFFSET ?",
    ),
];

/// Decode an order record and trim decimal padding only from known monetary and quantity fields.
/// Keep exact strings and leave IDs, snapshots, names and arbitrary metadata untouched.
fn decode_record(text: String) -> Result<Value, AppError> {
    let mut value = decode(text)?;
    // Legacy imports omitted unit_price; reconstruct from the immutable pre-discount snapshot.
    if value.get("unit_price").is_some_and(Value::is_null) {
        let subtotal = value.get("subtotal_amount").and_then(Value::as_str);
        let quantity = value.get("quantity").and_then(Value::as_str);
        if let (Some(subtotal), Some(quantity)) = (subtotal, quantity) {
            let subtotal = Decimal::from_str(subtotal)
                .map_err(|_| AppError::InternalServerError("Invalid order item subtotal".into()))?;
            let quantity = Decimal::from_str(quantity)
                .map_err(|_| AppError::InternalServerError("Invalid order item quantity".into()))?;
            if quantity > Decimal::ZERO {
                let price = subtotal.checked_div(quantity).ok_or_else(|| {
                    AppError::InternalServerError("Order item unit price overflow".into())
                })?;
                value["unit_price"] = Value::String(
                    price
                        .round_dp_with_strategy(4, RoundingStrategy::MidpointAwayFromZero)
                        .normalize()
                        .to_string(),
                );
            }
        }
    }
    for field in [
        "quantity",
        "unit_price",
        "amount",
        "subtotal_amount",
        "discount_amount",
        "discount_tax_amount",
        "shipping_amount",
        "fee_amount",
        "tax_amount",
        "total_amount",
        "refunded_amount",
        "line_total",
    ] {
        if let Some(Value::String(text)) = value.get_mut(field) {
            if text.contains('.') {
                *text = text.trim_end_matches('0').trim_end_matches('.').to_owned();
            }
        }
    }
    Ok(value)
}

/// Parse nonnegative DECIMAL(19,4); reject implicit rounding/exponents/signs and numeric JSON floats.
pub fn money(text: &str) -> Result<Decimal, AppError> {
    let mut parts = text.split('.');
    let whole = parts.next().unwrap_or("");
    let fraction = parts.next();
    if whole.is_empty()
        || whole.len() > 15
        || !whole.bytes().all(|c| c.is_ascii_digit())
        || fraction
            .is_some_and(|v| v.is_empty() || v.len() > 4 || !v.bytes().all(|c| c.is_ascii_digit()))
        || parts.next().is_some()
    {
        return Err(AppError::BadRequest(
            "Expected nonnegative DECIMAL(19,4) string".into(),
        ));
    }
    Decimal::from_str(text).map_err(|_| AppError::BadRequest("Invalid decimal amount".into()))
}
/// Serialize exact values using the database's fixed four-place precision.
fn amount(value: Decimal) -> String {
    format!("{:.4}", value)
}
/// Parse an owner/nested relation ID.
fn id(text: &str) -> Result<u64, AppError> {
    text.parse::<u64>()
        .ok()
        .filter(|v| *v > 0)
        .ok_or_else(|| AppError::BadRequest("Expected positive ID string".into()))
}
/// Normalize idempotency UUIDs before using them as durable database keys.
fn key(text: &str) -> Result<String, AppError> {
    uuid::Uuid::parse_str(text)
        .map(|id| id.to_string())
        .map_err(|_| AppError::BadRequest("request_id must be a UUID".into()))
}
/// Hash a canonical request value for replay comparison without exposing payloads in public errors.
fn fingerprint(value: &Value) -> String {
    format!("{:x}", Sha256::digest(value.to_string().as_bytes()))
}
/// Lock an existing order before a financial or snapshot mutation.
async fn lock(
    connection: &mut MySqlConnection,
    order: u64,
) -> Result<sqlx::mysql::MySqlRow, AppError> {
    Ok(sqlx::query("SELECT id,user_id,order_status,payment_status,currency_code,CAST(total_amount AS CHAR) AS total,CAST(refunded_amount AS CHAR) AS refunded FROM orders WHERE id=? FOR UPDATE").bind(order).fetch_optional(connection).await?.ok_or(AppError::NotFound)?)
}
/// Record a durable request fingerprint alongside financial commands in append-only internal notes.
async fn journal(
    connection: &mut MySqlConnection,
    order: u64,
    actor: u64,
    operation: &str,
    request: &str,
    hash: &str,
) -> Result<(), AppError> {
    sqlx::query("INSERT INTO order_notes(order_id,author_id,author_name,content,is_customer_visible,created_at) VALUES(?,?,'Webshop',?,FALSE,UTC_TIMESTAMP(6))")
        .bind(order).bind(actor).bind(format!("webshop-command:{operation}:{request}:{hash}")).execute(connection).await?;
    Ok(())
}
/// Detect a retry or reject reuse of the same idempotency key with different command data.
async fn replay(
    connection: &mut MySqlConnection,
    order: u64,
    operation: &str,
    request: &str,
    hash: &str,
) -> Result<bool, AppError> {
    let prefix = format!("webshop-command:{operation}:{request}:");
    let rows: Vec<String> = sqlx::query_scalar(
        "SELECT content FROM order_notes WHERE order_id=? AND LEFT(content,?)=? ORDER BY id",
    )
    .bind(order)
    .bind(prefix.len() as u32)
    .bind(&prefix)
    .fetch_all(connection)
    .await?;
    if rows.is_empty() {
        return Ok(false);
    }
    if rows.len() != 1 || rows[0] != format!("{prefix}{hash}") {
        return Err(AppError::Conflict(
            "request_id was already used with a different payload".into(),
        ));
    }
    Ok(true)
}
/// Read header and bounded child pages after applying self-service owner restrictions in SQL.
pub async fn read(pool: &MySqlPool, order: u64, owner: Option<u64>) -> Result<Value, AppError> {
    let text: Option<String> = sqlx::query_scalar(&format!(
        "SELECT {ORDER} FROM orders WHERE id=? AND (? IS NULL OR user_id=?)"
    ))
    .bind(order)
    .bind(owner)
    .bind(owner)
    .fetch_optional(pool)
    .await?;
    let mut value = decode_record(text.ok_or(AppError::NotFound)?)?;
    value["related_pagination"] = json!({});
    for (kind, _) in CHILDREN {
        let collection = child(
            pool,
            order,
            kind,
            Pagination {
                page: Some(1),
                per_page: Some(100),
            },
            owner,
        )
        .await?;
        value["related_pagination"][*kind] = json!({"page":collection.pagination.page,"per_page":collection.pagination.per_page,"total":collection.pagination.total});
        value[*kind] = collection.items.into();
    }
    Ok(value)
}
/// List order headers with customer names, order date, exact totals, and an optional status filter.
pub async fn list(
    pool: &MySqlPool,
    filter: OrderFilter,
    owner: Option<u64>,
) -> Result<Page, AppError> {
    let (page, size, offset) = filter.bounds()?;
    let total: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM orders WHERE (? IS NULL OR user_id=?) AND (? IS NULL OR order_status=?)")
            .bind(owner)
            .bind(owner)
            .bind(&filter.status)
            .bind(&filter.status)
            .fetch_one(pool)
            .await?;
    let rows:Vec<String>=sqlx::query_scalar(&format!("SELECT {ORDER} FROM orders WHERE (? IS NULL OR user_id=?) AND (? IS NULL OR order_status=?) ORDER BY id DESC LIMIT ? OFFSET ?")).bind(owner).bind(owner).bind(&filter.status).bind(&filter.status).bind(size).bind(offset).fetch_all(pool).await?;
    Ok(Page {
        items: rows
            .into_iter()
            .map(decode_record)
            .collect::<Result<_, _>>()?,
        pagination: PageInfo {
            page,
            per_page: size,
            total: total as u64,
        },
    })
}
/// Aggregate all orders into stable status buckets with exact decimal totals.
pub async fn stats(pool: &MySqlPool) -> Result<Value, AppError> {
    let rows = sqlx::query(
        "SELECT order_status, COUNT(*) AS order_count, CAST(COALESCE(SUM(total_amount),0) AS CHAR) AS total_amount FROM orders GROUP BY order_status ORDER BY order_status",
    )
    .fetch_all(pool)
    .await?;
    let mut buckets = serde_json::Map::new();
    let mut total_orders = 0u64;
    let mut total_amount = Decimal::ZERO;
    for row in rows {
        let status: String = row.try_get("order_status")?;
        let count: i64 = row.try_get("order_count")?;
        let amount_text: String = row.try_get("total_amount")?;
        let amount = money(&amount_text)?;
        total_orders += count.max(0) as u64;
        total_amount += amount;
        buckets.insert(
            status,
            json!({"count": count, "total_amount": amount.normalize().to_string()}),
        );
    }
    Ok(json!({
        "total_orders": total_orders,
        "total_amount": total_amount.normalize().to_string(),
        "by_status": buckets
    }))
}
/// Read one fixed child collection and redact internal notes/transaction keys from customer access.
pub async fn child(
    pool: &MySqlPool,
    order: u64,
    kind: &str,
    page: Pagination,
    owner: Option<u64>,
) -> Result<Page, AppError> {
    let exists: Option<u64> =
        sqlx::query_scalar("SELECT id FROM orders WHERE id=? AND (? IS NULL OR user_id=?)")
            .bind(order)
            .bind(owner)
            .bind(owner)
            .fetch_optional(pool)
            .await?;
    if exists.is_none() {
        return Err(AppError::NotFound);
    }
    let (_, sql) = CHILDREN
        .iter()
        .find(|(name, _)| *name == kind)
        .ok_or(AppError::NotFound)?;
    let table = match kind {
        "items" => "order_items",
        "addresses" => "order_addresses",
        "adjustments" => "order_adjustments",
        "coupons" => "order_coupons",
        "notes" => "order_notes",
        "payments" => "payments",
        "shipments" => "shipments",
        "refunds" => "refunds",
        _ => return Err(AppError::NotFound),
    };
    let (page, size, offset) = page.bounds()?;
    let condition = if owner.is_some() && kind == "notes" {
        " AND is_customer_visible=TRUE"
    } else {
        ""
    };
    let total: i64 = sqlx::query_scalar(&format!(
        "SELECT COUNT(*) FROM {table} WHERE order_id=?{condition}"
    ))
    .bind(order)
    .fetch_one(pool)
    .await?;
    let sql = sql.replace("WHERE order_id=?", &format!("WHERE order_id=?{condition}"));
    let rows: Vec<String> = sqlx::query_scalar(&sql)
        .bind(order)
        .bind(size)
        .bind(offset)
        .fetch_all(pool)
        .await?;
    let mut items = rows
        .into_iter()
        .map(decode_record)
        .collect::<Result<Vec<_>, _>>()?;
    if owner.is_some() {
        for item in &mut items {
            if let Some(object) = item.as_object_mut() {
                object.remove("transaction_id");
            }
        }
    }
    Ok(Page {
        items,
        pagination: PageInfo {
            page,
            per_page: size,
            total: total as u64,
        },
    })
}
/// Create a draft order with server-priced line snapshots and deterministic idempotency identity.
pub async fn create(pool: &MySqlPool, actor: u64, input: NewOrder) -> Result<Value, AppError> {
    let request = key(&input.request_id)?;
    let number = format!("WS-{request}");
    if input.currency_code.len() != 3
        || !input.currency_code.bytes().all(|b| b.is_ascii_uppercase())
        || input.items.is_empty()
        || input.items.len() > 100
        || input
            .customer_email
            .as_ref()
            .is_some_and(|s| !s.contains('@') || s.len() > 320)
        || input
            .customer_note
            .as_ref()
            .is_some_and(|s| s.len() > 16000)
    {
        return Err(AppError::BadRequest(
            "Invalid currency, customer or order lines".into(),
        ));
    }
    let user = input.user_id.as_deref().map(id).transpose()?;
    if user.is_none() && input.customer_email.is_none() {
        return Err(AppError::BadRequest(
            "Guest order requires customer_email".into(),
        ));
    }
    let hash = fingerprint(
        &json!({"user":user,"email":input.customer_email,"currency":input.currency_code,"items":input.items.iter().map(|item|json!({"variant_id":item.variant_id,"quantity":item.quantity})).collect::<Vec<_>>(),"note":input.customer_note}),
    );
    let mut tx = pool.begin().await?;
    // This seeded role is a stable cross-process create-order guard until an idempotency table is introduced.
    sqlx::query("SELECT id FROM roles WHERE role_key='admin' FOR UPDATE")
        .fetch_one(&mut *tx)
        .await?;
    let existing: Option<u64> =
        sqlx::query_scalar("SELECT id FROM orders WHERE order_number=? FOR UPDATE")
            .bind(&number)
            .fetch_optional(&mut *tx)
            .await?;
    if let Some(existing) = existing {
        if !replay(&mut tx, existing, "create", &request, &hash).await? {
            return Err(AppError::Conflict(
                "Order number already exists without matching command receipt".into(),
            ));
        }
        tx.commit().await?;
        return read(pool, existing, None).await;
    }
    if let Some(user) = user {
        let found:Option<u64>=sqlx::query_scalar("SELECT id FROM users WHERE id=? AND is_active=TRUE AND account_status='active' FOR UPDATE").bind(user).fetch_optional(&mut *tx).await?;
        if found.is_none() {
            return Err(AppError::BadRequest(
                "Customer account is not active".into(),
            ));
        }
    }
    let order=sqlx::query("INSERT INTO orders(order_number,user_id,customer_email,currency_code,order_status,payment_status,customer_note,placed_at,created_at,updated_at) VALUES(?,?,?,?,'draft','unpaid',?,UTC_TIMESTAMP(6),UTC_TIMESTAMP(6),UTC_TIMESTAMP(6))")
        .bind(number).bind(user).bind(input.customer_email).bind(&input.currency_code).bind(input.customer_note).execute(&mut *tx).await?.last_insert_id();
    let mut total = Decimal::ZERO;
    let mut seen = std::collections::BTreeSet::new();
    for (index, item) in input.items.iter().enumerate() {
        let variant = id(&item.variant_id)?;
        if !seen.insert(variant) {
            return Err(AppError::BadRequest("Duplicate variant lines".into()));
        }
        let quantity = money(&item.quantity)?;
        if quantity <= Decimal::ZERO {
            return Err(AppError::BadRequest("Quantity must be positive".into()));
        }
        let row=sqlx::query("SELECT v.product_id,v.sku,v.currency,p.name,CAST(IF(v.sale_price IS NOT NULL AND (v.sale_starts_at IS NULL OR v.sale_starts_at<=UTC_TIMESTAMP(3)) AND (v.sale_ends_at IS NULL OR v.sale_ends_at>=UTC_TIMESTAMP(3)),v.sale_price,COALESCE(v.regular_price,v.price)) AS CHAR) AS unit_price FROM product_variants v JOIN products p ON p.id=v.product_id WHERE v.id=? AND v.status='active' AND p.deleted_at IS NULL AND p.status='published' FOR UPDATE").bind(variant).fetch_optional(&mut *tx).await?.ok_or_else(||AppError::BadRequest("Variant is not available for sale".into()))?;
        if row.try_get::<String, _>("currency")? != input.currency_code {
            return Err(AppError::BadRequest(
                "All lines must use the order currency".into(),
            ));
        }
        let unit = money(&row.try_get::<String, _>("unit_price")?)?;
        let line = unit
            .checked_mul(quantity)
            .ok_or_else(|| AppError::BadRequest("Line total exceeds numeric limits".into()))?
            .round_dp_with_strategy(4, RoundingStrategy::MidpointAwayFromZero);
        money(&amount(line))?;
        total = total
            .checked_add(line)
            .ok_or_else(|| AppError::BadRequest("Order total exceeds numeric limits".into()))?;
        sqlx::query("INSERT INTO order_items(order_id,product_id,product_variant_id,product_name,sku,quantity,unit_price,subtotal_amount,line_total,sort_order) VALUES(?,?,?,?,?,?,?,?,?,?)")
            .bind(order).bind(row.try_get::<u64,_>("product_id")?).bind(variant).bind(row.try_get::<String,_>("name")?).bind(row.try_get::<String,_>("sku")?).bind(amount(quantity)).bind(amount(unit)).bind(amount(line)).bind(amount(line)).bind(index as u32).execute(&mut *tx).await?;
    }
    for item in &input.items {
        let variant = id(&item.variant_id)?;
        let attributes = attribute_snapshot(&mut tx, variant).await?;
        sqlx::query("UPDATE order_items SET selected_attributes=? WHERE order_id=? AND product_variant_id=?").bind(attributes).bind(order).bind(variant).execute(&mut *tx).await?;
    }
    money(&amount(total))?;
    sqlx::query("UPDATE orders SET subtotal_amount=?,total_amount=? WHERE id=?")
        .bind(amount(total))
        .bind(amount(total))
        .bind(order)
        .execute(&mut *tx)
        .await?;
    journal(&mut tx, order, actor, "create", &request, &hash).await?;
    tx.commit().await?;
    read(pool, order, None).await
}
/// Append a note under the order lock; financial command receipts cannot be fabricated via this endpoint.
pub async fn note(
    pool: &MySqlPool,
    order: u64,
    actor: u64,
    input: Note,
) -> Result<Value, AppError> {
    if input.content.trim().is_empty()
        || input.content.len() > 16000
        || input.content.starts_with("webshop-command:")
    {
        return Err(AppError::BadRequest("Invalid note content".into()));
    }
    let mut tx = pool.begin().await?;
    lock(&mut tx, order).await?;
    let id=sqlx::query("INSERT INTO order_notes(order_id,author_id,content,is_customer_visible,created_at) VALUES(?,?,?,?,UTC_TIMESTAMP(6))").bind(order).bind(actor).bind(input.content).bind(input.is_customer_visible.unwrap_or(false)).execute(&mut *tx).await?.last_insert_id();
    tx.commit().await?;
    Ok(json!({"id":id.to_string()}))
}
/// Apply guarded state transitions; cancelled/completed snapshots cannot be arbitrarily edited.
pub async fn transition(
    pool: &MySqlPool,
    order: u64,
    input: Transition,
    owner: Option<u64>,
) -> Result<Value, AppError> {
    let mut tx = pool.begin().await?;
    let row = lock(&mut tx, order).await?;
    if owner.is_some() && row.try_get::<Option<u64>, _>("user_id")? != owner {
        return Err(AppError::NotFound);
    }
    let current: String = row.try_get("order_status")?;
    if current != input.expected_status {
        return Err(AppError::Conflict("Order state changed; reload".into()));
    }
    let allowed = matches!(
        (current.as_str(), input.status.as_str()),
        ("draft", "pending")
            | ("draft", "cancelled")
            | ("pending", "processing")
            | ("pending", "cancelled")
            | ("processing", "completed")
    );
    if !allowed || owner.is_some() && input.status != "cancelled" {
        return Err(AppError::Conflict(
            "Order transition is not permitted".into(),
        ));
    }
    let paid: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM payments WHERE order_id=? AND status='paid'")
            .bind(order)
            .fetch_one(&mut *tx)
            .await?;
    if input.status == "cancelled" && paid != 0 {
        return Err(AppError::Conflict(
            "Paid orders require a refund workflow before cancellation".into(),
        ));
    }
    if matches!(input.status.as_str(), "processing" | "completed")
        && row.try_get::<String, _>("payment_status")? != "paid"
    {
        return Err(AppError::Conflict(
            "Order must be paid before fulfilment".into(),
        ));
    }
    sqlx::query("UPDATE orders SET order_status=?,completed_at=IF(?='completed',UTC_TIMESTAMP(6),completed_at),updated_at=UTC_TIMESTAMP(6) WHERE id=?").bind(&input.status).bind(&input.status).bind(order).execute(&mut *tx).await?;
    tx.commit().await?;
    read(pool, order, owner).await
}
/// Record a manual payment exactly once and reject over-collection under the order lock.
pub async fn payment(
    pool: &MySqlPool,
    order: u64,
    actor: u64,
    input: Payment,
) -> Result<Value, AppError> {
    let request = key(&input.request_id)?;
    let paid = money(&input.amount)?;
    if paid <= Decimal::ZERO
        || input.method_code.is_empty()
        || input.method_code.len() > 100
        || input
            .method_title
            .as_ref()
            .is_some_and(|v| v.chars().count() > 255)
    {
        return Err(AppError::BadRequest("Invalid manual payment".into()));
    }
    let hash = fingerprint(
        &json!({"amount":amount(paid),"method_code":input.method_code,"method_title":input.method_title}),
    );
    let mut tx = pool.begin().await?;
    let row = lock(&mut tx, order).await?;
    if replay(&mut tx, order, "payment", &request, &hash).await? {
        tx.commit().await?;
        return read(pool, order, None).await;
    }
    if !matches!(
        row.try_get::<String, _>("order_status")?.as_str(),
        "pending" | "processing"
    ) {
        return Err(AppError::Conflict(
            "Payments require an active non-draft order".into(),
        ));
    }
    let collected:String=sqlx::query_scalar("SELECT CAST(COALESCE(SUM(amount),0) AS CHAR) FROM payments WHERE order_id=? AND status='paid'").bind(order).fetch_one(&mut *tx).await?;
    let next = money(&collected)?
        .checked_add(paid)
        .ok_or_else(|| AppError::BadRequest("Amount overflow".into()))?;
    let total = money(&row.try_get::<String, _>("total")?)?;
    if next > total {
        return Err(AppError::Conflict("Payment exceeds order total".into()));
    }
    sqlx::query("INSERT INTO payments(order_id,method_code,method_title,transaction_id,amount,currency_code,status,paid_at,created_at) VALUES(?,?,?,?,?,?,'paid',UTC_TIMESTAMP(6),UTC_TIMESTAMP(6))")
        .bind(order).bind(input.method_code).bind(input.method_title).bind(format!("manual:{request}")).bind(amount(paid)).bind(row.try_get::<String,_>("currency_code")?).execute(&mut *tx).await?;
    sqlx::query("UPDATE orders SET payment_status=?,paid_at=IF(?=total_amount,UTC_TIMESTAMP(6),paid_at),updated_at=UTC_TIMESTAMP(6) WHERE id=?").bind(if next==total{"paid"}else{"partially_paid"}).bind(amount(next)).bind(order).execute(&mut *tx).await?;
    journal(&mut tx, order, actor, "payment", &request, &hash).await?;
    tx.commit().await?;
    read(pool, order, None).await
}
/// Record a manual refund with bounded item ownership and collected-funds limits; never contact a gateway.
pub async fn refund(
    pool: &MySqlPool,
    order: u64,
    actor: u64,
    input: Refund,
) -> Result<Value, AppError> {
    let request = key(&input.request_id)?;
    let refund = money(&input.amount)?;
    if refund <= Decimal::ZERO
        || input.reason.as_ref().is_some_and(|s| s.len() > 16000)
        || input.items.len() > 100
    {
        return Err(AppError::BadRequest(
            "Invalid refund amount/reason/items".into(),
        ));
    }
    let hash = fingerprint(
        &json!({"amount":amount(refund),"payment_id":input.payment_id,"reason":input.reason,"items":input.items.iter().map(|item|json!({"id":item.order_item_id,"amount":item.amount,"quantity":item.quantity})).collect::<Vec<_>>()}),
    );
    let mut tx = pool.begin().await?;
    let row = lock(&mut tx, order).await?;
    if replay(&mut tx, order, "refund", &request, &hash).await? {
        tx.commit().await?;
        return read(pool, order, None).await;
    }
    let collected:String=sqlx::query_scalar("SELECT CAST(COALESCE(SUM(amount),0) AS CHAR) FROM payments WHERE order_id=? AND status='paid'").bind(order).fetch_one(&mut *tx).await?;
    let previous:String=sqlx::query_scalar("SELECT CAST(COALESCE(SUM(amount),0) AS CHAR) FROM refunds WHERE order_id=? AND status='recorded'").bind(order).fetch_one(&mut *tx).await?;
    let next = money(&previous)?
        .checked_add(refund)
        .ok_or_else(|| AppError::BadRequest("Refund amount overflow".into()))?;
    if next > money(&collected)? {
        return Err(AppError::Conflict("Refund exceeds collected funds".into()));
    }
    let payment = input.payment_id.as_deref().map(id).transpose()?;
    if let Some(payment) = payment {
        let found:Option<String>=sqlx::query_scalar("SELECT CAST(amount AS CHAR) FROM payments WHERE id=? AND order_id=? AND status='paid' FOR UPDATE").bind(payment).bind(order).fetch_optional(&mut *tx).await?;
        let paid = money(&found.ok_or_else(|| {
            AppError::BadRequest("Payment does not belong to this order".into())
        })?)?;
        let already:String=sqlx::query_scalar("SELECT CAST(COALESCE(SUM(amount),0) AS CHAR) FROM refunds WHERE payment_id=? AND status='recorded'").bind(payment).fetch_one(&mut *tx).await?;
        if money(&already)?
            .checked_add(refund)
            .is_none_or(|total| total > paid)
        {
            return Err(AppError::Conflict("Refund exceeds selected payment".into()));
        }
    }
    let mut allocated = Decimal::ZERO;
    let mut seen = std::collections::BTreeSet::new();
    for item in &input.items {
        let item_id = id(&item.order_item_id)?;
        if !seen.insert(item_id) {
            return Err(AppError::BadRequest("Duplicate refund item".into()));
        }
        let found=sqlx::query("SELECT CAST(line_total AS CHAR) AS total,CAST(quantity AS CHAR) AS quantity FROM order_items WHERE id=? AND order_id=? FOR UPDATE").bind(item_id).bind(order).fetch_optional(&mut *tx).await?.ok_or_else(||AppError::BadRequest("Refund item belongs to a different order".into()))?;
        let value = money(&item.amount)?;
        if value <= Decimal::ZERO {
            return Err(AppError::BadRequest(
                "Refund item amount must be positive".into(),
            ));
        }
        let already:String=sqlx::query_scalar("SELECT CAST(COALESCE(SUM(i.amount),0) AS CHAR) FROM refund_items i JOIN refunds r ON r.id=i.refund_id WHERE i.order_item_id=? AND r.status='recorded'").bind(item_id).fetch_one(&mut *tx).await?;
        let item_total = money(&found.try_get::<String, _>("total")?)?;
        if money(&already)?
            .checked_add(value)
            .is_none_or(|sum| sum > item_total)
        {
            return Err(AppError::Conflict(
                "Item refund exceeds its remaining line total".into(),
            ));
        }
        if let Some(quantity) = &item.quantity {
            let requested = money(quantity)?;
            let already_quantity:String=sqlx::query_scalar("SELECT CAST(COALESCE(SUM(i.quantity),0) AS CHAR) FROM refund_items i JOIN refunds r ON r.id=i.refund_id WHERE i.order_item_id=? AND r.status='recorded'").bind(item_id).fetch_one(&mut *tx).await?;
            let maximum = money(&found.try_get::<String, _>("quantity")?)?;
            if requested <= Decimal::ZERO
                || money(&already_quantity)?
                    .checked_add(requested)
                    .is_none_or(|total| total > maximum)
            {
                return Err(AppError::BadRequest(
                    "Refund quantity exceeds unrefunded quantity".into(),
                ));
            }
        }
        allocated = allocated
            .checked_add(value)
            .ok_or_else(|| AppError::BadRequest("Refund allocation overflow".into()))?;
    }
    if !input.items.is_empty() && allocated != refund {
        return Err(AppError::BadRequest(
            "Refund allocations must equal refund total".into(),
        ));
    }
    let refund_id=sqlx::query("INSERT INTO refunds(order_id,payment_id,amount,currency_code,reason,status,transaction_id,created_by,created_at) VALUES(?,?,?,?,?,'recorded',?,?,UTC_TIMESTAMP(6))")
        .bind(order).bind(payment).bind(amount(refund)).bind(row.try_get::<String,_>("currency_code")?).bind(input.reason).bind(format!("manual:{request}")).bind(actor).execute(&mut *tx).await?.last_insert_id();
    for item in input.items {
        sqlx::query("INSERT INTO refund_items(refund_id,order_item_id,item_type,quantity,amount) VALUES(?,?,'line_item',?,?)").bind(refund_id).bind(id(&item.order_item_id)?).bind(item.quantity).bind(item.amount).execute(&mut *tx).await?;
    }
    sqlx::query("UPDATE orders SET refunded_amount=?,payment_status=?,updated_at=UTC_TIMESTAMP(6) WHERE id=?").bind(amount(next)).bind(if next==money(&collected)?{"refunded"}else{"partially_refunded"}).bind(order).execute(&mut *tx).await?;
    journal(&mut tx, order, actor, "refund", &request, &hash).await?;
    tx.commit().await?;
    read(pool, order, None).await
}
/// Record one whole-order shipment once; tracking is metadata and not an external carrier action.
pub async fn shipment(
    pool: &MySqlPool,
    order: u64,
    actor: u64,
    input: Shipment,
) -> Result<Value, AppError> {
    let request = key(&input.request_id)?;
    if input.method_code.is_empty()
        || input.method_code.len() > 100
        || input
            .carrier
            .as_ref()
            .is_some_and(|s| s.chars().count() > 150)
        || input
            .tracking_number
            .as_ref()
            .is_some_and(|s| s.chars().count() > 255)
    {
        return Err(AppError::BadRequest("Invalid shipment metadata".into()));
    }
    let hash = fingerprint(
        &json!({"method":input.method_code,"carrier":input.carrier,"tracking":input.tracking_number}),
    );
    let mut tx = pool.begin().await?;
    let row = lock(&mut tx, order).await?;
    if replay(&mut tx, order, "shipment", &request, &hash).await? {
        tx.commit().await?;
        return read(pool, order, None).await;
    }
    if row.try_get::<String, _>("payment_status")? != "paid"
        || row.try_get::<String, _>("order_status")? != "processing"
    {
        return Err(AppError::Conflict(
            "Shipment requires a paid processing order".into(),
        ));
    }
    let count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM shipments WHERE order_id=?")
        .bind(order)
        .fetch_one(&mut *tx)
        .await?;
    if count != 0 {
        return Err(AppError::Conflict(
            "Whole-order shipment already exists; partial fulfilment is not configured".into(),
        ));
    }
    sqlx::query("INSERT INTO shipments(order_id,method_code,carrier,tracking_number,status,shipped_at) VALUES(?,?,?,?,'shipped',UTC_TIMESTAMP(6))").bind(order).bind(input.method_code).bind(input.carrier).bind(input.tracking_number).execute(&mut *tx).await?;
    journal(&mut tx, order, actor, "shipment", &request, &hash).await?;
    tx.commit().await?;
    read(pool, order, None).await
}

/// Replace an owned billing/shipping snapshot only while its order is an unpaid draft.
pub async fn address(
    pool: &MySqlPool,
    order: u64,
    kind: &str,
    value: Value,
) -> Result<Value, AppError> {
    if !matches!(kind, "billing" | "shipping") {
        return Err(AppError::BadRequest("Invalid address type".into()));
    }
    let fields: &[(&str, usize)] = &[
        ("first_name", 100),
        ("last_name", 100),
        ("recipient_name", 255),
        ("company_name", 255),
        ("email", 320),
        ("phone", 40),
        ("address_line", 500),
        ("address_line_2", 500),
        ("ward", 150),
        ("district", 150),
        ("city", 150),
        ("province", 150),
        ("country_code", 2),
        ("postal_code", 30),
    ];
    let object = super::super::accounts::repository::fields(value, fields, true)?;
    let mut tx = pool.begin().await?;
    let row = lock(&mut tx, order).await?;
    if row.try_get::<String, _>("order_status")? != "draft"
        || row.try_get::<String, _>("payment_status")? != "unpaid"
    {
        return Err(AppError::Conflict(
            "Only unpaid draft address snapshots may be edited".into(),
        ));
    }
    sqlx::query("INSERT INTO order_addresses(order_id,address_type) VALUES(?,?) ON DUPLICATE KEY UPDATE address_type=VALUES(address_type)").bind(order).bind(kind).execute(&mut *tx).await?;
    let address: u64 = sqlx::query_scalar(
        "SELECT id FROM order_addresses WHERE order_id=? AND address_type=? FOR UPDATE",
    )
    .bind(order)
    .bind(kind)
    .fetch_one(&mut *tx)
    .await?;
    super::super::accounts::repository::patch(&mut tx, "order_addresses", "id", address, &object)
        .await?;
    tx.commit().await?;
    read(pool, order, None).await
}

/// Recalculate native draft totals from line/fee/coupon records without altering imported orders.
async fn recalculate(connection: &mut MySqlConnection, order: u64) -> Result<(), AppError> {
    let row=sqlx::query("SELECT CAST(COALESCE(SUM(subtotal_amount),0) AS CHAR) AS subtotal,CAST(COALESCE(SUM(line_total),0) AS CHAR) AS lines,CAST(COALESCE(SUM(tax_amount),0) AS CHAR) AS tax FROM order_items WHERE order_id=?").bind(order).fetch_one(&mut *connection).await?;
    let line_total = money(&row.try_get::<String, _>("lines")?)?;
    let mut taxes = money(&row.try_get::<String, _>("tax")?)?;
    let adjustments=sqlx::query("SELECT CAST(COALESCE(SUM(amount),0) AS CHAR) AS amount,CAST(COALESCE(SUM(tax_amount),0) AS CHAR) AS tax FROM order_adjustments WHERE order_id=?").bind(order).fetch_one(&mut *connection).await?;
    let fees = money(&adjustments.try_get::<String, _>("amount")?)?;
    taxes = taxes
        .checked_add(money(&adjustments.try_get::<String, _>("tax")?)?)
        .ok_or_else(|| AppError::BadRequest("Tax overflow".into()))?;
    let discounts: String = sqlx::query_scalar(
        "SELECT CAST(COALESCE(SUM(discount_amount),0) AS CHAR) FROM order_coupons WHERE order_id=?",
    )
    .bind(order)
    .fetch_one(&mut *connection)
    .await?;
    let discount = money(&discounts)?;
    if discount > line_total {
        return Err(AppError::Conflict("Discount exceeds line total".into()));
    }
    let total = line_total
        .checked_sub(discount)
        .and_then(|v| v.checked_add(fees))
        .and_then(|v| v.checked_add(taxes))
        .ok_or_else(|| AppError::BadRequest("Total overflow".into()))?;
    money(&amount(total))?;
    sqlx::query("UPDATE orders SET subtotal_amount=?,discount_amount=?,fee_amount=?,tax_amount=?,total_amount=?,updated_at=UTC_TIMESTAMP(6) WHERE id=?")
        .bind(row.try_get::<String,_>("subtotal")?).bind(amount(discount)).bind(amount(fees)).bind(amount(taxes)).bind(amount(total)).bind(order).execute(connection).await?;
    Ok(())
}

/// Adjust the quantity of one server-priced draft line; historical order item values are immutable.
pub async fn quantity(
    pool: &MySqlPool,
    order: u64,
    item: u64,
    quantity: Option<&str>,
) -> Result<Value, AppError> {
    let mut tx = pool.begin().await?;
    let row = lock(&mut tx, order).await?;
    if row.try_get::<String, _>("order_status")? != "draft"
        || row.try_get::<String, _>("payment_status")? != "unpaid"
    {
        return Err(AppError::Conflict(
            "Only unpaid draft items may be edited".into(),
        ));
    }
    let unit: Option<String> = sqlx::query_scalar(
        "SELECT CAST(unit_price AS CHAR) FROM order_items WHERE id=? AND order_id=? FOR UPDATE",
    )
    .bind(item)
    .bind(order)
    .fetch_optional(&mut *tx)
    .await?;
    let unit = money(&unit.ok_or(AppError::NotFound)?)?;
    if let Some(quantity) = quantity {
        let quantity = money(quantity)?;
        if quantity <= Decimal::ZERO {
            return Err(AppError::BadRequest("Quantity must be positive".into()));
        }
        let line = unit
            .checked_mul(quantity)
            .ok_or_else(|| AppError::BadRequest("Line total overflow".into()))?
            .round_dp_with_strategy(4, RoundingStrategy::MidpointAwayFromZero);
        money(&amount(line))?;
        sqlx::query("UPDATE order_items SET quantity=?,subtotal_amount=?,line_total=? WHERE id=? AND order_id=?").bind(amount(quantity)).bind(amount(line)).bind(amount(line)).bind(item).bind(order).execute(&mut *tx).await?;
    } else {
        sqlx::query("DELETE FROM order_items WHERE id=? AND order_id=?")
            .bind(item)
            .bind(order)
            .execute(&mut *tx)
            .await?;
    }
    recalculate(&mut tx, order).await?;
    tx.commit().await?;
    read(pool, order, None).await
}

/// Persist a manually authorized draft fee or coupon snapshot; current schema has no automatic coupon rules engine.
pub async fn adjustment(
    pool: &MySqlPool,
    order: u64,
    kind: &str,
    value: Value,
) -> Result<Value, AppError> {
    let object = value
        .as_object()
        .ok_or_else(|| AppError::BadRequest("Expected adjustment object".into()))?;
    let allowed = if kind == "coupons" {
        vec!["coupon_code", "amount"]
    } else {
        vec!["name", "amount"]
    };
    if object.keys().any(|key| !allowed.contains(&key.as_str())) {
        return Err(AppError::BadRequest("Unsupported adjustment field".into()));
    }
    let name = object
        .get(if kind == "coupons" {
            "coupon_code"
        } else {
            "name"
        })
        .and_then(Value::as_str)
        .filter(|s| !s.trim().is_empty() && s.chars().count() <= 255)
        .ok_or_else(|| AppError::BadRequest("Adjustment name/code required".into()))?;
    let value = money(object.get("amount").and_then(Value::as_str).unwrap_or(""))?;
    let mut tx = pool.begin().await?;
    let row = lock(&mut tx, order).await?;
    if row.try_get::<String, _>("order_status")? != "draft"
        || row.try_get::<String, _>("payment_status")? != "unpaid"
    {
        return Err(AppError::Conflict(
            "Only unpaid drafts allow manual adjustments".into(),
        ));
    }
    match kind {
        "coupons" => {
            sqlx::query(
                "INSERT INTO order_coupons(order_id,coupon_code,discount_amount) VALUES(?,?,?)",
            )
            .bind(order)
            .bind(name)
            .bind(amount(value))
            .execute(&mut *tx)
            .await?;
        }
        "adjustments" => {
            sqlx::query("INSERT INTO order_adjustments(order_id,adjustment_type,name,amount) VALUES(?,'fee',?,?)").bind(order).bind(name).bind(amount(value)).execute(&mut *tx).await?;
        }
        _ => return Err(AppError::NotFound),
    }
    recalculate(&mut tx, order).await?;
    tx.commit().await?;
    read(pool, order, None).await
}

/// Read refund allocation snapshots only under their owning order.
pub async fn refund_items(
    pool: &MySqlPool,
    order: u64,
    refund: u64,
    page: Pagination,
) -> Result<Page, AppError> {
    let found: Option<u64> = sqlx::query_scalar("SELECT id FROM refunds WHERE id=? AND order_id=?")
        .bind(refund)
        .bind(order)
        .fetch_optional(pool)
        .await?;
    if found.is_none() {
        return Err(AppError::NotFound);
    }
    let (page, size, offset) = page.bounds()?;
    let total: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM refund_items WHERE refund_id=?")
        .bind(refund)
        .fetch_one(pool)
        .await?;
    let rows:Vec<String>=sqlx::query_scalar("SELECT JSON_OBJECT('id',CAST(id AS CHAR),'order_item_id',CAST(order_item_id AS CHAR),'shipment_id',CAST(shipment_id AS CHAR),'adjustment_id',CAST(adjustment_id AS CHAR),'item_type',item_type,'item_name',item_name,'quantity',CAST(quantity AS CHAR),'amount',CAST(amount AS CHAR),'tax_amount',CAST(tax_amount AS CHAR)) FROM refund_items WHERE refund_id=? ORDER BY id LIMIT ? OFFSET ?").bind(refund).bind(size).bind(offset).fetch_all(pool).await?;
    Ok(Page {
        items: rows
            .into_iter()
            .map(decode_record)
            .collect::<Result<_, _>>()?,
        pagination: PageInfo {
            page,
            per_page: size,
            total: total as u64,
        },
    })
}

/// Add a server-priced line to an unpaid draft; variant attributes are copied into the order snapshot.
pub async fn add_item(pool: &MySqlPool, order: u64, input: Item) -> Result<Value, AppError> {
    let variant = id(&input.variant_id)?;
    let quantity = money(&input.quantity)?;
    if quantity <= Decimal::ZERO {
        return Err(AppError::BadRequest("Quantity must be positive".into()));
    }
    let mut tx = pool.begin().await?;
    let row = lock(&mut tx, order).await?;
    if row.try_get::<String, _>("order_status")? != "draft"
        || row.try_get::<String, _>("payment_status")? != "unpaid"
    {
        return Err(AppError::Conflict(
            "Only unpaid drafts accept new lines".into(),
        ));
    }
    let exists: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM order_items WHERE order_id=? AND product_variant_id=?",
    )
    .bind(order)
    .bind(variant)
    .fetch_one(&mut *tx)
    .await?;
    if exists > 0 {
        return Err(AppError::Conflict(
            "Variant already exists in this order; change its quantity".into(),
        ));
    }
    let selected=sqlx::query("SELECT v.product_id,v.sku,v.currency,p.name,CAST(IF(v.sale_price IS NOT NULL AND (v.sale_starts_at IS NULL OR v.sale_starts_at<=UTC_TIMESTAMP(3)) AND (v.sale_ends_at IS NULL OR v.sale_ends_at>=UTC_TIMESTAMP(3)),v.sale_price,COALESCE(v.regular_price,v.price)) AS CHAR) AS price FROM product_variants v JOIN products p ON p.id=v.product_id WHERE v.id=? AND v.status='active' AND p.status='published' AND p.deleted_at IS NULL FOR UPDATE").bind(variant).fetch_optional(&mut *tx).await?.ok_or_else(||AppError::BadRequest("Variant is not available".into()))?;
    if selected.try_get::<String, _>("currency")? != row.try_get::<String, _>("currency_code")? {
        return Err(AppError::BadRequest(
            "Variant currency differs from order".into(),
        ));
    }
    let price = money(&selected.try_get::<String, _>("price")?)?;
    let line = price
        .checked_mul(quantity)
        .ok_or_else(|| AppError::BadRequest("Line total overflow".into()))?
        .round_dp_with_strategy(4, RoundingStrategy::MidpointAwayFromZero);
    money(&amount(line))?;
    let attributes = attribute_snapshot(&mut tx, variant).await?;
    sqlx::query("INSERT INTO order_items(order_id,product_id,product_variant_id,product_name,sku,selected_attributes,quantity,unit_price,subtotal_amount,line_total) VALUES(?,?,?,?,?,?,?,?,?,?)")
        .bind(order).bind(selected.try_get::<u64,_>("product_id")?).bind(variant).bind(selected.try_get::<String,_>("name")?).bind(selected.try_get::<String,_>("sku")?).bind(attributes).bind(amount(quantity)).bind(amount(price)).bind(amount(line)).bind(amount(line)).execute(&mut *tx).await?;
    recalculate(&mut tx, order).await?;
    tx.commit().await?;
    read(pool, order, None).await
}

/// Capture exact/any attribute identity and display text as immutable order line metadata.
async fn attribute_snapshot(
    connection: &mut MySqlConnection,
    variant: u64,
) -> Result<Value, AppError> {
    let rows:Vec<String>=sqlx::query_scalar("SELECT JSON_OBJECT('attribute_id',CAST(a.id AS CHAR),'attribute_code',a.slug,'attribute_name',a.name,'selection_mode',s.selection_mode,'value_id',CAST(v.id AS CHAR),'value_name',v.name) FROM product_variant_attribute_values s JOIN product_attributes a ON a.id=s.attribute_id LEFT JOIN product_attributes v ON v.id=s.attribute_value_id AND v.parent_id=s.attribute_id WHERE s.product_variant_id=? ORDER BY a.id").bind(variant).fetch_all(connection).await?;
    Ok(json!(
        rows.into_iter()
            .map(decode)
            .collect::<Result<Vec<_>, _>>()?
    ))
}

/// Remove one manually recorded draft fee/coupon without allowing historical financial snapshots to be deleted.
pub async fn remove_adjustment(
    pool: &MySqlPool,
    order: u64,
    kind: &str,
    id: u64,
) -> Result<Value, AppError> {
    let table = match kind {
        "adjustments" => "order_adjustments",
        "coupons" => "order_coupons",
        _ => return Err(AppError::NotFound),
    };
    let mut tx = pool.begin().await?;
    let row = lock(&mut tx, order).await?;
    if row.try_get::<String, _>("order_status")? != "draft"
        || row.try_get::<String, _>("payment_status")? != "unpaid"
    {
        return Err(AppError::Conflict(
            "Only unpaid draft adjustments may be removed".into(),
        ));
    }
    let found = sqlx::query(&format!("DELETE FROM {table} WHERE id=? AND order_id=?"))
        .bind(id)
        .bind(order)
        .execute(&mut *tx)
        .await?;
    if found.rows_affected() != 1 {
        return Err(AppError::NotFound);
    }
    recalculate(&mut tx, order).await?;
    tx.commit().await?;
    read(pool, order, None).await
}

/// Advance a whole-order shipment from shipped to delivered under its owning order lock.
pub async fn deliver(
    pool: &MySqlPool,
    order: u64,
    shipment: u64,
    input: Transition,
) -> Result<Value, AppError> {
    if input.expected_status != "shipped" || input.status != "delivered" {
        return Err(AppError::BadRequest(
            "Only shipped-to-delivered transition is supported".into(),
        ));
    }
    let mut tx = pool.begin().await?;
    lock(&mut tx, order).await?;
    let status: Option<String> =
        sqlx::query_scalar("SELECT status FROM shipments WHERE id=? AND order_id=? FOR UPDATE")
            .bind(shipment)
            .bind(order)
            .fetch_optional(&mut *tx)
            .await?;
    let status = status.ok_or(AppError::NotFound)?;
    if status != "delivered" {
        if status != "shipped" {
            return Err(AppError::Conflict("Shipment state changed".into()));
        }
        sqlx::query("UPDATE shipments SET status='delivered',delivered_at=UTC_TIMESTAMP(6) WHERE id=? AND order_id=?").bind(shipment).bind(order).execute(&mut *tx).await?;
    }
    tx.commit().await?;
    read(pool, order, None).await
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Legacy lines derive historical unit price before discount without using current product prices.
    #[test]
    fn legacy_unit_price_uses_subtotal_and_preserves_explicit_price() {
        for (subtotal, quantity, expected) in [
            ("300000.0000", "2.0000", "150000"),
            ("10.0000", "3.0000", "3.3333"),
            ("1.0000", "6.0000", "0.1667"),
            ("0.0000", "2.0000", "0"),
            ("12.5000", "0.5000", "25"),
        ] {
            let result = decode_record(
                json!({
                    "unit_price": null, "subtotal_amount": subtotal,
                    "quantity": quantity, "line_total": "1.0000"
                })
                .to_string(),
            )
            .unwrap();
            assert_eq!(result["unit_price"], expected);
        }
        let explicit = decode_record(
            json!({
                "unit_price": "0.0000", "subtotal_amount": "30.0000", "quantity": "2.0000"
            })
            .to_string(),
        )
        .unwrap();
        assert_eq!(explicit["unit_price"], "0");
        let invalid = decode_record(
            json!({
                "unit_price": null, "subtotal_amount": "30.0000", "quantity": "0.0000"
            })
            .to_string(),
        )
        .unwrap();
        assert!(invalid["unit_price"].is_null());
    }

    /// Decimal output stays exact while removing padding without modifying order snapshots or IDs.
    #[test]
    fn order_decimals_trim_padding_and_preserve_snapshots() {
        let record = json!({
            "id": "1500",
            "product_name": "Model 1.0000",
            "quantity": "2.0000",
            "unit_price": "150000.0000",
            "subtotal_amount": "300000.0000",
            "discount_amount": "0.0000",
            "tax_amount": "12.5000",
            "line_total": "999999999999999.9999",
            "amount": "0.0001",
            "refunded_amount": null,
            "selected_attributes": {"amount": "1.0000"}
        });
        let result = decode_record(record.to_string()).unwrap();
        assert_eq!(result["quantity"], "2");
        assert_eq!(result["unit_price"], "150000");
        assert_eq!(result["subtotal_amount"], "300000");
        assert_eq!(result["discount_amount"], "0");
        assert_eq!(result["tax_amount"], "12.5");
        assert_eq!(result["line_total"], "999999999999999.9999");
        assert_eq!(result["amount"], "0.0001");
        assert_eq!(result["id"], record["id"]);
        assert_eq!(result["product_name"], record["product_name"]);
        assert_eq!(result["selected_attributes"], record["selected_attributes"]);
        assert!(result["refunded_amount"].is_null());
    }
}
