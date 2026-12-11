//! WooCommerce product importer with source mappings and decimal prices.
//! Import sản phẩm WooCommerce với mapping và giá decimal.

use super::{
    super::{report::MigrationReport, source::WordPressSource},
    common,
};
use sqlx::{MySqlPool, Row};

/// Import WooCommerce products as simple catalog products.
/// Nhập sản phẩm WooCommerce dạng simple vào catalog.
pub async fn import_products(
    source: &WordPressSource,
    target: &MySqlPool,
    confirm: bool,
) -> Result<MigrationReport, String> {
    let run_id = uuid::Uuid::new_v4().to_string();
    let table = format!("{}posts", source.prefix());
    let rows=sqlx::query(&format!("SELECT p.ID,p.post_title,p.post_name,p.post_status,COALESCE(l.sku,'') sku,COALESCE(l.min_price,0) price FROM `{table}` p LEFT JOIN `{}wc_product_meta_lookup` l ON l.product_id=p.ID WHERE p.post_type='product' ORDER BY p.ID",source.prefix())).fetch_all(source.pool()).await.map_err(common::db_error)?;
    let report = MigrationReport {
        run_id: run_id.clone(),
        module: "products".into(),
        checked: rows.len() as u64,
        ..Default::default()
    };
    if !confirm {
        return Ok(report);
    };
    let mut report = report;
    let mut tx = target.begin().await.map_err(common::db_error)?;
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
        if common::existing(
            &mut tx,
            source.identity(),
            "products",
            sid,
            "products",
            &hash,
        )
        .await?
        .is_some()
        {
            report.existing += 1;
            continue;
        }
        let code = if sku.is_empty() {
            format!("wp-{sid}")
        } else {
            sku
        };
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
        report.inserted += 1;
    }
    tx.commit().await.map_err(common::db_error)?;
    Ok(report)
}
