//! Read-only WordPress source connection and schema inspection.
//! Kết nối chỉ đọc tới nguồn WordPress và kiểm tra schema.

use std::time::Duration;

use serde::Serialize;
use sqlx::{MySqlPool, Row, mysql::MySqlPoolOptions};

/// Credential-free source location explaining why separate databases have separate mappings.
#[derive(Debug, Clone, Serialize)]
pub struct SourceLocation {
    pub host: String,
    pub port: u16,
    pub database: String,
    pub prefix: String,
}

impl SourceLocation {
    /// Preserve the original source hash exactly; never merge database copies implicitly.
    pub fn identity(&self) -> String {
        use sha2::Digest;
        format!(
            "{:x}",
            sha2::Sha256::digest(format!(
                "{}:{}:{}:{}",
                self.host, self.port, self.database, self.prefix
            ))
        )
    }
}

/// Connection parameters for a WordPress source database.
/// Tham số kết nối database nguồn WordPress.
#[derive(Clone)]
pub struct WordPressSourceConfig {
    pub host: String,
    pub port: u16,
    pub database: String,
    pub user: String,
    pub password: String,
    pub prefix: String,
}

/// Read-only source database handle.
/// Handle database nguồn chỉ đọc.
#[derive(Clone)]
pub struct WordPressSource {
    pool: MySqlPool,
    prefix: String,
    identity: String,
    location: SourceLocation,
    runtime: std::collections::BTreeMap<String, String>,
    runtime_directory: std::path::PathBuf,
}

/// Detected source storage capabilities from the live WordPress schema.
/// Năng lực lưu trữ được phát hiện từ schema WordPress thực tế.
#[derive(Debug, Clone, Copy)]
pub struct WordPressSchema {
    pub legacy_posts: bool,
    pub woocommerce: bool,
    pub hpos: bool,
    pub rank_math: bool,
}

impl WordPressSource {
    /// Connect to WordPress with one bounded connection.
    /// Kết nối WordPress với một connection có giới hạn.
    pub async fn connect(config: WordPressSourceConfig) -> Result<Self, sqlx::Error> {
        validate_prefix(&config.prefix)?;
        let location = SourceLocation {
            host: config.host.clone(),
            port: config.port,
            database: config.database.clone(),
            prefix: config.prefix.clone(),
        };
        let identity = location.identity();
        let options = sqlx::mysql::MySqlConnectOptions::new()
            .host(&config.host)
            .port(config.port)
            .database(&config.database)
            .username(&config.user)
            .password(&config.password)
            .charset("utf8mb4");
        let pool = MySqlPoolOptions::new()
            .max_connections(2)
            .acquire_timeout(Duration::from_secs(10))
            .after_connect(|connection, _| {
                Box::pin(async move {
                    sqlx::query("SET SESSION time_zone = '+00:00'")
                        .execute(&mut *connection)
                        .await?;
                    sqlx::query("SET SESSION TRANSACTION READ ONLY")
                        .execute(&mut *connection)
                        .await?;
                    Ok(())
                })
            })
            .connect_with(options)
            .await?;
        Ok(Self {
            pool,
            prefix: config.prefix,
            identity,
            location,
            runtime: Default::default(),
            runtime_directory: std::env::current_dir().unwrap_or_default(),
        })
    }

    /// Return a credential-free identity scoped to the source database and site prefix.
    /// Trả về định danh nguồn gắn database và prefix, không chứa credential.
    pub fn identity(&self) -> &str {
        &self.identity
    }

    /// Bind storage options to the selected dotenv without exporting another site's secrets.
    pub fn set_runtime(
        &mut self,
        values: std::collections::BTreeMap<String, String>,
        directory: std::path::PathBuf,
    ) {
        self.runtime = values;
        self.runtime_directory = directory;
    }

    /// Return isolated runtime options and their explicit relative-path base.
    pub fn runtime(
        &self,
    ) -> (
        &std::collections::BTreeMap<String, String>,
        &std::path::Path,
    ) {
        (&self.runtime, &self.runtime_directory)
    }

    /// Expose only connection coordinates, excluding database users and passwords.
    pub fn location(&self) -> &SourceLocation {
        &self.location
    }

    /// Return the source pool for extractors.
    /// Trả về pool nguồn cho extractor.
    pub fn pool(&self) -> &MySqlPool {
        &self.pool
    }

    /// Return the validated WordPress table prefix.
    /// Trả về table prefix WordPress đã kiểm tra.
    pub fn prefix(&self) -> &str {
        &self.prefix
    }

    /// Detect WordPress, WooCommerce, HPOS and Rank Math tables without reading row values.
    /// Phát hiện bảng WordPress, WooCommerce, HPOS và Rank Math mà không đọc dữ liệu.
    pub async fn schema(&self) -> Result<WordPressSchema, sqlx::Error> {
        Ok(WordPressSchema {
            legacy_posts: self.table_exists("posts").await?,
            woocommerce: self.table_exists("woocommerce_order_items").await?
                && self.table_exists("wc_product_meta_lookup").await?,
            hpos: self.table_exists("wc_orders").await?,
            rank_math: self.table_exists("rank_math_redirections").await?,
        })
    }

    /// Check whether a prefixed source table exists.
    /// Kiểm tra một bảng nguồn có prefix có tồn tại hay không.
    pub async fn table_exists(&self, table: &str) -> Result<bool, sqlx::Error> {
        let name = format!("{}{}", self.prefix, table);
        let found: Option<String> = sqlx::query("SELECT TABLE_NAME FROM information_schema.tables WHERE TABLE_SCHEMA=DATABASE() AND TABLE_NAME=?")
            .bind(name).fetch_optional(&self.pool).await?.map(|row| row.get("TABLE_NAME"));
        Ok(found.is_some())
    }

    /// Count rows in an allowlisted source table.
    /// Đếm dòng trong bảng nguồn thuộc allow-list.
    pub async fn count_table(&self, table: &str) -> Result<u64, sqlx::Error> {
        if !matches!(
            table,
            "users"
                | "usermeta"
                | "posts"
                | "postmeta"
                | "terms"
                | "term_taxonomy"
                | "term_relationships"
                | "comments"
                | "options"
        ) {
            return Err(sqlx::Error::Protocol(
                "unsupported WordPress source table".into(),
            ));
        }
        let sql = format!(
            "SELECT COUNT(*) AS count FROM `{}`",
            format!("{}{}", self.prefix, table)
        );
        let count: i64 = sqlx::query_scalar(&sql).fetch_one(&self.pool).await?;
        u64::try_from(count)
            .map_err(|_| sqlx::Error::Protocol("source row count is negative".into()))
    }
}

/// Reject identifiers before interpolating the source prefix into SQL.
/// Từ chối prefix không an toàn trước khi nội suy SQL.
fn validate_prefix(prefix: &str) -> Result<(), sqlx::Error> {
    if prefix.is_empty()
        || prefix.len() > 48
        || !prefix.ends_with('_')
        || !prefix
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_')
    {
        return Err(sqlx::Error::Protocol("invalid WordPress prefix".into()));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Changing the database or prefix starts a separate source without rewriting old mappings.
    #[test]
    fn source_identity_is_location_scoped_and_backward_compatible() {
        use sha2::Digest;
        let mut source = SourceLocation {
            host: "127.0.0.1".into(),
            port: 3306,
            database: "original".into(),
            prefix: "wp_".into(),
        };
        let old = source.identity();
        assert_eq!(
            old,
            format!("{:x}", sha2::Sha256::digest("127.0.0.1:3306:original:wp_"))
        );
        source.database = "in_test".into();
        assert_ne!(source.identity(), old);
        let copied = source.identity();
        source.prefix = "shop_".into();
        assert_ne!(source.identity(), copied);
    }
}
