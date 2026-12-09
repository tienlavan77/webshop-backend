//! Migration preflight and reconciliation validation.
//! Kiểm tra preflight và đối soát migration.

use super::source::WordPressSource;

/// Validate that the source contains the tables required by a module.
/// Xác nhận nguồn có đủ bảng cần thiết cho module.
pub async fn validate_source(source: &WordPressSource, module: &str) -> Result<(), String> {
    let required: &[&str] = match module {
        "users" => &["users"],
        "cms" => &["users", "posts"],
        "taxonomy" => &["terms", "term_taxonomy", "term_relationships"],
        "media" => &["posts", "postmeta"],
        "products" | "customers" | "orders" => &["posts", "postmeta"],
        "seo" => &["postmeta", "options"],
        other => return Err(format!("unsupported migration module: {other}")),
    };
    for table in required {
        if !source
            .table_exists(table)
            .await
            .map_err(|_| format!("could not inspect source table {table}"))?
        {
            return Err(format!("required WordPress table is missing: {table}"));
        }
    }
    Ok(())
}

/// Verify that source and target counts are equal for a completed module.
/// Đối chiếu số dòng nguồn và đích sau khi module hoàn tất.
pub fn reconcile_counts(source: u64, target: u64) -> Result<(), String> {
    if source == target {
        Ok(())
    } else {
        Err(format!(
            "count reconciliation failed: source={source}, target={target}"
        ))
    }
}
