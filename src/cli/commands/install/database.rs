//! Local MariaDB provisioning and transactional first administrator setup.
//! Tạo MariaDB local và thiết lập quản trị viên đầu tiên theo transaction.

use super::super::{
    deployment::{Site, validate_identifier},
    update::model::invalid,
};
use crate::{
    infrastructure::database::profile::{self, SiteProfile},
    shared::{error::AppError, security::password::hash_password},
};
use sqlx::{
    MySqlPool,
    mysql::{MySqlConnectOptions, MySqlPoolOptions},
};
use std::{path::Path, time::Duration};

/// Open MariaDB root through Unix socket; never prompt or persist root credentials.
/// Kết nối MariaDB root qua Unix socket, không hỏi hoặc lưu credentials root.
pub async fn root(socket: &Path) -> Result<MySqlPool, AppError> {
    use sqlx::ConnectOptions;
    let options = MySqlConnectOptions::new()
        .socket(socket)
        .username("root")
        .log_statements(tracing::log::LevelFilter::Off);
    MySqlPoolOptions::new().max_connections(1).acquire_timeout(Duration::from_secs(10)).connect_with(options).await
        .map_err(|_|invalid("Cannot authenticate MariaDB root via Unix socket; verify sudo mariadb/socket authentication"))
}

/// Check collisions before creating any schema or account.
/// Kiểm tra trùng tên trước khi tạo schema hoặc tài khoản.
pub async fn check_available(root: &MySqlPool, database: &str, user: &str) -> Result<(), AppError> {
    validate_identifier(database, 64, false)?;
    validate_identifier(user, 32, false)?;
    let db: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM information_schema.schemata WHERE schema_name=?")
            .bind(database)
            .fetch_one(root)
            .await?;
    let account: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM mysql.user WHERE User=?")
        .bind(user)
        .fetch_one(root)
        .await?;
    if db != 0 || account != 0 {
        return Err(invalid(
            "Database or DB username already exists; refusing to adopt or change existing resources",
        ));
    }
    Ok(())
}

/// Build a credential-safe database URL, including characters URL userinfo normally leaves raw.
/// Tạo URL credentials an toàn, gồm ký tự userinfo URL thường để nguyên.
pub fn database_url(
    database: &str,
    user: &str,
    password: &str,
    port: u16,
) -> Result<String, AppError> {
    validate_identifier(database, 64, false)?;
    validate_identifier(user, 32, false)?;
    use percent_encoding::{NON_ALPHANUMERIC, utf8_percent_encode};
    Ok(format!(
        "mysql://{}:{}@127.0.0.1:{port}/{database}",
        utf8_percent_encode(user, NON_ALPHANUMERIC),
        utf8_percent_encode(password, NON_ALPHANUMERIC)
    ))
}

/// Open the site connection with SQL statement logging disabled.
/// Mở kết nối site và tắt log câu SQL.
pub async fn connect(url: &str) -> Result<MySqlPool, AppError> {
    use sqlx::ConnectOptions;
    let options: url::Url = url.parse().map_err(|_| invalid("Invalid database URL"))?;
    if options.scheme() != "mysql" {
        return Err(invalid("Expected mysql database URL"));
    }
    let options: MySqlConnectOptions = url
        .parse()
        .map_err(|_| invalid("Invalid database credentials"))?;
    MySqlPoolOptions::new()
        .max_connections(2)
        .acquire_timeout(Duration::from_secs(10))
        .connect_with(options.log_statements(tracing::log::LevelFilter::Off))
        .await
        .map_err(|_| invalid("Cannot connect with site DB credentials (redacted)"))
}

/// Create a fresh schema; identifier was restricted before interpolation.
/// Tạo schema mới; identifier đã được giới hạn trước nội suy.
pub async fn create_database(root: &MySqlPool, site: &Site) -> Result<(), AppError> {
    validate_identifier(&site.database, 64, false)?;
    sqlx::query(&format!(
        "CREATE DATABASE `{}` CHARACTER SET utf8mb4 COLLATE utf8mb4_unicode_ci",
        site.database
    ))
    .execute(root)
    .await
    .map_err(|_| invalid("CREATE DATABASE failed; inspect provisioning phase"))?;
    Ok(())
}

/// Create account using a bound password, not a quoted SQL literal.
/// Tạo tài khoản bằng password bind, không chèn password vào SQL literal.
pub async fn create_user(root: &MySqlPool, site: &Site, password: &str) -> Result<(), AppError> {
    validate_identifier(&site.db_user, 32, false)?;
    sqlx::query(&format!(
        "CREATE USER '{}'@'127.0.0.1' IDENTIFIED BY ?",
        site.db_user
    ))
    .bind(password)
    .execute(root)
    .await
    .map_err(|_| invalid("CREATE USER failed; existing users are never overwritten"))?;
    Ok(())
}

/// Grant only the site's schema; CREATE USER/GRANT need no FLUSH PRIVILEGES.
/// Chỉ cấp quyền schema của site; CREATE USER/GRANT không cần FLUSH PRIVILEGES.
pub async fn grant(root: &MySqlPool, site: &Site) -> Result<(), AppError> {
    validate_identifier(&site.database, 64, false)?;
    validate_identifier(&site.db_user, 32, false)?;
    // Escape SQL wildcard characters in schema-level grants.
    let pattern = site.database.replace('_', "\\_");
    sqlx::query(&format!(
        "GRANT ALL PRIVILEGES ON `{pattern}`.* TO '{}'@'127.0.0.1'",
        site.db_user
    ))
    .execute(root)
    .await
    .map_err(|_| invalid("GRANT failed"))?;
    Ok(())
}

/// Run profile migrations without modifying applied SQL or checksums.
/// Chạy migration profile, không sửa SQL hoặc checksum đã áp dụng.
pub async fn migrate(pool: &MySqlPool, profile: SiteProfile) -> Result<(), AppError> {
    profile::run_profile(pool, profile).await.map_err(|_| {
        invalid("Schema migration failed; preserve SQLx history and inspect database before resume")
    })
}

/// Create admin, profile, settings and ownership marker in one database transaction.
/// Tạo admin/profile/settings và marker sở hữu trong một transaction database.
pub async fn create_admin(pool: &MySqlPool, site: &Site, password: &str) -> Result<(), AppError> {
    let mut tx = pool.begin().await?;
    let marker: Option<String> =
        sqlx::query_scalar("SELECT JSON_UNQUOTE(data) FROM settings WHERE `key`='installation.id'")
            .fetch_optional(&mut *tx)
            .await?;
    if let Some(id) = marker {
        if id != site.install_id {
            return Err(invalid(
                "Database installation marker belongs to another install",
            ));
        }
        tx.rollback().await?;
        return Ok(());
    }
    let users: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM users")
        .fetch_one(&mut *tx)
        .await?;
    if users != 0 {
        return Err(invalid(
            "Refusing first-admin setup in a database containing users",
        ));
    }
    if password.len() < 12 || password.len() > 255 {
        return Err(invalid("Admin password must contain 12..255 bytes"));
    }
    let hashed =
        hash_password(password).map_err(|_| invalid("Could not hash administrator password"))?;
    let id=sqlx::query("INSERT INTO users(username,email,password_hash,is_active,account_status) VALUES(?,?,?,TRUE,'active')")
        .bind(&site.admin_username).bind(&site.admin_email).bind(hashed).execute(&mut *tx).await?.last_insert_id();
    sqlx::query(
        "INSERT INTO user_profiles(user_id,first_name,last_name,full_name) VALUES(?,?,?,?)",
    )
    .bind(id)
    .bind(&site.first_name)
    .bind(&site.last_name)
    .bind(format!("{} {}", site.first_name, site.last_name).trim())
    .execute(&mut *tx)
    .await?;
    let role: u64 = sqlx::query_scalar("SELECT id FROM roles WHERE role_key='admin'")
        .fetch_one(&mut *tx)
        .await?;
    sqlx::query("INSERT INTO user_roles(user_id,role_id) VALUES(?,?)")
        .bind(id)
        .bind(role)
        .execute(&mut *tx)
        .await?;
    for (key, value) in [
        ("site.name", serde_json::json!(site.name)),
        ("site.url", serde_json::json!(site.url)),
        ("site.type", serde_json::json!(site.profile.as_str())),
        ("site.locale", serde_json::json!("vi")),
        ("site.timezone", serde_json::json!("Asia/Ho_Chi_Minh")),
        ("shop.country", serde_json::json!("VN")),
        ("shop.currency", serde_json::json!("VND")),
        ("shop.weight_unit", serde_json::json!("kg")),
        ("shop.dimension_unit", serde_json::json!("cm")),
        ("installation.id", serde_json::json!(site.install_id)),
        (
            "installation.completed_at",
            serde_json::json!(chrono::Utc::now().to_rfc3339()),
        ),
    ] {
        sqlx::query("INSERT INTO settings(`key`,data) VALUES(?,?)")
            .bind(key)
            .bind(sqlx::types::Json(value))
            .execute(&mut *tx)
            .await?;
    }
    tx.commit().await?;
    Ok(())
}
