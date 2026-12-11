//! Read-only consistent legacy WooCommerce order snapshots.
//! Đọc snapshot đơn hàng legacy WooCommerce nhất quán và chỉ đọc.
use super::{super::source::WordPressSource, common};
use serde::Serialize;
use sqlx::{Acquire, MySqlConnection, Row};
use std::collections::{BTreeMap, BTreeSet};

pub type Meta = BTreeMap<String, Option<String>>;

/// Raw item snapshot, including metadata for deterministic fingerprints.
/// Snapshot dòng nguồn và metadata để fingerprint ổn định.
#[derive(Debug, Serialize)]
pub struct Item {
    pub id: u64,
    pub kind: String,
    pub name: String,
    pub meta: Meta,
}

/// Raw note snapshot; timestamps remain explicit UTC text.
/// Snapshot ghi chú, giữ timestamp UTC rõ ràng.
#[derive(Debug, Serialize)]
pub struct Note {
    pub id: u64,
    pub author: u64,
    pub name: String,
    pub body: String,
    pub date: String,
    pub customer_visible: bool,
}

/// Complete legacy order/refund snapshot.
/// Snapshot đầy đủ order/refund legacy.
#[derive(Debug, Serialize)]
pub struct Order {
    pub id: u64,
    pub parent: u64,
    pub status: String,
    pub note: String,
    pub date: String,
    pub modified: String,
    pub meta: Meta,
    pub items: Vec<Item>,
    pub notes: Vec<Note>,
    pub refunds: Vec<Order>,
    #[serde(skip)]
    pub missing_users: BTreeSet<u64>,
}

/// Return metadata text without inventing defaults.
/// Lấy chuỗi metadata và không tạo giá trị mặc định giả.
pub fn get<'a>(meta: &'a Meta, key: &str) -> Option<&'a str> {
    meta.get(key)
        .and_then(|v| v.as_deref())
        .filter(|v| !v.is_empty())
}

/// Read metadata and reject conflicting duplicate keys.
/// Đọc metadata và từ chối key lặp có giá trị xung đột.
async fn metadata(conn: &mut MySqlConnection, sql: &str, id: u64) -> Result<Meta, String> {
    let rows = sqlx::query(sql)
        .bind(id)
        .fetch_all(conn)
        .await
        .map_err(common::db_error)?;
    if rows.len() > 10_000 {
        return Err(format!("source ID {id}: metadata limit exceeded"));
    }
    let mut result = Meta::new();
    for row in rows {
        let key: Option<String> = row.try_get("meta_key").map_err(common::db_error)?;
        let Some(key) = key else {
            return Err(format!("source ID {id}: NULL metadata key"));
        };
        let value: Option<String> = row.try_get("meta_value").map_err(common::db_error)?;
        if let Some(old) = result.insert(key.clone(), value.clone()) {
            if old != value {
                return Err(format!("source ID {id}: conflicting metadata key {key}"));
            }
        }
    }
    Ok(result)
}

/// Load bounded order snapshots in one repeatable-read source transaction.
/// Đọc snapshot giới hạn trong một transaction repeatable-read nguồn.
pub async fn load(source: &WordPressSource) -> Result<Vec<Order>, String> {
    for table in [
        "posts",
        "users",
        "postmeta",
        "woocommerce_order_items",
        "woocommerce_order_itemmeta",
        "comments",
        "commentmeta",
    ] {
        if !source.table_exists(table).await.map_err(common::db_error)? {
            return Err(format!("required source table missing: {table}"));
        }
    }
    // Refuse ambiguous storage rather than import stale legacy backups.
    if source
        .table_exists("wc_orders")
        .await
        .map_err(common::db_error)?
    {
        return Err(
            "HPOS detected: authoritative storage requires review; legacy import refused".into(),
        );
    }
    let mut connection = source.pool().acquire().await.map_err(common::db_error)?;
    sqlx::query("SET SESSION TRANSACTION ISOLATION LEVEL REPEATABLE READ")
        .execute(&mut *connection)
        .await
        .map_err(common::db_error)?;
    let mut tx = connection.begin().await.map_err(common::db_error)?;
    let prefix = source.prefix();
    let sql = format!(
        "SELECT ID,post_parent,post_status,post_excerpt,CAST(post_date_gmt AS CHAR) date,CAST(post_modified_gmt AS CHAR) modified,post_type FROM \x60{prefix}posts\x60 WHERE post_type IN ('shop_order','shop_order_refund') ORDER BY ID LIMIT 10001"
    );
    let rows = sqlx::query(&sql)
        .fetch_all(&mut *tx)
        .await
        .map_err(common::db_error)?;
    if rows.len() > 10_000 {
        return Err(
            "order snapshot limit 10000 exceeded; partition source before importing".into(),
        );
    }
    let mut orders = Vec::new();
    let mut refunds = Vec::new();
    for row in rows {
        let id: u64 = row.try_get("ID").map_err(common::db_error)?;
        let meta=metadata(&mut tx,&format!("SELECT meta_key,meta_value FROM \x60{prefix}postmeta\x60 WHERE post_id=? ORDER BY meta_id"),id).await?;
        let items=sqlx::query(&format!("SELECT order_item_id,order_item_type,order_item_name FROM \x60{prefix}woocommerce_order_items\x60 WHERE order_id=? ORDER BY order_item_id LIMIT 10001")).bind(id).fetch_all(&mut *tx).await.map_err(common::db_error)?;
        if items.len() > 10_000 {
            return Err(format!("order {id}: item limit exceeded"));
        }
        let mut parsed = Vec::new();
        for item in items {
            let item_id: u64 = item.try_get("order_item_id").map_err(common::db_error)?;
            parsed.push(Item{id:item_id,kind:item.try_get("order_item_type").map_err(common::db_error)?,name:item.try_get("order_item_name").map_err(common::db_error)?,meta:metadata(&mut tx,&format!("SELECT meta_key,meta_value FROM \x60{prefix}woocommerce_order_itemmeta\x60 WHERE order_item_id=? ORDER BY meta_id"),item_id).await?});
        }
        let rows=sqlx::query(&format!("SELECT comment_ID,user_id,comment_author,comment_content,CAST(comment_date_gmt AS CHAR) date FROM \x60{prefix}comments\x60 WHERE comment_post_ID=? AND comment_type='order_note' ORDER BY comment_ID LIMIT 10001")).bind(id).fetch_all(&mut *tx).await.map_err(common::db_error)?;
        if rows.len() > 10_000 {
            return Err(format!("order {id}: note limit exceeded"));
        }
        let mut notes = Vec::new();
        for note in rows {
            let note_id = note.try_get("comment_ID").map_err(common::db_error)?;
            let meta=metadata(&mut tx,&format!("SELECT meta_key,meta_value FROM \x60{prefix}commentmeta\x60 WHERE comment_id=? ORDER BY meta_id"),note_id).await?;
            let visible = match get(&meta, "is_customer_note") {
                Some("1") => true,
                Some("0") | None => false,
                _ => return Err(format!("note {note_id}: invalid visibility")),
            };
            notes.push(Note {
                id: note_id,
                author: note.try_get("user_id").map_err(common::db_error)?,
                name: note.try_get("comment_author").map_err(common::db_error)?,
                body: note.try_get("comment_content").map_err(common::db_error)?,
                date: note.try_get("date").map_err(common::db_error)?,
                customer_visible: visible,
            });
        }
        let order = Order {
            id,
            parent: row.try_get("post_parent").map_err(common::db_error)?,
            status: row.try_get("post_status").map_err(common::db_error)?,
            note: row.try_get("post_excerpt").map_err(common::db_error)?,
            date: row.try_get("date").map_err(common::db_error)?,
            modified: row.try_get("modified").map_err(common::db_error)?,
            meta,
            items: parsed,
            notes,
            refunds: vec![],
            missing_users: BTreeSet::new(),
        };
        if row
            .try_get::<String, _>("post_type")
            .map_err(common::db_error)?
            == "shop_order_refund"
        {
            refunds.push(order)
        } else {
            orders.push(order)
        }
    }
    let users: Vec<(u64,)> = sqlx::query_as(&format!("SELECT ID FROM `{prefix}users`"))
        .fetch_all(&mut *tx)
        .await
        .map_err(common::db_error)?;
    let users = users.into_iter().map(|r| r.0).collect::<BTreeSet<_>>();
    for order in orders.iter_mut().chain(refunds.iter_mut()) {
        let mut references = order
            .notes
            .iter()
            .map(|n| n.author)
            .collect::<BTreeSet<_>>();
        for key in ["_customer_user", "_refunded_by"] {
            let id = get(&order.meta, key)
                .unwrap_or("0")
                .parse::<u64>()
                .map_err(|_| format!("order {}: invalid user identifier {key}", order.id))?;
            references.insert(id);
        }
        order.missing_users = references
            .into_iter()
            .filter(|id| *id != 0 && !users.contains(id))
            .collect();
    }
    for refund in refunds {
        let parent = orders
            .iter_mut()
            .find(|o| o.id == refund.parent)
            .ok_or_else(|| {
                format!(
                    "refund {}: missing parent order {}",
                    refund.id, refund.parent
                )
            })?;
        parent.refunds.push(refund);
    }
    tx.rollback().await.map_err(common::db_error)?;
    Ok(orders)
}
