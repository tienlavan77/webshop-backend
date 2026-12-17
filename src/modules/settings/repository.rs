//! Settings persistence exposes only bound-key reads and transactional upserts.
use crate::shared::error::AppError;
use serde_json::{Map, Value};
use sqlx::{MySqlConnection, MySqlPool};

/// Load stored JSON values; callers decide which catalog keys can be exposed.
pub async fn stored(pool: &MySqlPool) -> Result<Map<String, Value>, AppError> {
    let mut query = sqlx::QueryBuilder::<sqlx::MySql>::new(
        "SELECT `key`,CAST(data AS CHAR CHARACTER SET utf8mb4) FROM settings WHERE `key` IN (",
    );
    let mut separated = query.separated(",");
    for def in super::registry::definitions() {
        separated.push_bind(def.key);
    }
    separated.push_unseparated(")");
    let rows: Vec<(String, String)> = query.build_query_as().fetch_all(pool).await?;
    rows.into_iter()
        .map(|(key, text)| {
            Ok((
                key,
                serde_json::from_str(&text).map_err(|_| {
                    AppError::InternalServerError("Invalid stored settings JSON".into())
                })?,
            ))
        })
        .collect()
}

/// Upsert a service-reviewed key without interpolating request data into SQL.
pub async fn put(
    conn: &mut MySqlConnection,
    key: &str,
    data: &Value,
    missing_only: bool,
) -> Result<(), AppError> {
    let sql = if missing_only {
        "INSERT INTO settings(`key`,data) VALUES(?,?) ON DUPLICATE KEY UPDATE `key`=VALUES(`key`)"
    } else {
        "INSERT INTO settings(`key`,data) VALUES(?,?) ON DUPLICATE KEY UPDATE data=VALUES(data)"
    };
    sqlx::query(sql)
        .bind(key)
        .bind(sqlx::types::Json(data))
        .execute(conn)
        .await?;
    Ok(())
}
