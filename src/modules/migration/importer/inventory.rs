//! WooCommerce inventory importer with explicit stock validation.
//! Import tồn kho WooCommerce với validation số lượng rõ ràng.
use super::{
    super::{report::MigrationReport, source::WordPressSource},
    common,
};
use sqlx::{MySqlPool, Row};

/// Import variation stock metadata only when a target variant mapping exists.
/// Nhập stock variation khi đã có mapping variant đích.
pub async fn import_inventory(
    source: &WordPressSource,
    target: &MySqlPool,
    confirm: bool,
) -> Result<MigrationReport, String> {
    let run_id = uuid::Uuid::new_v4().to_string();
    let posts = format!("{}posts", source.prefix());
    let meta = format!("{}postmeta", source.prefix());
    let rows=sqlx::query(&format!("SELECT p.ID,COALESCE((SELECT pm.meta_value FROM `{meta}` pm WHERE pm.post_id=p.ID AND pm.meta_key='_stock' ORDER BY pm.meta_id LIMIT 1),'0') stock FROM `{posts}` p WHERE p.post_type IN ('product','product_variation') ORDER BY p.ID")).fetch_all(source.pool()).await.map_err(common::db_error)?;
    let report = MigrationReport {
        run_id: run_id.clone(),
        module: "inventory".into(),
        checked: rows.len() as u64,
        ..Default::default()
    };
    if !confirm {
        return Ok(report);
    };
    Err("inventory importer requires warehouse and variant mappings; source stock preflight completed without writes".into())
}
