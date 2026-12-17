//! Aggregate legacy order import with exact money and transaction-safe snapshots.
//! Import tổng thể đơn legacy với tiền chính xác và snapshot trong transaction.
use super::{
    super::{report::MigrationReport, source::WordPressSource},
    common,
    order_money::Amount,
    order_source::{self, Item, Meta, Order, get},
};
use chrono::{DateTime, NaiveDateTime};
use sqlx::{MySqlConnection, MySqlPool};
use std::collections::BTreeMap;

/// Decode an explicitly UTC timestamp without accepting zero dates.
/// Đọc timestamp UTC rõ ràng, từ chối ngày zero.
fn date(value: &str) -> Result<NaiveDateTime, String> {
    NaiveDateTime::parse_from_str(value, "%Y-%m-%d %H:%M:%S%.f")
        .map_err(|_| "invalid UTC order timestamp".into())
}

/// Decode optional paid/completed timestamps from numeric or textual metadata.
/// Đọc thời gian thanh toán/hoàn tất từ số epoch hoặc chuỗi.
fn event_date(meta: &Meta, key: &str) -> Result<Option<NaiveDateTime>, String> {
    get(meta, key)
        .filter(|v| *v != "0")
        .map(|v| {
            if let Ok(epoch) = v.parse::<i64>() {
                DateTime::from_timestamp(epoch, 0)
                    .map(|d| d.naive_utc())
                    .ok_or("invalid event timestamp".into())
            } else {
                date(v)
            }
        })
        .transpose()
}

/// Parse required source decimal without inventing zero.
/// Đọc decimal bắt buộc, không tự tạo giá trị zero.
fn money(meta: &Meta, key: &str) -> Result<Amount, String> {
    Amount::parse(get(meta, key).ok_or_else(|| format!("missing amount key {key}"))?)
}

/// Parse optional decimal when the source omits a component.
/// Đọc decimal tùy chọn khi nguồn không có thành phần tiền.
fn optional_money(meta: &Meta, key: &str) -> Result<Amount, String> {
    get(meta, key)
        .map(Amount::parse)
        .transpose()
        .map(|a| a.unwrap_or_default())
}

/// Resolve optional source IDs with strict parsing.
/// Đọc source ID tùy chọn, từ chối định dạng sai.
fn source_id(meta: &Meta, key: &str) -> Result<u64, String> {
    get(meta, key)
        .unwrap_or("0")
        .parse()
        .map_err(|_| format!("invalid source identifier {key}"))
}

/// Validate and map core order statuses without inventing payment evidence.
/// Kiểm tra trạng thái đơn, không suy diễn chứng cứ thanh toán.
fn status(value: &str) -> Result<&str, String> {
    match value.strip_prefix("wc-").unwrap_or(value) {
        s @ ("pending" | "processing" | "on-hold" | "completed" | "cancelled" | "failed"
        | "refunded") => Ok(s),
        "auto-draft" | "checkout-draft" | "draft" => Ok("draft"),
        _ => Err(format!("unsupported order status: {value}")),
    }
}

/// Summarize source lines without double-counting coupon or tax items.
/// Tổng hợp dòng nguồn, không cộng trùng coupon hoặc tax item.
fn totals(order: &Order) -> Result<[Amount; 6], String> {
    let (mut subtotal, mut discount, mut shipping, mut fees, mut tax) = (
        Amount::default(),
        Amount::default(),
        Amount::default(),
        Amount::default(),
        Amount::default(),
    );
    for item in &order.items {
        match item.kind.as_str() {
            "line_item" => {
                if money(&item.meta, "_qty")?.0 <= 0 {
                    return Err(format!("item {}: quantity must be positive", item.id));
                }
                let sub = money(&item.meta, "_line_subtotal")?;
                let total = money(&item.meta, "_line_total")?;
                subtotal = subtotal.add(sub)?;
                discount = discount.add(sub.sub(total)?)?;
                tax = tax.add(optional_money(&item.meta, "_line_tax")?)?;
                optional_money(&item.meta, "_line_subtotal_tax")?;
            }
            "shipping" => {
                shipping = shipping.add(money(&item.meta, "cost")?)?;
                tax = tax.add(shipping_tax(item)?)?;
            }
            "fee" => {
                fees = fees.add(money(&item.meta, "_line_total")?)?;
                tax = tax.add(optional_money(&item.meta, "_line_tax")?)?;
            }
            "coupon" => {
                money(&item.meta, "discount_amount")?;
                optional_money(&item.meta, "discount_amount_tax")?;
            }
            "tax" => {}
            _ => return Err(format!("item {}: unsupported order item type", item.id)),
        }
    }
    let calculated = subtotal.sub(discount)?.add(shipping)?.add(fees)?.add(tax)?;
    let total = money(&order.meta, "_order_total")?;
    // Fail closed on rounding differences until a source currency rounding policy is reviewed.
    if calculated != total {
        return Err(format!("order {}: line/header total mismatch", order.id));
    }
    let header_tax = optional_money(&order.meta, "_order_tax")?
        .add(optional_money(&order.meta, "_order_shipping_tax")?)?;
    if header_tax != tax {
        return Err(format!("order {}: line/header tax mismatch", order.id));
    }
    if let Some(v) = get(&order.meta, "_order_shipping") {
        if Amount::parse(v)? != shipping {
            return Err(format!("order {}: shipping mismatch", order.id));
        }
    }
    if let Some(v) = get(&order.meta, "_cart_discount") {
        if Amount::parse(v)? != discount {
            return Err(format!("order {}: discount mismatch", order.id));
        }
    }
    Ok([subtotal, discount, shipping, fees, tax, total])
}

/// Decode shipping tax arrays using the bounded, non-executing PHP parser.
/// Đọc mảng thuế shipping bằng parser PHP giới hạn, không thực thi.
fn shipping_tax(item: &Item) -> Result<Amount, String> {
    let Some(raw) = get(&item.meta, "taxes") else {
        return Ok(Amount::default());
    };
    let value = super::super::transformer::php_serialized::parse(raw)?;
    sum_tax(&value)
}

/// Sum scalar tax amounts inside a decoded array.
/// Cộng các giá trị thuế scalar trong mảng đã giải mã.
fn sum_tax(value: &super::super::transformer::php_serialized::Value) -> Result<Amount, String> {
    use super::super::transformer::php_serialized::Value;
    match value {
        Value::Text(s) => Amount::parse(s),
        Value::Array(items) => items
            .values()
            .try_fold(Amount::default(), |sum, v| sum.add(sum_tax(v)?)),
        _ => Err("invalid shipping tax payload".into()),
    }
}

/// Keep historical identities nullable only when the snapshot proves the source user is absent.
/// Chỉ để user NULL khi snapshot xác nhận user nguồn không còn, không gán user tùy ý.
async fn user_link(
    conn: &mut MySqlConnection,
    source: &WordPressSource,
    order: &Order,
    id: u64,
) -> Result<Option<u64>, String> {
    if id == 0 || order.missing_users.contains(&id) {
        return Ok(None);
    }
    let target = common::resolve(conn, source.identity(), "users", id, "users")
        .await
        .map_err(|error| {
            if error.starts_with("[blocked_dependency]") {
                format!("{error}; source user {id} exists but has no users mapping for this source; import users with the same source configuration before orders")
            } else {
                error
            }
        })?;
    Ok(Some(target))
}

/// Record a source-only warning in the same transaction, once per source identity/message.
/// Ghi cảnh báo nguồn cùng transaction, chống trùng theo source và nội dung.
async fn audit_warning(
    conn: &mut MySqlConnection,
    source: &WordPressSource,
    order: u64,
    message: &str,
    run: &str,
) -> Result<(), String> {
    let exists:bool=sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM migration_error_logs WHERE module='orders' AND source_entity_id=? AND error_code='ORDER_LEGACY_REFERENCE' AND BINARY message=BINARY ?)")
        .bind(order.to_string()).bind(message).fetch_one(&mut *conn).await.map_err(common::db_error)?;
    if !exists {
        sqlx::query("INSERT INTO migration_error_logs(run_id,module,source_entity_id,error_code,message,retryable) VALUES (?,'orders',?,'ORDER_LEGACY_REFERENCE',?,FALSE)")
        .bind(run).bind(order.to_string()).bind(message).execute(conn).await.map_err(common::db_error)?;
    }
    let _ = source;
    Ok(())
}

/// Resolve nullable product links only when the original entity really was deleted.
/// Chỉ để NULL product link khi entity nguồn thực sự đã bị xóa.
async fn product_link(
    conn: &mut MySqlConnection,
    source: &WordPressSource,
    kind: &str,
    id: u64,
    target: &str,
) -> Result<Option<u64>, String> {
    if id == 0 {
        return Ok(None);
    }
    let mapped:Option<u64>=sqlx::query_scalar("SELECT target_entity_id FROM migration_entity_maps WHERE source_system=? AND source_entity_type=? AND source_entity_id=? AND target_entity_type=?").bind(source.identity()).bind(kind).bind(id.to_string()).bind(target).fetch_optional(&mut *conn).await.map_err(common::db_error)?;
    if let Some(id) = mapped {
        common::verify_target(conn, target, id).await?;
        return Ok(Some(id));
    }
    let exists: bool = sqlx::query_scalar(&format!(
        "SELECT EXISTS(SELECT 1 FROM \x60{}posts\x60 WHERE ID=?)",
        source.prefix()
    ))
    .bind(id)
    .fetch_one(source.pool())
    .await
    .map_err(common::db_error)?;
    if exists {
        Err(super::super::policy::blocked_dependency(kind, id))
    } else {
        Ok(None)
    }
}

/// Fingerprint all persisted order components to detect target edits on rerun.
/// Fingerprint mọi thành phần đích để phát hiện chỉnh sửa khi chạy lại.
async fn target_hash(conn: &mut MySqlConnection, id: u64) -> Result<String, String> {
    let mut snapshot = Vec::<(String, Vec<String>)>::new();
    for table in [
        "orders",
        "order_items",
        "order_addresses",
        "order_adjustments",
        "order_coupons",
        "order_notes",
        "payments",
        "shipments",
        "refunds",
        "refund_items",
    ] {
        let columns:Vec<String>=sqlx::query_scalar("SELECT COLUMN_NAME FROM information_schema.COLUMNS WHERE TABLE_SCHEMA=DATABASE() AND TABLE_NAME=? ORDER BY ORDINAL_POSITION").bind(table).fetch_all(&mut *conn).await.map_err(common::db_error)?;
        if columns.is_empty() {
            return Err(format!("missing target table {table}"));
        }
        let fields = columns
            .iter()
            .map(|c| format!("'{c}',\x60{c}\x60"))
            .collect::<Vec<_>>()
            .join(",");
        let filter = match table {
            "orders" => "id=?",
            "refund_items" => "refund_id IN (SELECT id FROM refunds WHERE order_id=?)",
            _ => "order_id=?",
        };
        let rows: Vec<String> = sqlx::query_scalar(&format!(
            "SELECT CAST(JSON_OBJECT({fields}) AS CHAR) FROM {table} WHERE {filter} ORDER BY id"
        ))
        .bind(id)
        .fetch_all(&mut *conn)
        .await
        .map_err(common::db_error)?;
        snapshot.push((table.into(), rows));
    }
    common::fingerprint(&snapshot)
}

/// Import or deeply preflight the complete order aggregate without external side effects.
/// Import hoặc preflight đầy đủ đơn và thành phần, không phát sinh tác động ngoài database.
pub async fn import_orders(
    source: &WordPressSource,
    target: &MySqlPool,
    confirm: bool,
) -> Result<MigrationReport, String> {
    let orders = order_source::load(source).await?;
    let mut report = MigrationReport {
        run_id: uuid::Uuid::new_v4().to_string(),
        module: "orders".into(),
        checked: orders.len() as u64,
        ..Default::default()
    };
    let mut warnings = Vec::new();
    let mut failures = Vec::new();
    if confirm {
        for order in &orders {
            let mut tx = target.begin().await.map_err(common::db_error)?;
            let mut order_warnings = Vec::new();
            for entry in std::iter::once(order).chain(order.refunds.iter()) {
                for id in &entry.missing_users {
                    let message = format!(
                        "source_system={}; order/refund {}: source user {id} absent; nullable user references preserved as NULL",
                        source.identity(),
                        entry.id
                    );
                    audit_warning(&mut tx, source, order.id, &message, &report.run_id).await?;
                    order_warnings.push(message);
                }
            }
            match process(&mut tx, source, order, true, &report.run_id).await {
                Ok(true) => {
                    tx.commit().await.map_err(common::db_error)?;
                    report.existing += 1;
                }
                Ok(false) => {
                    tx.commit().await.map_err(common::db_error)?;
                    report.inserted += 1;
                }
                Err(error) => {
                    tx.rollback().await.map_err(common::db_error)?;
                    failures.push(format!("order source ID {}: {error}", order.id));
                }
            }
            warnings.extend(order_warnings);
        }
    } else {
        let mut tx = target.begin().await.map_err(common::db_error)?;
        target_hash(&mut tx, 0).await?;
        for order in &orders {
            for entry in std::iter::once(order).chain(order.refunds.iter()) {
                for id in &entry.missing_users {
                    warnings.push(format!(
                        "source_system={}; order/refund {}: source user {id} absent; nullable user references preserved as NULL",
                        source.identity(), entry.id
                    ));
                }
            }
            match process(&mut tx, source, order, false, &report.run_id).await {
                Ok(true) => report.existing += 1,
                Ok(false) => {}
                Err(error) => failures.push(format!("order source ID {}: {error}", order.id)),
            }
        }
        tx.rollback().await.map_err(common::db_error)?;
    }
    report.order_warnings = Some(warnings);
    report.errors = failures.len() as u64;
    report.order_failures = Some(failures);
    Ok(report)
}

/// Validate dependencies and write one aggregate inside the caller transaction.
/// Kiểm tra dependency và ghi một aggregate trong transaction của caller.
async fn process(
    conn: &mut MySqlConnection,
    source: &WordPressSource,
    order: &Order,
    confirm: bool,
    run: &str,
) -> Result<bool, String> {
    let modified = date(&order.modified)?;
    let date = date(&order.date)?;
    let status = status(&order.status)?;
    let currency = get(&order.meta, "_order_currency").ok_or("missing currency")?;
    if currency.len() != 3 || !currency.bytes().all(|c| c.is_ascii_uppercase()) {
        return Err("invalid currency".into());
    }
    let prices_include_tax = match get(&order.meta, "_prices_include_tax") {
        Some("yes") => true,
        Some("no") | None => false,
        _ => return Err("invalid prices_include_tax".into()),
    };
    let totals = totals(order)?;
    let paid = event_date(&order.meta, "_date_paid")?;
    let completed = event_date(&order.meta, "_date_completed")?;
    // Legacy local-time date strings are not interpreted as UTC without explicit timezone policy.
    if paid.is_none() && get(&order.meta, "_paid_date").is_some() {
        return Err("legacy local paid date requires timezone review".into());
    }
    let uid = source_id(&order.meta, "_customer_user")?;
    let user = user_link(conn, source, order, uid).await?;
    let mut links = BTreeMap::new();
    for item in &order.items {
        if item.kind == "line_item" {
            let pid = source_id(&item.meta, "_product_id")?;
            let vid = source_id(&item.meta, "_variation_id")?;
            let product = product_link(conn, source, "products", pid, "products").await?;
            let variant = if vid > 0 {
                let variant =
                    product_link(conn, source, "product_variations", vid, "product_variants")
                        .await?;
                if variant.is_none() {
                    return Err(format!(
                        "order item {}: source variation {vid} has no target mapping",
                        item.id
                    ));
                }
                variant
            } else if let Some(product) = product {
                let default_variant: Option<u64> = sqlx::query_scalar(
                    "SELECT id FROM product_variants WHERE product_id=? AND is_default=TRUE",
                )
                .bind(product)
                .fetch_optional(&mut *conn)
                .await
                .map_err(common::db_error)?;
                Some(default_variant.ok_or_else(|| {
                    format!(
                        "order item {}: mapped product target ID {product} has no default variant; rerun products before orders",
                        item.id
                    )
                })?)
            } else {
                None
            };
            if let (Some(product), Some(variant)) = (product, variant) {
                let parent: u64 =
                    sqlx::query_scalar("SELECT product_id FROM product_variants WHERE id=?")
                        .bind(variant)
                        .fetch_one(&mut *conn)
                        .await
                        .map_err(common::db_error)?;
                if parent != product {
                    return Err("variation does not belong to product".into());
                }
            }
            links.insert(item.id, (product, variant));
        }
    }
    let mut note_authors = BTreeMap::new();
    for note in &order.notes {
        date::validate(&note.date)?;
        let author = user_link(conn, source, order, note.author).await?;
        note_authors.insert(note.id, author);
    }
    let mut refunded = Amount::default();
    for refund in &order.refunds {
        date::validate(&refund.date)?;
        refunded = refunded.add(money(&refund.meta, "_refund_amount")?)?;
        validate_refund(refund, order)?;
        let author = source_id(&refund.meta, "_refunded_by")?;
        if author > 0 {
            user_link(conn, source, refund, author).await?;
        }
    }
    if refunded.0 < 0 || refunded.0 > totals[5].0 {
        return Err("refund total outside order amount; review required".into());
    }
    let hash = common::fingerprint(order)?;
    if let Some(id) =
        common::existing(conn, source.identity(), "orders", order.id, "orders", &hash).await?
    {
        let actual = target_hash(conn, id).await?;
        common::existing(
            conn,
            source.identity(),
            "order_target_snapshot",
            order.id,
            "orders",
            &actual,
        )
        .await?
        .filter(|v| *v == id)
        .ok_or("target aggregate missing or changed")?;
        return Ok(true);
    }
    let number = format!("WP-{}-{}", &source.identity()[..12], order.id);
    let collision: bool =
        sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM orders WHERE order_number=?)")
            .bind(&number)
            .fetch_one(&mut *conn)
            .await
            .map_err(common::db_error)?;
    if collision {
        return Err("target order number collision".into());
    }
    if !confirm {
        return Ok(false);
    }
    let id=sqlx::query("INSERT INTO orders (order_number,user_id,customer_email,currency_code,order_status,payment_status,prices_include_tax,subtotal_amount,discount_amount,shipping_amount,fee_amount,tax_amount,total_amount,refunded_amount,customer_note,placed_at,paid_at,completed_at,created_at,updated_at) VALUES (?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?)")
        .bind(number).bind(user).bind(get(&order.meta,"_billing_email")).bind(currency).bind(status).bind(if paid.is_some(){"paid"}else{"unknown"}).bind(prices_include_tax)
        .bind(totals[0].text()).bind(totals[1].text()).bind(totals[2].text()).bind(totals[3].text()).bind(totals[4].text()).bind(totals[5].text()).bind(refunded.text()).bind(&order.note).bind(date).bind(paid).bind(completed).bind(date).bind(modified).execute(&mut *conn).await.map_err(common::db_error)?.last_insert_id();
    for address_type in ["billing", "shipping"] {
        let key =
            |field: &str| get(&order.meta, &format!("_{address_type}_{field}")).map(str::to_owned);
        sqlx::query("INSERT INTO order_addresses (order_id,address_type,first_name,last_name,recipient_name,company_name,email,phone,address_line,address_line_2,city,province,country_code,postal_code) VALUES (?,?,?,?,?,?,?,?,?,?,?,?,?,?)")
            .bind(id).bind(address_type).bind(key("first_name")).bind(key("last_name")).bind(format!("{} {}",key("first_name").unwrap_or_default(),key("last_name").unwrap_or_default()).trim()).bind(key("company")).bind(key("email")).bind(key("phone")).bind(key("address_1")).bind(key("address_2")).bind(key("city")).bind(key("state")).bind(key("country")).bind(key("postcode")).execute(&mut *conn).await.map_err(common::db_error)?;
    }
    for item in &order.items {
        write_item(conn, source, id, item, links.get(&item.id).copied(), run).await?;
    }
    for note in &order.notes {
        sqlx::query("INSERT INTO order_notes (order_id,author_id,author_name,content,is_customer_visible,created_at) VALUES (?,?,?,?,?,?)").bind(id).bind(note_authors[&note.id]).bind(&note.name).bind(&note.body).bind(note.customer_visible).bind(date::validate(&note.date)?).execute(&mut *conn).await.map_err(common::db_error)?;
    }
    if get(&order.meta, "_payment_method").is_some() || paid.is_some() {
        sqlx::query("INSERT INTO payments (order_id,method_code,method_title,transaction_id,amount,currency_code,status,paid_at,created_at) VALUES (?,?,?,?,?,?,?,?,?)")
            .bind(id).bind(get(&order.meta,"_payment_method")).bind(get(&order.meta,"_payment_method_title")).bind(get(&order.meta,"_transaction_id")).bind(if paid.is_some(){Some(totals[5].text())}else{None}).bind(currency).bind(if paid.is_some(){"paid"}else{"unknown"}).bind(paid).bind(date).execute(&mut *conn).await.map_err(common::db_error)?;
    }
    for refund in &order.refunds {
        write_refund(conn, source, id, refund, currency, run).await?;
    }
    common::save(
        conn,
        source.identity(),
        "orders",
        order.id,
        "orders",
        id,
        &hash,
        run,
    )
    .await?;
    let snapshot = target_hash(conn, id).await?;
    common::save(
        conn,
        source.identity(),
        "order_target_snapshot",
        order.id,
        "orders",
        id,
        &snapshot,
        run,
    )
    .await?;
    Ok(false)
}

/// Isolate UTC parsing for readable call sites with a date variable.
/// Tách parse UTC để không trùng tên biến date ở caller.
mod date {
    /// Parse a source timestamp strictly as UTC.
    /// Đọc timestamp nguồn theo UTC.
    pub fn validate(s: &str) -> Result<chrono::NaiveDateTime, String> {
        super::date(s)
    }
}

/// Validate refund line links and non-negative magnitudes before writing.
/// Kiểm tra liên kết dòng hoàn và magnitude trước khi ghi.
fn validate_refund(refund: &Order, parent: &Order) -> Result<(), String> {
    let amount = money(&refund.meta, "_refund_amount")?;
    if amount.0 < 0 {
        return Err("negative refund header".into());
    }
    for item in &refund.items {
        if item.kind == "tax" {
            if optional_money(&item.meta, "tax_amount")?.0 > 0
                || optional_money(&item.meta, "shipping_tax_amount")?.0 > 0
            {
                return Err("refund tax summary must be negative or zero".into());
            }
            continue;
        }
        if !matches!(item.kind.as_str(), "line_item" | "shipping" | "fee") {
            return Err("unsupported refund item type".into());
        }
        let original = source_id(&item.meta, "_refunded_item_id")?;
        if !parent
            .items
            .iter()
            .any(|i| i.id == original && i.kind == item.kind)
        {
            return Err(format!(
                "refund item {}: original line missing/type differs",
                item.id
            ));
        }
        let key = if item.kind == "shipping" {
            "cost"
        } else {
            "_line_total"
        };
        if money(&item.meta, key)?.0 > 0 {
            return Err("refund line amount must be negative or zero".into());
        }
    }
    Ok(())
}

/// Persist source order lines and typed identity maps, deriving unit price from subtotal/quantity.
/// Historical unit prices are rounded to four places; source totals remain unchanged.
/// Ghi các dòng đơn nguồn và mapping có kiểu.
async fn write_item(
    conn: &mut MySqlConnection,
    source: &WordPressSource,
    order: u64,
    item: &Item,
    links: Option<(Option<u64>, Option<u64>)>,
    run: &str,
) -> Result<(), String> {
    let (table, id) = match item.kind.as_str() {
        "line_item" => {
            let (product, variant) = links.ok_or("missing prepared product links")?;
            let sub = money(&item.meta, "_line_subtotal")?;
            let total = money(&item.meta, "_line_total")?;
            let metadata = serde_json::to_string(&item.meta)
                .map_err(|_| "item metadata serialization failed")?;
            let attributes = item
                .meta
                .iter()
                .filter(|(key, _)| !key.starts_with('_'))
                .collect::<BTreeMap<_, _>>();
            let id=sqlx::query("INSERT INTO order_items (order_id,product_id,product_variant_id,product_name,sku,selected_attributes,quantity,unit_price,subtotal_amount,discount_amount,tax_amount,subtotal_tax_amount,line_total,extra_data) VALUES (?,?,?,?,?,?,?,CAST(ROUND(CAST(? AS DECIMAL(19,4))/NULLIF(CAST(? AS DECIMAL(19,4)),0),4) AS DECIMAL(19,4)),?,?,?,?,?,?)")
                .bind(order).bind(product).bind(variant).bind(&item.name).bind(get(&item.meta,"_sku")).bind(serde_json::to_string(&attributes).map_err(|_|"attribute serialization failed")?).bind(money(&item.meta,"_qty")?.text()).bind(sub.text()).bind(money(&item.meta,"_qty")?.text()).bind(sub.text()).bind(sub.sub(total)?.text()).bind(optional_money(&item.meta,"_line_tax")?.text()).bind(optional_money(&item.meta,"_line_subtotal_tax")?.text()).bind(total.text()).bind(metadata).execute(&mut *conn).await.map_err(common::db_error)?.last_insert_id();
            ("order_items", id)
        }
        "shipping" => {
            let id=sqlx::query("INSERT INTO shipments (order_id,method_code,method_title,method_instance_id,shipping_amount,tax_amount) VALUES (?,?,?,?,?,?)").bind(order).bind(get(&item.meta,"method_id")).bind(&item.name).bind(get(&item.meta,"instance_id")).bind(money(&item.meta,"cost")?.text()).bind(shipping_tax(item)?.text()).execute(&mut *conn).await.map_err(common::db_error)?.last_insert_id();
            ("shipments", id)
        }
        "fee" => {
            let id=sqlx::query("INSERT INTO order_adjustments (order_id,adjustment_type,name,amount,tax_amount) VALUES (?,'fee',?,?,?)").bind(order).bind(&item.name).bind(money(&item.meta,"_line_total")?.text()).bind(optional_money(&item.meta,"_line_tax")?.text()).execute(&mut *conn).await.map_err(common::db_error)?.last_insert_id();
            ("order_adjustments", id)
        }
        "coupon" => {
            let id=sqlx::query("INSERT INTO order_coupons (order_id,coupon_code,discount_amount,discount_tax_amount) VALUES (?,?,?,?)").bind(order).bind(&item.name).bind(money(&item.meta,"discount_amount")?.text()).bind(optional_money(&item.meta,"discount_amount_tax")?.text()).execute(&mut *conn).await.map_err(common::db_error)?.last_insert_id();
            ("order_coupons", id)
        }
        "tax" => return Ok(()),
        _ => return Err("unsupported item".into()),
    };
    common::save(
        conn,
        source.identity(),
        "order_lines",
        item.id,
        table,
        id,
        &common::fingerprint(item)?,
        run,
    )
    .await
}

/// Persist historical refund amounts and original-line references, without gateway calls.
/// Ghi hoàn tiền lịch sử và tham chiếu dòng gốc, không gọi gateway.
async fn write_refund(
    conn: &mut MySqlConnection,
    source: &WordPressSource,
    order: u64,
    refund: &Order,
    currency: &str,
    run: &str,
) -> Result<(), String> {
    let author = source_id(&refund.meta, "_refunded_by")?;
    let author = user_link(conn, source, refund, author).await?;
    let id=sqlx::query("INSERT INTO refunds (order_id,amount,currency_code,reason,created_by,created_at) VALUES (?,?,?,?,?,?)").bind(order).bind(money(&refund.meta,"_refund_amount")?.text()).bind(currency).bind(get(&refund.meta,"_refund_reason").unwrap_or(&refund.note)).bind(author).bind(date(&refund.date)?).execute(&mut *conn).await.map_err(common::db_error)?.last_insert_id();
    for item in &refund.items {
        if item.kind == "tax" {
            sqlx::query("INSERT INTO refund_items(refund_id,item_type,item_name,amount,tax_amount,tax_breakdown) VALUES (?,'tax_summary',?,0,0,?)")
                .bind(id).bind(&item.name).bind(serde_json::to_string(&item.meta).map_err(|_|"refund tax serialization failed")?)
                .execute(&mut *conn).await.map_err(common::db_error)?;
            continue;
        }
        let table = match item.kind.as_str() {
            "line_item" => "order_items",
            "shipping" => "shipments",
            "fee" => "order_adjustments",
            _ => return Err("unsupported refund line".into()),
        };
        let original = common::resolve(
            conn,
            source.identity(),
            "order_lines",
            source_id(&item.meta, "_refunded_item_id")?,
            table,
        )
        .await?;
        let amount = money(
            &item.meta,
            if item.kind == "shipping" {
                "cost"
            } else {
                "_line_total"
            },
        )?;
        let tax = if item.kind == "shipping" {
            shipping_tax(item)?
        } else {
            optional_money(&item.meta, "_line_tax")?
        };
        let quantity = get(&item.meta, "_qty").map(Amount::parse).transpose()?;
        sqlx::query("INSERT INTO refund_items (refund_id,order_item_id,shipment_id,adjustment_id,item_type,item_name,quantity,amount,tax_amount) VALUES (?,?,?,?,?,?,?,?,?)")
            .bind(id).bind(if table=="order_items"{Some(original)}else{None}).bind(if table=="shipments"{Some(original)}else{None}).bind(if table=="order_adjustments"{Some(original)}else{None}).bind(&item.kind).bind(&item.name).bind(quantity.map(|n|Amount(n.0.abs()).text())).bind(Amount(amount.0.abs()).text()).bind(Amount(tax.0.abs()).text()).execute(&mut *conn).await.map_err(common::db_error)?;
    }
    common::save(
        conn,
        source.identity(),
        "refunds",
        refund.id,
        "refunds",
        id,
        &common::fingerprint(refund)?,
        run,
    )
    .await
}

#[cfg(test)]
mod tests {
    use super::*;
    /// Scan every order in an explicitly disposable dump, reporting all source validation failures.
    /// Quét mọi đơn trong dump tạm và báo mọi lỗi validation nguồn.
    #[tokio::test]
    #[ignore = "requires ORDER_DUMP_TEST_PORT and disposable wp_snapshot"]
    async fn audit_dump_orders() {
        let source = WordPressSource::connect(super::super::super::source::WordPressSourceConfig {
            host: "127.0.0.1".into(),
            port: std::env::var("ORDER_DUMP_TEST_PORT")
                .unwrap()
                .parse()
                .unwrap(),
            database: "wp_snapshot".into(),
            user: "cms_test".into(),
            password: "cms-test-only".into(),
            prefix: "shop_".into(),
        })
        .await
        .unwrap();
        let orders = order_source::load(&source).await.unwrap();
        let mut errors = Vec::new();
        for order in &orders {
            for result in [
                status(&order.status).map(|_| ()),
                date(&order.date).map(|_| ()),
                date(&order.modified).map(|_| ()),
                totals(order).map(|_| ()),
                event_date(&order.meta, "_date_paid").map(|_| ()),
                event_date(&order.meta, "_date_completed").map(|_| ()),
            ] {
                if let Err(error) = result {
                    errors.push(format!("order {}: {error}", order.id));
                }
            }
            for refund in &order.refunds {
                if let Err(error) = validate_refund(refund, order) {
                    errors.push(format!("refund {}: {error}", refund.id));
                }
            }
        }
        println!(
            "Scanned {} orders; {} errors: {:#?}",
            orders.len(),
            errors.len(),
            errors
        );
        assert!(errors.is_empty());
    }

    /// Import every dumped order into disposable schemas and test retry plus rollback.
    /// Import mọi đơn dump vào schema tạm, kiểm tra chạy lại và rollback.
    #[tokio::test]
    #[ignore = "requires ORDER_DUMP_TEST_PORT and disposable wp_snapshot"]
    async fn full_dump_order_import() {
        let port = std::env::var("ORDER_DUMP_TEST_PORT")
            .unwrap()
            .parse::<u16>()
            .unwrap();
        let opts = sqlx::mysql::MySqlConnectOptions::new()
            .host("127.0.0.1")
            .port(port)
            .username("cms_test")
            .password("cms-test-only");
        let admin = MySqlPool::connect_with(opts.clone().database("mysql"))
            .await
            .unwrap();
        let db = format!("order_test_{}", uuid::Uuid::new_v4().simple());
        sqlx::query(&format!(
            "CREATE DATABASE `{db}` CHARACTER SET utf8mb4 COLLATE utf8mb4_unicode_ci"
        ))
        .execute(&admin)
        .await
        .unwrap();
        let target = MySqlPool::connect_with(opts.database(&db)).await.unwrap();
        for migration in [
            include_str!("../../../../migrations/20261126000100_create_users.up.sql"),
            include_str!("../../../../migrations/20261215000500_create_product_brands.up.sql"),
            include_str!("../../../../migrations/20261215000600_create_products.up.sql"),
            include_str!("../../../../migrations/20261215000700_create_product_variants.up.sql"),
            include_str!(
                "../../../../migrations/20261213000300_create_migration_entity_maps.up.sql"
            ),
            include_str!(
                "../../../../migrations/20261213000500_create_migration_error_logs.up.sql"
            ),
            include_str!("../../../../migrations/20261215002200_create_orders.up.sql"),
            include_str!("../../../../migrations/20261215002300_create_order_items.up.sql"),
            include_str!("../../../../migrations/20261215002400_create_order_addresses.up.sql"),
            include_str!("../../../../migrations/20261215002500_create_order_adjustments.up.sql"),
            include_str!("../../../../migrations/20261215002600_create_order_coupons.up.sql"),
            include_str!("../../../../migrations/20261215002700_create_order_notes.up.sql"),
            include_str!("../../../../migrations/20261215002800_create_payments.up.sql"),
            include_str!("../../../../migrations/20261215002900_create_shipments.up.sql"),
            include_str!("../../../../migrations/20261215003000_create_refunds.up.sql"),
            include_str!("../../../../migrations/20261215003100_create_refund_items.up.sql"),
        ] {
            sqlx::raw_sql(migration).execute(&target).await.unwrap();
        }
        let source = WordPressSource::connect(super::super::super::source::WordPressSourceConfig {
            host: "127.0.0.1".into(),
            port,
            database: "wp_snapshot".into(),
            user: "cms_test".into(),
            password: "cms-test-only".into(),
            prefix: "shop_".into(),
        })
        .await
        .unwrap();
        // Destination dependency fixtures are deliberately offset: never assume IDs match WP.
        let users: Vec<(u64,)> = sqlx::query_as("SELECT ID FROM shop_users")
            .fetch_all(source.pool())
            .await
            .unwrap();
        let mut tx = target.begin().await.unwrap();
        for (id,) in users {
            let uid = sqlx::query(
                "INSERT INTO users(username,email,password_hash) VALUES (?,?,'fixture')",
            )
            .bind(format!("u{id}"))
            .bind(format!("u{id}@fixture.test"))
            .execute(&mut *tx)
            .await
            .unwrap()
            .last_insert_id();
            common::save(
                &mut tx,
                source.identity(),
                "users",
                id,
                "users",
                uid,
                &"0".repeat(64),
                &uuid::Uuid::new_v4().to_string(),
            )
            .await
            .unwrap();
        }
        let products: Vec<(u64,)> =
            sqlx::query_as("SELECT ID FROM shop_posts WHERE post_type='product'")
                .fetch_all(source.pool())
                .await
                .unwrap();
        let mut product_ids = BTreeMap::new();
        for (id,) in products {
            let pid =
                sqlx::query("INSERT INTO products(product_code,name,slug) VALUES (?,'Fixture',?)")
                    .bind(format!("p{id}"))
                    .bind(format!("p{id}"))
                    .execute(&mut *tx)
                    .await
                    .unwrap()
                    .last_insert_id();
            common::save(
                &mut tx,
                source.identity(),
                "products",
                id,
                "products",
                pid,
                &"0".repeat(64),
                &uuid::Uuid::new_v4().to_string(),
            )
            .await
            .unwrap();
            sqlx::query("INSERT INTO product_variants(product_id,sku,variant_name,is_default) VALUES (?,?,'Default',TRUE)").bind(pid).bind(format!("p{id}-default")).execute(&mut *tx).await.unwrap();
            product_ids.insert(id, pid);
        }
        let variants: Vec<(u64, u64)> = sqlx::query_as(
            "SELECT ID,post_parent FROM shop_posts WHERE post_type='product_variation'",
        )
        .fetch_all(source.pool())
        .await
        .unwrap();
        for (id, parent) in variants {
            if let Some(pid) = product_ids.get(&parent) {
                let vid=sqlx::query("INSERT INTO product_variants(product_id,sku,variant_name) VALUES (?,?,'Variation')").bind(pid).bind(format!("v{id}")).execute(&mut *tx).await.unwrap().last_insert_id();
                common::save(
                    &mut tx,
                    source.identity(),
                    "product_variations",
                    id,
                    "product_variants",
                    vid,
                    &"0".repeat(64),
                    &uuid::Uuid::new_v4().to_string(),
                )
                .await
                .unwrap();
            }
        }
        tx.commit().await.unwrap();
        // Exercise deleted-user handling using an in-memory historical snapshot, not source edits.
        let mut historical = order_source::load(&source)
            .await
            .unwrap()
            .into_iter()
            .find(|o| o.id == 486)
            .unwrap();
        historical
            .meta
            .insert("_customer_user".into(), Some("1".into()));
        historical.missing_users.insert(1);
        if let Some(note) = historical.notes.first_mut() {
            note.author = 1;
        }
        let mut probe = target.begin().await.unwrap();
        process(
            &mut probe,
            &source,
            &historical,
            true,
            &uuid::Uuid::new_v4().to_string(),
        )
        .await
        .unwrap();
        let linked: Option<u64> = sqlx::query_scalar("SELECT user_id FROM orders")
            .fetch_one(&mut *probe)
            .await
            .unwrap();
        assert_eq!(linked, None);
        let original_uid = source_id(&historical.meta, "_customer_user").unwrap();
        assert_eq!(original_uid, 1);
        assert_eq!(
            user_link(&mut probe, &source, &historical, 1)
                .await
                .unwrap(),
            None
        );
        historical.missing_users.clear();
        assert!(
            user_link(&mut probe, &source, &historical, 1)
                .await
                .unwrap_err()
                .contains("exists but has no users mapping")
        );
        probe.rollback().await.unwrap();
        let preflight = import_orders(&source, &target, false).await.unwrap();
        assert_eq!(preflight.checked, 838);
        assert_eq!(
            sqlx::query_scalar::<_, i64>("SELECT COUNT(*) FROM orders")
                .fetch_one(&target)
                .await
                .unwrap(),
            0
        );
        let written = import_orders(&source, &target, true).await.unwrap();
        assert_eq!(written.inserted, 838);
        let retry = import_orders(&source, &target, true).await.unwrap();
        assert_eq!(retry.existing, 838);
        assert_eq!(
            sqlx::query_scalar::<_, i64>(
                "SELECT COUNT(*) FROM refund_items WHERE item_type='tax_summary'"
            )
            .fetch_one(&target)
            .await
            .unwrap(),
            1
        );
        assert!(
            written
                .order_warnings
                .as_ref()
                .is_some_and(|w| !w.is_empty())
        );
        sqlx::query("UPDATE orders SET total_amount=total_amount+1 WHERE id=(SELECT first_id FROM (SELECT MIN(id) first_id FROM orders) first_order)").execute(&target).await.unwrap();
        let changed = import_orders(&source, &target, false).await.unwrap_err();
        assert!(changed.contains("after scanning all 838 orders"));
        assert!(
            changed.contains("order_target_snapshot") || changed.contains("target aggregate"),
            "{changed}"
        );
        target.close().await;
        source.pool().close().await;
        sqlx::query(&format!("DROP DATABASE `{db}`"))
            .execute(&admin)
            .await
            .unwrap();
        admin.close().await;
    }

    /// Reject unknown statuses, zero dates, and unsupported precision.
    /// Từ chối status lạ, ngày zero và độ chính xác không hỗ trợ.
    #[test]
    fn fail_closed() {
        assert!(status("wc-custom").is_err());
        for source in [
            "wc-auto-draft",
            "auto-draft",
            "wc-checkout-draft",
            "checkout-draft",
            "draft",
        ] {
            assert_eq!(status(source).unwrap(), "draft");
        }
        assert_eq!(status("wc-completed").unwrap(), "completed");
        assert_eq!(status("wc-pending").unwrap(), "pending");
        assert!(date("0000-00-00 00:00:00").is_err());
        assert!(date("2026-12-01 10:15:00").is_ok());
    }
}
