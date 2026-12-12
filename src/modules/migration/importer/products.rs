//! Atomic WooCommerce core and supplemental product import with read-only preflight and immutable mappings.
//! Import sản phẩm WooCommerce với mapping và giá decimal.

use super::{
    super::{report::MigrationReport, source::WordPressSource},
    common, product_details,
};
use sqlx::{MySqlPool, Row};
use std::collections::{BTreeMap, BTreeSet};

/// Derive stable destination labels for empty WordPress fields without modifying the source.
/// Existing nonempty values are preserved and never truncated or silently renamed on collision.
fn destination_labels(id: u64, name: &str, slug: &str) -> Result<(String, String), String> {
    if name.chars().count() > 255 || slug.chars().count() > 255 {
        return Err(format!(
            "product source ID {id}: title/slug exceeds destination size; refusing truncation"
        ));
    }
    Ok((
        if name.trim().is_empty() {
            format!("WordPress product {id}")
        } else {
            name.to_owned()
        },
        if slug.trim().is_empty() {
            format!("wp-product-{id}")
        } else {
            slug.to_owned()
        },
    ))
}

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
    let mut warnings = Vec::new();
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
        let source_name: String = row.try_get("post_title").map_err(common::db_error)?;
        let source_slug: String = row.try_get("post_name").map_err(common::db_error)?;
        let status: String = row
            .try_get("post_status")
            .unwrap_or_else(|_| "draft".into());
        let sku: String = row.try_get("sku").unwrap_or_default();
        let price: f64 = row.try_get("price").unwrap_or(0.0);
        if !price.is_finite() || price < 0.0 {
            return Err(format!("product source ID {sid}: invalid price"));
        };
        // Fingerprint original fields to preserve existing mappings across this compatibility fix.
        let hash = common::fingerprint(&(sid, &source_name, &source_slug, &status, &sku, price))?;
        let (name, slug) = destination_labels(sid, &source_name, &source_slug)?;
        if source_name != name {
            warnings.push(format!("product source ID {sid}: empty title; deterministic destination name used; source unchanged"));
        }
        if source_slug != slug {
            warnings.push(format!("product source ID {sid}: empty slug; destination slug wp-product-{sid} used; source unchanged"));
        }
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
    report.product_warnings = Some(warnings);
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

#[cfg(test)]
mod tests {
    use super::*;

    /// Empty drafts receive repeatable labels while valid source titles remain byte-for-byte intact.
    #[test]
    fn empty_labels_are_stable_and_nonempty_values_are_preserved() {
        assert_eq!(
            destination_labels(2154, "", "").unwrap(),
            ("WordPress product 2154".into(), "wp-product-2154".into())
        );
        assert_eq!(
            destination_labels(2154, "Sản phẩm", " \t").unwrap(),
            ("Sản phẩm".into(), "wp-product-2154".into())
        );
        assert_eq!(
            destination_labels(2, " Original title ", "original-slug").unwrap(),
            (" Original title ".into(), "original-slug".into())
        );
        assert_ne!(
            destination_labels(1, "", "").unwrap(),
            destination_labels(2, "", "").unwrap()
        );
    }

    /// Oversized labels must fail rather than silently discard source data, including Unicode.
    #[test]
    fn labels_reject_truncation() {
        assert!(destination_labels(1, &"ấ".repeat(256), "slug").is_err());
        assert!(destination_labels(1, "title", &"x".repeat(256)).is_err());
        assert!(destination_labels(1, &"ấ".repeat(255), "slug").is_ok());
    }
}
