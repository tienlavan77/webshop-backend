//! WooCommerce variation importer using legacy post storage and product mappings.
//! The module owns real variation rows; attribute definitions and selections remain in the attributes importer.
use super::{
    super::{report::MigrationReport, source::WordPressSource},
    common,
};
use rust_decimal::Decimal;
use sqlx::{MySqlPool, Row};
use std::collections::BTreeSet;

/// Normalize WooCommerce numeric price text without accepting non-finite or negative money.
/// Chuẩn hóa giá WooCommerce, từ chối giá không hữu hạn hoặc âm.

fn price(value: &str) -> Result<String, String> {
    let value = value.trim();
    let parsed: Decimal = if value.is_empty() {
        Decimal::ZERO
    } else {
        value.parse().map_err(|_| "invalid price")?
    };
    if parsed.is_sign_negative() || parsed.scale() > 4 || parsed >= Decimal::from(10u64.pow(15)) {
        return Err("invalid price".into());
    }
    Ok(parsed.normalize().to_string())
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

/// Pick a deterministic SKU that cannot overwrite an unrelated target variant.
/// The source SKU is preserved first; a source-scoped fallback is used only for collisions.
async fn destination_sku(
    conn: &mut sqlx::MySqlConnection,
    source_id: u64,
    source_sku: &str,
    used: &mut BTreeSet<String>,
) -> Result<(String, Option<String>), String> {
    let original = sku(source_sku, source_id);
    let fallback = format!("wp-variation-{source_id}");
    let candidates = [
        original.clone(),
        fallback,
        format!("wp-variation-{source_id}-copy"),
    ];
    for (index, candidate) in candidates.iter().enumerate() {
        let occupied: bool =
            sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM product_variants WHERE sku=?)")
                .bind(candidate)
                .fetch_one(&mut *conn)
                .await
                .map_err(common::db_error)?;
        if !occupied && used.insert(candidate.clone()) {
            return Ok((candidate.clone(), (index == 0).then(|| candidate.clone())));
        }
        used.remove(candidate);
    }
    Err(format!(
        "variation source ID {source_id}: source SKU and deterministic fallback both collide"
    ))
}

/// Validate every source variation before the products transaction can write.
/// Checks parent ownership and money fields without creating mappings or target rows.
pub async fn validate_source_variations(source: &WordPressSource) -> Result<Vec<String>, String> {
    let posts = format!("{}posts", source.prefix());
    let meta = format!("{}postmeta", source.prefix());
    let rows = sqlx::query(&format!(
        "SELECT p.ID,p.post_parent,
            EXISTS(SELECT 1 FROM `{posts}` parent WHERE parent.ID=p.post_parent AND parent.post_type='product') AS parent_exists,
            COALESCE((SELECT m.meta_value FROM `{meta}` m WHERE m.post_id=p.ID AND m.meta_key='_price' ORDER BY m.meta_id LIMIT 1),'') AS price,
            COALESCE((SELECT m.meta_value FROM `{meta}` m WHERE m.post_id=p.ID AND m.meta_key='_regular_price' ORDER BY m.meta_id LIMIT 1),'') AS regular_price,
            COALESCE((SELECT m.meta_value FROM `{meta}` m WHERE m.post_id=p.ID AND m.meta_key='_sale_price' ORDER BY m.meta_id LIMIT 1),'') AS sale_price
         FROM `{posts}` p WHERE p.post_type='product_variation' ORDER BY p.ID",
        posts = posts,
        meta = meta
    ))
    .fetch_all(source.pool())
    .await
    .map_err(common::db_error)?;
    let mut issues = Vec::new();
    for row in rows {
        let sid: u64 = row.try_get("ID").map_err(common::db_error)?;
        if !row.try_get::<bool, _>("parent_exists").unwrap_or(false) {
            issues.push(format!(
                "variation source ID {sid}: missing or invalid parent product"
            ));
            continue;
        }
        for key in ["price", "regular_price", "sale_price"] {
            let raw = row.try_get::<String, _>(key).unwrap_or_default();
            if key == "price" || !raw.trim().is_empty() {
                if let Err(error) = price(&raw) {
                    issues.push(format!("variation source ID {sid}: {error}"));
                    break;
                }
            }
        }
    }
    Ok(issues)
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
    let mut issues = Vec::new();
    for row in &rows {
        let sid: u64 = row.try_get("ID").map_err(|e| e.to_string())?;
        let parent: u64 = row.try_get("post_parent").map_err(|e| e.to_string())?;
        if !row.try_get::<bool, _>("parent_exists").unwrap_or(false) {
            continue;
        }
        if parent == 0 {
            issues.push(format!("variation source ID {sid}: missing parent product"));
            continue;
        }
        if let Err(e) = price(&row.try_get::<String, _>("price").unwrap_or_default()) {
            issues.push(format!("variation source ID {sid}: {e}"));
            continue;
        }
        for key in ["regular_price", "sale_price"] {
            let raw = row.try_get::<String, _>(key).unwrap_or_default();
            if !raw.trim().is_empty() {
                if let Err(e) = price(&raw) {
                    issues.push(format!("variation source ID {sid}: {e}"));
                    break;
                }
            }
        }
    }
    let report = MigrationReport {
        run_id: run_id.clone(),
        module: "variants".into(),
        checked: rows.len() as u64,
        variants_generated_skus: Some(generated_skus.saturating_sub(orphaned)),
        variants_orphaned: Some(orphaned),
        errors: issues.len() as u64,
        product_warnings: Some(issues),
        ..Default::default()
    };
    if !confirm {
        return Ok(report);
    }
    let mut report = report;
    let mut tx = target.begin().await.map_err(common::db_error)?;
    let mut used_skus = BTreeSet::new();
    for row in rows {
        let sid: u64 = row.try_get("ID").map_err(|e| e.to_string())?;
        if !row.try_get::<bool, _>("parent_exists").unwrap_or(false) {
            report.skipped += 1;
            continue;
        }
        let parent: u64 = row.try_get("post_parent").map_err(|e| e.to_string())?;
        let product =
            match common::resolve(&mut tx, source.identity(), "products", parent, "products").await
            {
                Ok(id) => id,
                Err(error) => {
                    report.errors += 1;
                    report
                        .product_warnings
                        .get_or_insert_with(Vec::new)
                        .push(format!("variation source ID {sid}: {error}"));
                    continue;
                }
            };
        let source_sku = sku(&row.try_get::<String, _>("sku").unwrap_or_default(), sid);
        let current_price = match price(&row.try_get::<String, _>("price").unwrap_or_default()) {
            Ok(value) => value,
            Err(error) => {
                report.errors += 1;
                report
                    .product_warnings
                    .get_or_insert_with(Vec::new)
                    .push(format!("variation source ID {sid}: {error}"));
                continue;
            }
        };
        let regular_raw = row
            .try_get::<String, _>("regular_price")
            .unwrap_or_default();
        let sale_raw = row.try_get::<String, _>("sale_price").unwrap_or_default();
        let regular_price = if regular_raw.trim().is_empty() {
            None
        } else {
            match price(&regular_raw) {
                Ok(value) => Some(value),
                Err(error) => {
                    report.errors += 1;
                    report
                        .product_warnings
                        .get_or_insert_with(Vec::new)
                        .push(format!("variation source ID {sid}: {error}"));
                    continue;
                }
            }
        };
        let sale_price = if sale_raw.trim().is_empty() {
            None
        } else {
            match price(&sale_raw) {
                Ok(value) => Some(value),
                Err(error) => {
                    report.errors += 1;
                    report
                        .product_warnings
                        .get_or_insert_with(Vec::new)
                        .push(format!("variation source ID {sid}: {error}"));
                    continue;
                }
            }
        };
        let name: String = row.try_get::<String, _>("post_title").unwrap_or_default();
        let name = if name.trim().is_empty() {
            format!("Variant {sid}")
        } else {
            name
        };
        let hash = common::fingerprint(&(sid, parent, &source_sku, &current_price))?;
        let mapped: Option<(u64, String, String)> = sqlx::query_as(
            "SELECT target_entity_id,target_entity_type,source_fingerprint FROM migration_entity_maps WHERE source_system=? AND source_entity_type='product_variations' AND source_entity_id=? FOR UPDATE",
        )
        .bind(source.identity())
        .bind(sid.to_string())
        .fetch_optional(&mut *tx)
        .await
        .map_err(common::db_error)?;
        if let Some((mapped_id, target_type, old_hash)) = mapped {
            if target_type != "product_variants" {
                return Err(format!(
                    "variation source ID {sid}: mapping target type conflict"
                ));
            }
            let target_parent: Option<u64> =
                sqlx::query_scalar("SELECT product_id FROM product_variants WHERE id=?")
                    .bind(mapped_id)
                    .fetch_optional(&mut *tx)
                    .await
                    .map_err(common::db_error)?;
            match target_parent {
                Some(owner) if owner == product => {
                    if old_hash != hash {
                        report.product_warnings.get_or_insert_with(Vec::new).push(format!(
                            "variation source ID {sid}: legacy fingerprint accepted; target owner verified"
                        ));
                    }
                    report.existing += 1;
                    continue;
                }
                Some(_) => {
                    return Err(format!(
                        "variation source ID {sid}: mapped target belongs to another product"
                    ));
                }
                None => {
                    return Err(format!(
                        "variation source ID {sid}: mapped target variant is missing"
                    ));
                }
            }
        }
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
        let (sku, _) = match destination_sku(&mut tx, sid, &source_sku, &mut used_skus).await {
            Ok(value) => value,
            Err(error) => {
                report.errors += 1;
                report
                    .product_warnings
                    .get_or_insert_with(Vec::new)
                    .push(error);
                continue;
            }
        };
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
