//! Atomic WooCommerce product and supplemental-data import with immutable mappings.
//! The importer owns products and their supplemental rows; attribute definitions and selections stay in the attributes module.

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

/// Choose deterministic collision-safe product identities without overwriting another owner.
/// Preserve the source value first, then namespace a copy by the immutable WordPress ID.
async fn destination_identity(
    conn: &mut sqlx::MySqlConnection,
    source_id: u64,
    code: &str,
    slug: &str,
    used_codes: &mut BTreeSet<String>,
    used_slugs: &mut BTreeSet<String>,
) -> Result<(String, String, String, Vec<String>), String> {
    let mut warnings = Vec::new();
    let mut code_candidate = code.to_owned();
    let mut slug_candidate = slug.to_owned();
    let mut variant_candidate = format!("{code_candidate}-default");
    for attempt in 0..2 {
        let duplicate_in_batch = !used_codes.insert(code_candidate.clone())
            || !used_slugs.insert(slug_candidate.clone());
        let duplicate_target: bool = sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM products WHERE product_code=? OR slug=?) OR EXISTS(SELECT 1 FROM product_variants WHERE sku=?)")
            .bind(&code_candidate).bind(&slug_candidate).bind(&variant_candidate)
            .fetch_one(&mut *conn).await.map_err(common::db_error)?;
        if !duplicate_in_batch && !duplicate_target {
            return Ok((code_candidate, slug_candidate, variant_candidate, warnings));
        }
        // Remove the provisional in-memory claims before trying the namespaced copy.
        used_codes.remove(&code_candidate);
        used_slugs.remove(&slug_candidate);
        if attempt == 0 {
            code_candidate = format!("wp-product-{source_id}");
            slug_candidate = format!("wp-product-{source_id}");
            variant_candidate = format!("wp-product-{source_id}-default");
            warnings.push(format!("product source ID {source_id}: destination identity collision; namespaced copy created with code={code_candidate}, slug={slug_candidate}, sku={variant_candidate}"));
        }
    }
    Err(format!(
        "product source ID {source_id}: deterministic copy identity also collides; manual mapping required"
    ))
}

/// Reconcile the single default variant owned by a simple product.
/// The variant has its own source mapping so reruns never confuse it with a real variation.
async fn reconcile_default_variant(
    conn: &mut sqlx::MySqlConnection,
    source: &WordPressSource,
    product_source_id: u64,
    product_id: u64,
    sku: &str,
    name: &str,
    price: f64,
    confirm: bool,
    run_id: &str,
) -> Result<bool, String> {
    let hash = common::fingerprint(&(product_source_id, sku, price))?;
    if common::existing(
        conn,
        source.identity(),
        "product_default_variant",
        product_source_id,
        "product_variants",
        &hash,
    )
    .await?
    .is_some()
    {
        return Ok(false);
    }
    let existing: Option<u64> = sqlx::query_scalar(
        "SELECT id FROM product_variants WHERE product_id=? AND is_default=TRUE FOR UPDATE",
    )
    .bind(product_id)
    .fetch_optional(&mut *conn)
    .await
    .map_err(common::db_error)?;
    let variant_id = if let Some(id) = existing {
        id
    } else if confirm {
        sqlx::query("INSERT INTO product_variants (product_id,sku,variant_name,price,regular_price,currency,is_default) VALUES (?,?,?,?,?,'VND',TRUE)")
            .bind(product_id)
            .bind(sku)
            .bind(name)
            .bind(price)
            .bind(price)
            .execute(&mut *conn)
            .await
            .map_err(common::db_error)?
            .last_insert_id()
    } else {
        return Ok(false);
    };
    if confirm {
        common::save(
            conn,
            source.identity(),
            "product_default_variant",
            product_source_id,
            "product_variants",
            variant_id,
            &hash,
            run_id,
        )
        .await?;
    }
    Ok(existing.is_none())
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
    let rows=sqlx::query(&format!("SELECT p.ID,p.post_title,p.post_name,p.post_status,p.post_excerpt,p.post_content,COALESCE(l.sku,'') sku,COALESCE(l.min_price,0) price, EXISTS(SELECT 1 FROM `{table}` v WHERE v.post_parent=p.ID AND v.post_type='product_variation') AS has_variations FROM `{table}` p LEFT JOIN `{}wc_product_meta_lookup` l ON l.product_id=p.ID WHERE p.post_type='product' ORDER BY p.ID",source.prefix())).fetch_all(&mut *snapshot).await.map_err(common::db_error)?;
    let report = MigrationReport {
        run_id: run_id.clone(),
        module: "products".into(),
        checked: rows.len() as u64,
        ..Default::default()
    };
    let mut report = report;
    let mut warnings = super::variants::validate_source_variations(source).await?;
    let variant_plan = super::variants::import_variants(source, target, false).await?;
    report.variants_generated_skus = variant_plan.variants_generated_skus;
    report.variants_orphaned = variant_plan.variants_orphaned;
    report.errors += variant_plan.errors;
    if let Some(variant_warnings) = variant_plan.product_warnings {
        warnings.extend(variant_warnings);
    }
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
    let mut planned_defaults = 0_u64;
    let mut inserted_defaults = 0_u64;
    let mut product_inserted = 0_u64;
    let mut product_existing = 0_u64;
    for row in rows {
        let sid: u64 = row.try_get("ID").map_err(|e| e.to_string())?;
        let source_name: String = row.try_get("post_title").map_err(common::db_error)?;
        let source_slug: String = row.try_get("post_name").map_err(common::db_error)?;
        let status: String = row
            .try_get("post_status")
            .unwrap_or_else(|_| "draft".into());
        let sku: String = row.try_get("sku").unwrap_or_default();
        let price: f64 = row.try_get("price").unwrap_or(0.0);
        let price = if price.is_finite() && price >= 0.0 {
            price
        } else {
            warnings.push(format!(
                "product source ID {sid}: invalid/missing price; default 0 used; source unchanged"
            ));
            0.0
        };
        // Fingerprint original fields to preserve existing mappings across this compatibility fix.
        let hash = common::fingerprint(&(sid, &source_name, &source_slug, &status, &sku, price))?;
        let (name, slug) = match destination_labels(sid, &source_name, &source_slug) {
            Ok(labels) => labels,
            Err(_) => {
                warnings.push(format!("product source ID {sid}: title/slug exceeds destination size; default labels used; source unchanged"));
                (
                    format!("WordPress product {sid}"),
                    format!("wp-product-{sid}"),
                )
            }
        };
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
            let has_variations: bool = row.try_get("has_variations").unwrap_or(false);
            if !has_variations {
                let default_sku = if sku.trim().is_empty() {
                    format!("wp-{sid}-default")
                } else {
                    format!("{sku}-default")
                };
                let _ = reconcile_default_variant(
                    &mut tx,
                    source,
                    sid,
                    id,
                    &default_sku,
                    &source_name,
                    price,
                    confirm,
                    &run_id,
                )
                .await?;
            }
            ids.insert(sid, id);
            report.existing += 1;
            product_existing += 1;
            continue;
        }
        let code = if sku.is_empty() {
            warnings.push(format!(
                "product source ID {sid}: missing SKU; default wp-{sid} used; source unchanged"
            ));
            format!("wp-{sid}")
        } else {
            sku
        };
        let code = if code.chars().count() > 100 {
            warnings.push(format!("product source ID {sid}: SKU exceeds destination size; default wp-{sid} used; source unchanged"));
            format!("wp-{sid}")
        } else {
            code
        };
        let (code, slug, default_sku, identity_warnings) =
            match destination_identity(&mut tx, sid, &code, &slug, &mut codes, &mut slugs).await {
                Ok(identity) => identity,
                Err(error) => {
                    warnings.push(format!(
                        "{error}; row deferred without stopping products batch"
                    ));
                    pending.insert(sid);
                    continue;
                }
            };
        if code.chars().count() > 100
            || slug.chars().count() > 255
            || default_sku.chars().count() > 100
        {
            warnings.push(format!("product source ID {sid}: collision-safe identity exceeds destination size; row deferred"));
            pending.insert(sid);
            continue;
        }
        warnings.extend(identity_warnings);
        let has_variations: bool = row.try_get("has_variations").unwrap_or(false);
        if !has_variations {
            planned_defaults += 1;
        }
        if !confirm {
            continue;
        }
        let id=sqlx::query("INSERT INTO products (product_code,name,slug,product_type,status,visibility) VALUES (?,?,?, ?,?, 'visible')").bind(&code).bind(&name).bind(&slug).bind(if has_variations {"variable"} else {"simple"}).bind(if status=="publish"{"published"}else{"draft"}).execute(&mut *tx).await.map_err(common::db_error)?.last_insert_id();
        if !has_variations {
            sqlx::query("INSERT INTO product_variants (product_id,sku,variant_name,price,regular_price,currency,is_default) VALUES (?,?,?,?,?,'VND',TRUE)")
                .bind(id).bind(&default_sku).bind(&name).bind(price).bind(price).execute(&mut *tx).await.map_err(common::db_error)?;
            inserted_defaults += 1;
            let default_id: u64 = sqlx::query_scalar(
                "SELECT id FROM product_variants WHERE product_id=? AND is_default=TRUE",
            )
            .bind(id)
            .fetch_one(&mut *tx)
            .await
            .map_err(common::db_error)?;
            let default_hash = common::fingerprint(&(sid, &default_sku, price))?;
            common::save(
                &mut tx,
                source.identity(),
                "product_default_variant",
                sid,
                "product_variants",
                default_id,
                &default_hash,
                &run_id,
            )
            .await?;
        }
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
        product_inserted += 1;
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
    // Real variations are imported after product mappings exist; simple products already have one default variant.
    let mut variant_inserted = 0_u64;
    let mut variant_existing = 0_u64;
    if confirm {
        let variants = super::variants::import_variants(source, target, true).await?;
        variant_inserted = variants.inserted;
        variant_existing = variants.existing;
        report.inserted += variants.inserted;
        report.existing += variants.existing;
        report.skipped += variants.skipped;
        report.variants_generated_skus = variants.variants_generated_skus;
        report.variants_orphaned = variants.variants_orphaned;
        report.errors += variants.errors;
        if let Some(variant_warnings) = variants.product_warnings {
            warnings.extend(variant_warnings);
        }
    }
    report.product_warnings = Some(warnings);
    let detail = super::product_phase::ProductReport {
        // Preflight's products_pending counts planned rows, not failures. Only
        // deferred records or unresolved dependencies make the phase incomplete.
        complete: report.errors == 0
            && report.product_dependencies_pending.unwrap_or(0) == 0
            && report.variants_orphaned.unwrap_or(0) == 0,
        data_complete: report.errors == 0
            && report.product_dependencies_pending.unwrap_or(0) == 0
            && report.variants_orphaned.unwrap_or(0) == 0,
        checked: report.checked,
        products_inserted: product_inserted,
        products_existing: product_existing,
        variants_inserted: variant_inserted,
        variants_existing: variant_existing,
        default_variants: if confirm {
            inserted_defaults
        } else {
            planned_defaults
        },
        meta_inserted: report.product_meta_inserted.unwrap_or(0),
        meta_existing: 0,
        contents_inserted: report.product_contents_written.unwrap_or(0),
        contents_existing: 0,
        images_inserted: 0,
        images_existing: 0,
        pending: report.products_pending.unwrap_or(0)
            + report.product_dependencies_pending.unwrap_or(0),
        deferred: report.errors + report.variants_orphaned.unwrap_or(0),
        issues: Vec::new(),
    };
    report.product = Some(detail);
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
