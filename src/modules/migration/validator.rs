//! Migration preflight and reconciliation validation.
//! Kiểm tra preflight và đối soát migration.

use super::source::WordPressSource;

/// Validate that the source contains the tables required by a module.
/// Xác nhận nguồn có đủ bảng cần thiết cho module.
pub async fn validate_source(source: &WordPressSource, module: &str) -> Result<(), String> {
    let schema = source
        .schema()
        .await
        .map_err(|e| format!("source schema inspection failed: {e}"))?;
    if matches!(module, "products" | "inventory") && !schema.woocommerce {
        return Err("WooCommerce lookup tables are missing from the WordPress schema".into());
    }
    if module == "orders" && !schema.legacy_posts && !schema.hpos {
        return Err("neither legacy order posts nor WooCommerce HPOS tables are present".into());
    }
    if matches!(module, "seo")
        && !schema.rank_math
        && !source
            .table_exists("postmeta")
            .await
            .map_err(|e| e.to_string())?
    {
        return Err("Rank Math tables and WordPress postmeta are missing".into());
    }
    let required: &[&str] = match module {
        "users" => &["users"],
        "cms" => &["users", "posts"],
        "taxonomy" => &["terms", "term_taxonomy", "term_relationships"],
        "media" => &["posts", "postmeta"],
        "attributes" => &[
            "woocommerce_attribute_taxonomies",
            "terms",
            "term_taxonomy",
            "termmeta",
            "posts",
            "postmeta",
            "term_relationships",
        ],
        "products" | "variants" | "customers" | "orders" | "payments" | "shipping" | "refunds"
        | "coupons" | "inventory" => &["posts", "postmeta"],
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
