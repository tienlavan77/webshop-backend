//! Read-only WordPress source connection and schema inspection.
//! Kết nối chỉ đọc tới nguồn WordPress và kiểm tra schema.

use std::time::Duration;

use sqlx::{MySqlPool, Row, mysql::MySqlPoolOptions};

/// Connection parameters for a WordPress source database.
/// Tham số kết nối database nguồn WordPress.
#[derive(Debug, Clone)]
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
}

impl WordPressSource {
    /// Connect to WordPress with one bounded connection.
    /// Kết nối WordPress với một connection có giới hạn.
    pub async fn connect(config: WordPressSourceConfig) -> Result<Self, sqlx::Error> {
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
            .connect_with(options)
            .await?;
        Ok(Self {
            pool,
            prefix: config.prefix,
        })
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
