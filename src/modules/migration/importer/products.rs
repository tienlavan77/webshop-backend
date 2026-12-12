//! Atomic WooCommerce core and supplemental product import with read-only preflight and immutable mappings.
//! Import sản phẩm WooCommerce với mapping và giá decimal.

use super::{
    super::{report::MigrationReport, source::WordPressSource},
    common, product_details,
};
use sqlx::{MySqlPool, Row};
use std::collections::{BTreeMap, BTreeSet};

/// Import core products, metadata, body/excerpt and related links in one transaction.
/// Nhập sản phẩm WooCommerce dạng simple vào catalog.
pub async fn import_products(
    source: &WordPressSource,
    target: &MySqlPool,
    confirm: bool,
) -> Result<MigrationReport, String> {
    let run_id = uuid::Uuid::new_v4().to_string();
    let mut snapshot = source.pool().begin().await.map_err(common::db_error)?;
    let table = format!("{}posts", source.prefix());
    let rows=sqlx::query(&format!("SELECT p.ID,p.post_title,p.post_name,p.post_status,p.post_excerpt,p.post_content,COALESCE(l.sku,'') sku,COALESCE(l.min_price,0) price FROM `{table}` p LEFT JOIN `{}wc_product_meta_lookup` l ON l.product_id=p.ID WHERE p.post_type='product' ORDER BY p.ID",source.prefix())).fetch_all(&mut *snapshot).await.map_err(common::db_error)?;
    let report = MigrationReport {
        run_id: run_id.clone(),
        module: "products".into(),
        checked: rows.len() as u64,
        ..Default::default()
    };
    let mut report = report;
    let mut tx = target.begin().await.map_err(common::db_error)?;
    product_details::validate_target(&mut tx).await?;
    // Parse all supplemental input in the same read snapshot before target writes.
    let mut details = Vec::new();
    for row in &rows {
        let sid: u64 = row.try_get("ID").map_err(common::db_error)?;
        details.push(
            product_details::extract(
                &mut snapshot,
                source,
                sid,
                row.try_get("post_excerpt").map_err(common::db_error)?,
                row.try_get("post_content").map_err(common::db_error)?,
            )
            .await
            .map_err(|e| format!("product source ID {sid}: {e}"))?,
        );
    }
    snapshot.rollback().await.map_err(common::db_error)?;
    let mut ids = BTreeMap::new();
    let mut pending = BTreeSet::new();
    let mut codes = BTreeSet::new();
    let mut slugs = BTreeSet::new();
    for row in rows {
        let sid: u64 = row.try_get("ID").map_err(|e| e.to_string())?;
        let name: String = row.try_get("post_title").unwrap_or_default();
        let slug: String = row.try_get("post_name").unwrap_or_default();
        let status: String = row
            .try_get("post_status")
            .unwrap_or_else(|_| "draft".into());
        let sku: String = row.try_get("sku").unwrap_or_default();
        let price: f64 = row.try_get("price").unwrap_or(0.0);
        if name.trim().is_empty() || slug.is_empty() || !price.is_finite() || price < 0.0 {
            return Err(format!("product source ID {sid}: name/slug empty"));
        };
        let hash = common::fingerprint(&(sid, &name, &slug, &status, &sku, price))?;
        if let Some(id) = common::existing(
            &mut tx,
            source.identity(),
            "products",
            sid,
            "products",
            &hash,
        )
        .await?
        {
            let present: bool =
                sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM products WHERE id=?)")
                    .bind(id)
                    .fetch_one(&mut *tx)
                    .await
                    .map_err(common::db_error)?;
            if !present {
                return Err(format!("product source ID {sid}: mapped product missing"));
            }
            ids.insert(sid, id);
            report.existing += 1;
            continue;
        }
        let code = if sku.is_empty() {
            format!("wp-{sid}")
        } else {
            sku
        };
        if name.chars().count() > 255 || slug.chars().count() > 255 || code.chars().count() > 92 {
            return Err(format!(
                "product source ID {sid}: title/slug/code exceeds destination size"
            ));
        }
        if !codes.insert(code.clone()) || !slugs.insert(slug.clone()) {
            return Err(format!(
                "product source ID {sid}: duplicate code/slug in source"
            ));
        }
        let collision: bool = sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM products WHERE product_code=? OR slug=?) OR EXISTS(SELECT 1 FROM product_variants WHERE sku=?)")
            .bind(&code).bind(&slug).bind(format!("{code}-default")).fetch_one(&mut *tx).await.map_err(common::db_error)?;
        if collision {
            return Err(format!(
                "product source ID {sid}: unmapped destination code/slug/SKU collision"
            ));
        }
        if !confirm {
            pending.insert(sid);
            continue;
        }
        let id=sqlx::query("INSERT INTO products (product_code,name,slug,product_type,status,visibility) VALUES (?,?,?,'simple',?, 'visible')").bind(&code).bind(&name).bind(&slug).bind(if status=="publish"{"published"}else{"draft"}).execute(&mut *tx).await.map_err(common::db_error)?.last_insert_id();
        sqlx::query(
            "INSERT INTO product_variants (product_id,sku,variant_name,price,regular_price,currency,is_default) VALUES (?,?,?,?,?,'VND',TRUE)",
        )
        .bind(id)
        .bind(format!("{code}-default"))
        .bind(&name)
        .bind(price)
        .bind(price)
        .execute(&mut *tx)
        .await
        .map_err(common::db_error)?;
        common::save(
            &mut tx,
            source.identity(),
            "products",
            sid,
            "products",
            id,
            &hash,
            &run_id,
        )
        .await?;
        ids.insert(sid, id);
        report.inserted += 1;
    }
    let mut meta_count = 0;
    let mut content_count = 0;
    let mut unresolved = 0;
    for item in &details {
        let (meta, content, dependency) = product_details::reconcile(
            &mut tx,
            source,
            item,
            ids.get(&item.id).copied(),
            &pending,
            confirm,
            &run_id,
        )
        .await
        .map_err(|e| format!("product source ID {}: {e}", item.id))?;
        meta_count += u64::from(meta);
        content_count += u64::from(content);
        unresolved += u64::from(dependency);
    }
    report.products_pending = Some(pending.len() as u64);
    report.product_meta_checked = Some(details.len() as u64);
    report.product_meta_pending = Some(if confirm { 0 } else { meta_count });
    report.product_meta_inserted = Some(if confirm { meta_count } else { 0 });
    report.product_contents_pending = Some(if confirm { 0 } else { content_count });
    report.product_contents_written = Some(if confirm { content_count } else { 0 });
    report.product_dependencies_pending = Some(unresolved);
    if confirm {
        tx.commit().await.map_err(common::db_error)?;
    } else {
        tx.rollback().await.map_err(common::db_error)?;
    }
    Ok(report)
}
