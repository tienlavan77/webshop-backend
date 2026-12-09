//! Bounded extraction contracts for WordPress entities.
//! Hợp đồng trích xuất có giới hạn cho entity WordPress.

use super::source::WordPressSource;

/// Return the source row count for a supported migration module.
/// Trả về số dòng nguồn cho module migration được hỗ trợ.
pub async fn count_module_rows(source: &WordPressSource, module: &str) -> Result<u64, String> {
    let table = match module {
        "users" => "users",
        "cms" | "products" | "customers" | "orders" => "posts",
        "media" => "posts",
        "taxonomy" => "terms",
        "seo" => "postmeta",
        other => return Err(format!("unsupported migration module: {other}")),
    };
    source.count_table(table).await.map_err(|error| {
        format!("failed to count source table {table} for module {module}: {error}")
    })
}
