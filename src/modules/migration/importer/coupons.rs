//! WooCommerce coupon importer with explicit numeric and date conversion.
//! Import coupon WooCommerce với chuyển đổi số và ngày rõ ràng.
use super::{
    super::{report::MigrationReport, source::WordPressSource},
    common,
};
use sqlx::{MySqlPool, Row};

/// Import WooCommerce `shop_coupon` posts into the normalized coupons table.
/// Nhập post `shop_coupon` vào bảng coupons chuẩn hóa.
pub async fn import_coupons(
    source: &WordPressSource,
    target: &MySqlPool,
    confirm: bool,
) -> Result<MigrationReport, String> {
    let run_id = uuid::Uuid::new_v4().to_string();
    let posts = format!("{}posts", source.prefix());
    let meta = format!("{}postmeta", source.prefix());
    let rows=sqlx::query(&format!("SELECT p.ID,p.post_title,COALESCE((SELECT pm.meta_value FROM `{meta}` pm WHERE pm.post_id=p.ID AND pm.meta_key='_discount_type' ORDER BY pm.meta_id LIMIT 1),'fixed_cart') discount_type,COALESCE((SELECT pm.meta_value FROM `{meta}` pm WHERE pm.post_id=p.ID AND pm.meta_key='_coupon_amount' ORDER BY pm.meta_id LIMIT 1),'0') discount_value,COALESCE((SELECT pm.meta_value FROM `{meta}` pm WHERE pm.post_id=p.ID AND pm.meta_key='_usage_limit' ORDER BY pm.meta_id LIMIT 1),'') usage_limit FROM `{posts}` p WHERE p.post_type='shop_coupon' ORDER BY p.ID")).fetch_all(source.pool()).await.map_err(common::db_error)?;
    let report = MigrationReport {
        run_id: run_id.clone(),
        module: "coupons".into(),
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
        let code: String = row.try_get("post_title").unwrap_or_default();
        let typ: String = row
            .try_get("discount_type")
            .unwrap_or_else(|_| "fixed_cart".into());
        let value: String = row.try_get("discount_value").unwrap_or_else(|_| "0".into());
        let limit: String = row.try_get("usage_limit").unwrap_or_default();
        let amount = value
            .parse::<f64>()
            .map_err(|_| format!("coupon source ID {sid}: invalid discount amount"))?;
        if code.trim().is_empty() || !amount.is_finite() || amount < 0.0 {
            return Err(format!("coupon source ID {sid}: invalid code/amount"));
        };
        let hash = common::fingerprint(&(sid, &code, &typ, &value, &limit))?;
        if common::existing(&mut tx, source.identity(), "coupons", sid, "coupons", &hash)
            .await?
            .is_some()
        {
            report.existing += 1;
            continue;
        }
        let id=sqlx::query("INSERT INTO coupons (code,discount_type,discount_value,usage_limit,status) VALUES (?,?,?,?, 'active')").bind(&code).bind(&typ).bind(amount).bind(if limit.is_empty(){None}else{Some(limit.parse::<u32>().map_err(|_|format!("coupon source ID {sid}: invalid usage limit"))?)}).execute(&mut *tx).await.map_err(common::db_error)?.last_insert_id();
        common::save(
            &mut tx,
            source.identity(),
            "coupons",
            sid,
            "coupons",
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
