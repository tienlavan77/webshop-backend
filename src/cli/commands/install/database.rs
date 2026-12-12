//! Local MariaDB provisioning, migration diagnostics and transactional administrator setup.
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
use std::{
    path::{Path, PathBuf},
    time::Duration,
};

/// Prefer an explicit socket, then MariaDB client configuration, then unambiguous local sockets.
/// Only a bounded read-only local query is issued; administrator credentials are never logged.
pub async fn discover_socket(explicit: Option<&Path>) -> Result<PathBuf, AppError> {
    use std::os::unix::fs::FileTypeExt;
    if let Some(path) = explicit {
        return Ok(path.to_owned());
    }
    if let Ok(Ok(output)) = tokio::time::timeout(
        Duration::from_secs(5),
        tokio::process::Command::new("/usr/bin/mariadb")
            .args([
                "--protocol=SOCKET",
                "--user=root",
                "--batch",
                "--skip-column-names",
                "--execute=SELECT @@socket",
            ])
            .env_clear()
            .kill_on_drop(true)
            .output(),
    )
    .await
    {
        if output.status.success() && output.stdout.len() <= 4096 {
            if let Ok(value) = std::str::from_utf8(&output.stdout) {
                let path = PathBuf::from(value.trim());
                if path.is_absolute()
                    && std::fs::metadata(&path).is_ok_and(|m| m.file_type().is_socket())
                {
                    return Ok(path);
                }
            }
        }
    }
    let mut candidates = Vec::new();
    for path in [
        "/run/mariadbd/mysqld.sock",
        "/run/mysqld/mysqld.sock",
        "/var/lib/mysql/mysql.sock",
        "/tmp/mysql.sock",
    ] {
        if std::fs::metadata(path).is_ok_and(|m| m.file_type().is_socket()) {
            let canonical = std::fs::canonicalize(path)?;
            if !candidates.contains(&canonical) {
                candidates.push(canonical)
            }
        }
    }
    if candidates.len() == 1 {
        return Ok(candidates.remove(0));
    }
    Err(invalid(
        "Cannot discover one MariaDB Unix socket; specify --socket PATH (read it with sudo mariadb -Nse 'SELECT @@socket'). No database changes made.",
    ))
}

/// Open MariaDB root through Unix socket; never prompt or persist root credentials.
/// Kết nối MariaDB root qua Unix socket, không hỏi hoặc lưu credentials root.
pub async fn root(socket: &Path) -> Result<MySqlPool, AppError> {
    use sqlx::ConnectOptions;
    let options = MySqlConnectOptions::new()
        .socket(socket)
        .username("root")
        .log_statements(tracing::log::LevelFilter::Off);
    MySqlPoolOptions::new().max_connections(1).acquire_timeout(Duration::from_secs(10)).connect_with(options).await
        .map_err(|_|invalid(format!("Cannot authenticate MariaDB root via Unix socket {}; verify sudo mariadb/socket authentication", socket.display())))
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
    sqlx::raw_sql(&format!(
        "CREATE DATABASE `{}` CHARACTER SET utf8mb4 COLLATE utf8mb4_unicode_ci",
        site.database
    ))
    .execute(root)
    .await
    .map_err(|_| invalid("CREATE DATABASE failed; inspect provisioning phase"))?;
    Ok(())
}

/// Create an account using a locally derived native hash; plaintext never enters DDL.
/// Tạo tài khoản bằng native hash tính local; không đưa password rõ vào DDL.
pub async fn create_user(root: &MySqlPool, site: &Site, password: &str) -> Result<(), AppError> {
    validate_identifier(&site.db_user, 32, false)?;
    // MariaDB does not accept a password bind in CREATE USER. Derive its native
    // password representation locally; only a fixed hexadecimal literal enters DDL.
    // MariaDB không nhận password bind ở CREATE USER; chỉ đưa hash hex cố định vào DDL.
    use sha1::{Digest, Sha1};
    let hash = format!("*{:X}", Sha1::digest(Sha1::digest(password.as_bytes())));
    sqlx::raw_sql(&format!(
        "CREATE USER '{}'@'127.0.0.1' IDENTIFIED VIA mysql_native_password USING '{hash}'",
        site.db_user
    ))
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
    sqlx::raw_sql(&format!(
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
    profile::run_profile(pool, profile).await.map_err(|error| {
        match error {
            sqlx::migrate::MigrateError::Dirty(version) => invalid(format!(
                "Schema migration {version} is incomplete or cannot be verified automatically. Existing data and migration history were preserved. Keep this installation and report this version; do not delete tables or edit SQLx history."
            )),
            other => invalid(format!(
                "Schema migration failed: {other}; existing data and SQLx history were preserved. Keep the site checkpoint and report this error before retrying with --resume."
            )),
        }
    })
}

/// Create admin, profile, settings and ownership marker in one database transaction.
/// Tạo admin/profile/settings và marker sở hữu trong một transaction database.
pub async fn create_admin(pool: &MySqlPool, site: &Site, password: &str) -> Result<(), AppError> {
    let mut tx = pool.begin().await?;
    let marker: Option<String> =
        sqlx::query_scalar("SELECT CAST(JSON_UNQUOTE(data) AS CHAR CHARACTER SET utf8mb4) FROM settings WHERE `key`='installation.id'")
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        cli::commands::{deployment::Site, install::environment},
        modules::auth::{
            dto::{LoginRequest, RegisterRequest},
            service::AuthService,
        },
        shared::security::password::verify_password,
    };

    /// Reproduce fresh schema migrations on a disposable MariaDB without production credentials.
    #[tokio::test]
    #[ignore = "Requires an explicitly configured disposable MariaDB socket"]
    async fn disposable_schema_migrations() {
        let socket = std::env::var("WEBSHOP_INSTALL_TEST_SOCKET").unwrap();
        assert!(socket.starts_with("/tmp/webshop-install-db-"));
        let admin = root(Path::new(&socket)).await.unwrap();
        for profile in [SiteProfile::Blog, SiteProfile::Shop] {
            let name = format!("schema_{}", uuid::Uuid::new_v4().simple());
            sqlx::query(&format!("CREATE DATABASE `{name}`"))
                .execute(&admin)
                .await
                .unwrap();
            let pool = MySqlPoolOptions::new()
                .max_connections(1)
                .connect_with(
                    MySqlConnectOptions::new()
                        .socket(&socket)
                        .username("root")
                        .database(&name),
                )
                .await
                .unwrap();
            let result = migrate(&pool, profile).await;
            if let Err(error) = &result {
                panic!("{profile:?}: {error:?}");
            }
            migrate(&pool, profile).await.unwrap();
            sqlx::query("UPDATE _sqlx_migrations SET success=FALSE WHERE version IN (20261215002100,20261215003200)")
                .execute(&pool).await.unwrap();
            migrate(&pool, profile)
                .await
                .expect("completed DDL must recover automatically");
            let dirty: i64 =
                sqlx::query_scalar("SELECT COUNT(*) FROM _sqlx_migrations WHERE success=FALSE")
                    .fetch_one(&pool)
                    .await
                    .unwrap();
            assert_eq!(dirty, 0);
            sqlx::query("UPDATE _sqlx_migrations SET success=FALSE,checksum=X'00' WHERE version=20261215003200")
                .execute(&pool).await.unwrap();
            assert!(
                migrate(&pool, profile).await.is_err(),
                "checksum mismatch must not recover"
            );
            let checksum = profile::migrator(profile)
                .iter()
                .find(|m| m.version == 20261215003200 && m.migration_type.is_up_migration())
                .unwrap()
                .checksum
                .to_vec();
            sqlx::query("UPDATE _sqlx_migrations SET checksum=? WHERE version=20261215003200")
                .bind(checksum)
                .execute(&pool)
                .await
                .unwrap();
            sqlx::raw_sql("ALTER TABLE media_metadata DROP INDEX idx_media_checksum")
                .execute(&pool)
                .await
                .unwrap();
            assert!(
                migrate(&pool, profile).await.is_err(),
                "partial DDL must stay dirty"
            );
            let success: bool = sqlx::query_scalar(
                "SELECT success FROM _sqlx_migrations WHERE version=20261215003200",
            )
            .fetch_one(&pool)
            .await
            .unwrap();
            assert!(!success);
            pool.close().await;
            sqlx::query(&format!("DROP DATABASE `{name}`"))
                .execute(&admin)
                .await
                .unwrap();
        }
        admin.close().await;
    }

    /// Exercise provisioning, both profiles, login, retries, isolation and failed admin transactions.
    /// Kiểm thử tạo DB/user, hai profile, login, retry, cô lập và rollback admin.
    #[tokio::test]
    #[ignore = "Requires an explicitly configured disposable MariaDB socket"]
    async fn disposable_install_blog_shop() {
        let _ = tracing_subscriber::fmt()
            .with_max_level(tracing::Level::ERROR)
            .try_init();
        let socket = std::env::var("WEBSHOP_INSTALL_TEST_SOCKET").expect("disposable socket only");
        assert!(
            socket.starts_with("/tmp/webshop-install-db-"),
            "Refuse non-disposable socket"
        );
        let root = root(Path::new(&socket)).await.unwrap();
        let port: u16 = sqlx::query_scalar("SELECT @@port")
            .fetch_one(&root)
            .await
            .unwrap();
        for profile in [SiteProfile::Blog, SiteProfile::Shop] {
            let id = uuid::Uuid::new_v4().simple().to_string();
            let name = format!("wt_{}", &id[..16]);
            let site = Site {
                slug: format!("test-{}", &id[..8]),
                profile,
                port: 3301,
                database: name.clone(),
                db_user: name.clone(),
                name: "Test site".into(),
                url: "https://example.test".into(),
                first_name: "First".into(),
                last_name: "Last".into(),
                admin_username: "admin".into(),
                admin_email: "admin@example.test".into(),
                phase: "prepared".into(),
                install_id: id.clone(),
            };
            let password = "Test$@:#%\\'\"`!2026";
            check_available(&root, &name, &name).await.unwrap();
            create_database(&root, &site).await.unwrap();
            create_user(&root, &site, password).await.unwrap();
            grant(&root, &site).await.unwrap();
            assert!(check_available(&root, &name, &name).await.is_err());
            let values =
                environment(Path::new("/home/data/webshop"), &site, password, port).unwrap();
            let pool = connect(&values["DATABASE_URL"]).await.unwrap();
            assert!(
                sqlx::query("SELECT * FROM mysql.user")
                    .fetch_all(&pool)
                    .await
                    .is_err()
            );
            migrate(&pool, profile).await.unwrap();
            migrate(&pool, profile).await.unwrap();
            let products:i64=sqlx::query_scalar("SELECT COUNT(*) FROM information_schema.tables WHERE table_schema=DATABASE() AND table_name='products'").fetch_one(&pool).await.unwrap();
            assert_eq!(products, if profile == SiteProfile::Shop { 1 } else { 0 });
            sqlx::raw_sql("RENAME TABLE user_profiles TO hidden_profiles")
                .execute(&pool)
                .await
                .unwrap();
            assert!(
                create_admin(&pool, &site, "Admin$Special2026")
                    .await
                    .is_err()
            );
            let empty: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM users")
                .fetch_one(&pool)
                .await
                .unwrap();
            assert_eq!(
                empty, 0,
                "failed profile insert must rollback user creation"
            );
            sqlx::raw_sql("RENAME TABLE hidden_profiles TO user_profiles")
                .execute(&pool)
                .await
                .unwrap();
            let admin_password = "Admin$Special2026";
            create_admin(&pool, &site, admin_password).await.unwrap();
            create_admin(&pool, &site, "").await.unwrap();
            let count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM users")
                .fetch_one(&pool)
                .await
                .unwrap();
            assert_eq!(count, 1);
            let hash: String = sqlx::query_scalar("SELECT password_hash FROM users")
                .fetch_one(&pool)
                .await
                .unwrap();
            assert!(hash.starts_with("$argon2id$"));
            assert!(verify_password(admin_password, &hash).unwrap());
            let settings = crate::config::Settings::from_values(&values).unwrap();
            let auth = AuthService::new(pool.clone(), settings.auth.clone());
            let login = auth
                .login(&LoginRequest {
                    username: "admin".into(),
                    password: admin_password.into(),
                })
                .await
                .expect("fresh-schema admin login");
            assert!(!login.access_token.is_empty());
            assert_eq!(profile::installed_profile(&pool).await.unwrap(), profile);
            // Launch the actual server binary with only the explicit file selector.
            // Chạy server binary thật, chỉ truyền đường dẫn cấu hình tường minh.
            let binary =
                std::env::var("WEBSHOP_INSTALL_TEST_SERVER").expect("server binary built first");
            let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
            let http_port = listener.local_addr().unwrap().port();
            drop(listener);
            let temporary = tempfile::tempdir().unwrap();
            let config_path = temporary.path().join("webshop.env");
            let mut runtime_values = values.clone();
            runtime_values.insert("APP_PORT".into(), http_port.to_string());
            std::fs::write(
                &config_path,
                crate::cli::commands::deployment::encode_env(&runtime_values).unwrap(),
            )
            .unwrap();
            let mut server = tokio::process::Command::new(binary)
                .env_clear()
                .env("WEBSHOP_ENV_FILE", &config_path)
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null())
                .kill_on_drop(true)
                .spawn()
                .unwrap();
            let config = crate::cli::commands::update::model::Config {
                install_root: temporary.path().into(),
                env_file: config_path,
                public_key: String::new(),
                services: vec!["webshop.service".into()],
                readiness_url: format!("http://127.0.0.1:{http_port}/api/health/ready"),
            };
            crate::cli::commands::update::runtime::readiness(
                &config,
                &semver::Version::parse(env!("CARGO_PKG_VERSION")).unwrap(),
            )
            .await
            .unwrap();
            let client = reqwest::Client::new();
            let response = client
                .post(format!("http://127.0.0.1:{http_port}/api/auth/login"))
                .json(&serde_json::json!({"username":"admin","password":admin_password}))
                .send()
                .await
                .unwrap();
            assert!(
                response.status().is_success(),
                "actual admin login: {}",
                response.status()
            );
            let result: serde_json::Value = response.json().await.unwrap();
            let token = result["access_token"].as_str().expect("JWT response");
            let response = client
                .get(format!("http://127.0.0.1:{http_port}/api/admin/example"))
                .bearer_auth(token)
                .send()
                .await
                .unwrap();
            assert!(
                response.status().is_success(),
                "admin RBAC: {}",
                response.status()
            );
            if profile == SiteProfile::Blog {
                assert_eq!(
                    client
                        .get(format!("http://127.0.0.1:{http_port}/api/products"))
                        .send()
                        .await
                        .unwrap()
                        .status(),
                    reqwest::StatusCode::NOT_FOUND
                );
            }
            server.kill().await.unwrap();
            server.wait().await.unwrap();

            let registered = auth
                .register(&RegisterRequest {
                    username: "buyer".into(),
                    email: "buyer@example.test".into(),
                    password: admin_password.into(),
                    full_name: Some("Buyer Name".into()),
                    phone: Some("12345678".into()),
                })
                .await
                .unwrap();
            assert!(registered.id > 1);
            let full: String =
                sqlx::query_scalar("SELECT full_name FROM user_profiles WHERE user_id=?")
                    .bind(registered.id)
                    .fetch_one(&pool)
                    .await
                    .unwrap();
            assert_eq!(full, "Buyer Name");
            let mut wrong = site.clone();
            wrong.install_id = "different".into();
            assert!(create_admin(&pool, &wrong, admin_password).await.is_err());
            // A second schema matching an underscore wildcard must remain inaccessible.
            let neighbor = name.replace('_', "x");
            sqlx::query(&format!("CREATE DATABASE `{neighbor}`"))
                .execute(&root)
                .await
                .unwrap();
            assert!(
                sqlx::query(&format!("CREATE TABLE `{neighbor}`.unauthorized(id INT)"))
                    .execute(&pool)
                    .await
                    .is_err()
            );
            pool.close().await;
            sqlx::query(&format!("DROP DATABASE `{name}`"))
                .execute(&root)
                .await
                .unwrap();
            sqlx::query(&format!("DROP DATABASE `{neighbor}`"))
                .execute(&root)
                .await
                .unwrap();
            sqlx::query(&format!("DROP USER '{name}'@'127.0.0.1'"))
                .execute(&root)
                .await
                .unwrap();
        }
        root.close().await;
    }
}
