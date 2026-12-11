//! WooCommerce variation and attribute importer using legacy post storage.
//! Import variation và attribute WooCommerce từ legacy post storage.
use super::{
    super::{report::MigrationReport, source::WordPressSource},
    common,
};
use sqlx::{MySqlPool, Row};

/// Normalize WooCommerce numeric price text without accepting non-finite or negative money.
/// Chuẩn hóa giá WooCommerce, từ chối giá không hữu hạn hoặc âm.

fn price(value: &str) -> Result<f64, String> {
    let value = value.trim();
    let parsed: f64 = if value.is_empty() {
        0.0
    } else {
        value.parse().map_err(|_| "invalid price")?
    };
    if !parsed.is_finite() || parsed < 0.0 {
        return Err("invalid price".into());
    }
    Ok(parsed)
}

/// Create a deterministic SKU for legacy variations that never had one.
/// Tạo SKU ổn định cho variation cũ chưa từng có SKU.
fn sku(value: &str, source_id: u64) -> String {
    let value = value.trim();
    if value.is_empty() {
        format!("wp-variation-{source_id}")
    } else {
        value.to_owned()
    }
}

/// Import product variations and map each parent product through the registry.
/// Nhập variation và map product cha qua registry.
pub async fn import_variants(
    source: &WordPressSource,
    target: &MySqlPool,
    confirm: bool,
) -> Result<MigrationReport, String> {
    let run_id = uuid::Uuid::new_v4().to_string();
    let posts = format!("{}posts", source.prefix());
    let meta = format!("{}postmeta", source.prefix());
    let rows = sqlx::query(&format!(
        "SELECT p.ID,p.post_parent,p.post_title,
            EXISTS(SELECT 1 FROM `{posts}` parent WHERE parent.ID=p.post_parent AND parent.post_type='product') AS parent_exists,
            COALESCE((SELECT m.meta_value FROM `{meta}` m WHERE m.post_id=p.ID AND m.meta_key='_sku' ORDER BY m.meta_id LIMIT 1),'') AS sku,
            COALESCE((SELECT m.meta_value FROM `{meta}` m WHERE m.post_id=p.ID AND m.meta_key='_price' ORDER BY m.meta_id LIMIT 1),'0') AS price,
            COALESCE((SELECT m.meta_value FROM `{meta}` m WHERE m.post_id=p.ID AND m.meta_key='_regular_price' ORDER BY m.meta_id LIMIT 1),'') AS regular_price,
            COALESCE((SELECT m.meta_value FROM `{meta}` m WHERE m.post_id=p.ID AND m.meta_key='_sale_price' ORDER BY m.meta_id LIMIT 1),'') AS sale_price
         FROM `{posts}` p WHERE p.post_type='product_variation' ORDER BY p.ID",
        posts = posts, meta = meta
    )).fetch_all(source.pool()).await.map_err(common::db_error)?;
    let orphaned = rows
        .iter()
        .filter(|row| !row.try_get::<bool, _>("parent_exists").unwrap_or(false))
        .count() as u64;
    let generated_skus = rows
        .iter()
        .filter(|row| {
            row.try_get::<String, _>("sku")
                .unwrap_or_default()
                .trim()
                .is_empty()
        })
        .count() as u64;
    for row in &rows {
        let sid: u64 = row.try_get("ID").map_err(|e| e.to_string())?;
        let parent: u64 = row.try_get("post_parent").map_err(|e| e.to_string())?;
        if !row.try_get::<bool, _>("parent_exists").unwrap_or(false) {
            continue;
        }
        if parent == 0 {
            return Err(format!("variation source ID {sid}: missing parent product"));
        }
        price(&row.try_get::<String, _>("price").unwrap_or_default())
            .map_err(|e| format!("variation source ID {sid}: {e}"))?;
        for key in ["regular_price", "sale_price"] {
            let raw = row.try_get::<String, _>(key).unwrap_or_default();
            if !raw.trim().is_empty() {
                price(&raw).map_err(|e| format!("variation source ID {sid}: {e}"))?;
            }
        }
    }
    let report = MigrationReport {
        run_id: run_id.clone(),
        module: "variants".into(),
        checked: rows.len() as u64,
        variants_generated_skus: Some(generated_skus.saturating_sub(orphaned)),
        variants_orphaned: Some(orphaned),
        ..Default::default()
    };
    if !confirm {
        return Ok(report);
    }
    let mut report = report;
    let mut tx = target.begin().await.map_err(common::db_error)?;
    for row in rows {
        let sid: u64 = row.try_get("ID").map_err(|e| e.to_string())?;
        if !row.try_get::<bool, _>("parent_exists").unwrap_or(false) {
            report.skipped += 1;
            continue;
        }
        let parent: u64 = row.try_get("post_parent").map_err(|e| e.to_string())?;
        let product =
            common::resolve(&mut tx, source.identity(), "products", parent, "products").await?;
        let sku = sku(&row.try_get::<String, _>("sku").unwrap_or_default(), sid);
        let current_price = price(&row.try_get::<String, _>("price").unwrap_or_default())
            .map_err(|e| format!("variation source ID {sid}: {e}"))?;
        let regular_raw = row
            .try_get::<String, _>("regular_price")
            .unwrap_or_default();
        let sale_raw = row.try_get::<String, _>("sale_price").unwrap_or_default();
        let regular_price = if regular_raw.trim().is_empty() {
            None
        } else {
            Some(price(&regular_raw).map_err(|e| format!("variation source ID {sid}: {e}"))?)
        };
        let sale_price = if sale_raw.trim().is_empty() {
            None
        } else {
            Some(price(&sale_raw).map_err(|e| format!("variation source ID {sid}: {e}"))?)
        };
        let name: String = row.try_get("post_title").unwrap_or_default();
        let hash = common::fingerprint(&(sid, parent, &sku, current_price))?;
        if common::existing(
            &mut tx,
            source.identity(),
            "product_variations",
            sid,
            "product_variants",
            &hash,
        )
        .await?
        .is_some()
        {
            report.existing += 1;
            continue;
        }
        let id = sqlx::query(
            "INSERT INTO product_variants (product_id,sku,variant_name,price,regular_price,sale_price,currency,is_default) VALUES (?,?,?,?,?,?, 'VND',FALSE)",
        )
        .bind(product)
        .bind(&sku)
        .bind(&name)
        .bind(current_price)
        .bind(regular_price)
        .bind(sale_price)
        .execute(&mut *tx)
        .await
        .map_err(common::db_error)?
        .last_insert_id();
        common::save(
            &mut tx,
            source.identity(),
            "product_variations",
            sid,
            "product_variants",
            id,
            &hash,
            &run_id,
        )
        .await?;
        report.inserted += 1;
    }
    tx.commit().await.map_err(common::db_error)?;
    Ok(report)
}
