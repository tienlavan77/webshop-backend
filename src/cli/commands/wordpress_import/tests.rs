//! Unit tests for selection validation and source value safety.
//! Kiểm thử lựa chọn import và giới hạn dữ liệu nguồn.

use super::parser;

/// Reject a role assignment when its source role is not in the discovered registry.
/// Từ chối gán role không tồn tại trong registry đã phát hiện.
#[test]
fn parser_rejects_unsupported_payloads() {
    assert!(parser::booleans("O:1:\"X\":0:{}").is_err());
    assert!(parser::booleans("a:1:{s:3:\"foo\";s:3:\"bar\";}").is_err());
}

/// Accept a normal WordPress capability map and preserve false values.
/// Chấp nhận capability map chuẩn và giữ nguyên giá trị false.
#[test]
fn parser_preserves_boolean_capabilities() {
    let values =
        parser::booleans("a:2:{s:13:\"administrator\";b:1;s:10:\"edit_posts\";b:0;}").unwrap();
    assert_eq!(values.get("administrator"), Some(&true));
    assert_eq!(values.get("edit_posts"), Some(&false));
}

use super::*;
use crate::infrastructure::database::migration::run_migrations;

struct Fixture {
    admin: MySqlPool,
    source: MySqlPool,
    writer: MySqlPool,
    target: MySqlPool,
    source_name: String,
    target_name: String,
    reader: String,
}

impl Fixture {
    /// Create uniquely named isolated databases; never use application DATABASE_URL.
    /// Tạo database kiểm thử riêng; không lấy cấu hình database đang dùng của ứng dụng.
    async fn new() -> Self {
        let url = std::env::var("WEBSHOP_IMPORT_TEST_ADMIN_URL")
            .expect("set an isolated MariaDB administrator URL explicitly");
        let admin = MySqlPoolOptions::new()
            .max_connections(3)
            .connect(&url)
            .await
            .unwrap();
        let id = &Uuid::new_v4().simple().to_string()[..12];
        let source_name = format!("wp_fixture_{id}");
        let target_name = format!("shop_fixture_{id}");
        let reader = format!("reader_{id}");
        for name in [&source_name, &target_name] {
            sqlx::query(&format!(
                "CREATE DATABASE `{name}` CHARACTER SET utf8mb4 COLLATE utf8mb4_unicode_ci"
            ))
            .execute(&admin)
            .await
            .unwrap();
        }
        let options: MySqlConnectOptions = url.parse().unwrap();
        let writer = MySqlPoolOptions::new()
            .max_connections(2)
            .connect_with(options.clone().database(&source_name))
            .await
            .unwrap();
        let target = MySqlPoolOptions::new()
            .max_connections(2)
            .connect_with(options.clone().database(&target_name))
            .await
            .unwrap();
        run_migrations(&target).await.unwrap();
        sqlx::query(&format!(
            "CREATE USER '{reader}'@'%' IDENTIFIED BY 'fixture-only-password'"
        ))
        .execute(&admin)
        .await
        .unwrap();
        sqlx::query(&format!(
            "GRANT SELECT ON `{source_name}`.* TO '{reader}'@'%'"
        ))
        .execute(&admin)
        .await
        .unwrap();
        let source = MySqlPoolOptions::new()
            .max_connections(1)
            .connect_with(
                options
                    .database(&source_name)
                    .username(&reader)
                    .password("fixture-only-password"),
            )
            .await
            .unwrap();
        sqlx::raw_sql("CREATE TABLE shop_users (ID BIGINT UNSIGNED PRIMARY KEY, user_login VARCHAR(100) NOT NULL, user_email VARCHAR(191) NOT NULL, user_pass VARCHAR(255) NOT NULL, user_nicename VARCHAR(200) NOT NULL DEFAULT '', user_url VARCHAR(500) NOT NULL DEFAULT '', user_registered DATETIME NOT NULL, user_status INT NOT NULL DEFAULT 0, display_name VARCHAR(250) NOT NULL DEFAULT '') ENGINE=InnoDB; CREATE TABLE shop_usermeta (umeta_id BIGINT UNSIGNED PRIMARY KEY,user_id BIGINT UNSIGNED NOT NULL,meta_key VARCHAR(255) NULL,meta_value LONGTEXT NULL) ENGINE=InnoDB; CREATE TABLE shop_options (option_id BIGINT UNSIGNED PRIMARY KEY AUTO_INCREMENT,option_name VARCHAR(191),option_value LONGTEXT) ENGINE=InnoDB;")
            .execute(&writer).await.unwrap();
        sqlx::query("INSERT INTO shop_users (ID,user_login,user_email,user_pass,user_registered,display_name) VALUES (25,'wp.alice','alice@example.test',?,'2020-04-05 12:30:00','Alice')")
            .bind("$P$BgUdq1RzEBYd9Tm/uZC7mz/l5F.x4N1").execute(&writer).await.unwrap();
        sqlx::raw_sql("INSERT INTO shop_usermeta VALUES (1,25,'first_name','Alice'),(2,25,'first_name','Another name'),(3,25,'shop_capabilities','a:2:{s:13:\"administrator\";b:1;s:10:\"edit_posts\";b:0;}'),(4,25,'plugin_value','O:1:\"X\":0:{}'),(5,25,NULL,NULL),(6,25,'empty_value','');")
            .execute(&writer).await.unwrap();
        sqlx::query("INSERT INTO shop_options(option_name,option_value) VALUES('shop_user_roles',?)")
            .bind("a:1:{s:13:\"administrator\";a:2:{s:4:\"name\";s:13:\"Administrator\";s:12:\"capabilities\";a:1:{s:10:\"edit_posts\";b:1;}}}").execute(&writer).await.unwrap();
        Self {
            admin,
            source,
            writer,
            target,
            source_name,
            target_name,
            reader,
        }
    }

    /// Remove only fixture databases/accounts created by this instance.
    /// Chỉ xóa database và tài khoản fixture do test này tạo.
    async fn cleanup(self) {
        self.source.close().await;
        self.writer.close().await;
        self.target.close().await;
        for name in [&self.source_name, &self.target_name] {
            sqlx::query(&format!("DROP DATABASE `{name}`"))
                .execute(&self.admin)
                .await
                .unwrap();
        }
        sqlx::query(&format!("DROP USER '{}'@'%'", self.reader))
            .execute(&self.admin)
            .await
            .unwrap();
        self.admin.close().await;
    }

    /// Select all identity tables with an explicit administrator-to-admin policy.
    /// Chọn bảng identity và ánh xạ admin tường minh cho fixture.
    fn plan(&self) -> Selection {
        selection(
            &[
                "shop_users:users->users".into(),
                "shop_usermeta:usermeta->user_metadata".into(),
                "shop_options:roles->roles".into(),
            ],
            &["administrator=admin".into()],
            None,
        )
        .unwrap()
    }
}

/// Check role mapping, duplicate metadata, raw NULLs, idempotency and a real legacy login upgrade.
/// Kiểm tra ánh xạ, metadata trùng/NULL, chạy lại và đăng nhập thực tế nâng cấp hash.
#[tokio::test]
#[ignore = "requires WEBSHOP_IMPORT_TEST_ADMIN_URL pointing to an isolated MariaDB instance"]
async fn mariadb_atomic_import_and_password_handoff() {
    let fixture = Fixture::new().await;
    assert!(
        sqlx::query("UPDATE shop_users SET user_status=1")
            .execute(&fixture.source)
            .await
            .is_err()
    );
    let plan = fixture.plan();
    let rehearsal = transfer(
        &fixture.source,
        &fixture.target,
        &plan,
        "fixture",
        "shop_",
        1,
        true,
    )
    .await
    .unwrap();
    assert_eq!(
        (rehearsal.users_inserted, rehearsal.metadata_inserted),
        (1, 6)
    );
    let total: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM users")
        .fetch_one(&fixture.target)
        .await
        .unwrap();
    assert_eq!(total, 0);
    let first = transfer(
        &fixture.source,
        &fixture.target,
        &plan,
        "fixture",
        "shop_",
        2,
        false,
    )
    .await
    .unwrap();
    assert_eq!((first.users_inserted, first.metadata_inserted), (1, 6));
    let (id, hash, active): (u64, String, bool) =
        sqlx::query_as("SELECT id,password_hash,is_active FROM users WHERE username='wp.alice'")
            .fetch_one(&fixture.target)
            .await
            .unwrap();
    assert_ne!(id, 25);
    assert_eq!(hash, "$P$BgUdq1RzEBYd9Tm/uZC7mz/l5F.x4N1");
    assert!(!active);
    let name: String = sqlx::query_scalar("SELECT first_name FROM user_profiles WHERE user_id=?")
        .bind(id)
        .fetch_one(&fixture.target)
        .await
        .unwrap();
    assert_eq!(name, "Alice");
    let roles: Vec<String> = sqlx::query_scalar("SELECT role_key FROM roles JOIN user_roles ON roles.id=user_roles.role_id WHERE user_id=? ORDER BY role_key").bind(id).fetch_all(&fixture.target).await.unwrap();
    assert_eq!(roles, vec!["admin", "user"]);
    let deny: bool = sqlx::query_scalar("SELECT capability_value FROM user_capabilities WHERE user_id=? AND capability_key='edit_posts'").bind(id).fetch_one(&fixture.target).await.unwrap();
    assert!(!deny);
    let raw: (Option<String>, Option<String>) =
        sqlx::query_as("SELECT meta_key,meta_value FROM user_metadata WHERE source_meta_id=5")
            .fetch_one(&fixture.target)
            .await
            .unwrap();
    assert_eq!(raw, (None, None));
    let again = transfer(
        &fixture.source,
        &fixture.target,
        &plan,
        "fixture",
        "shop_",
        1,
        false,
    )
    .await
    .unwrap();
    assert_eq!(
        (
            again.users_inserted,
            again.users_existing,
            again.metadata_inserted,
            again.metadata_existing
        ),
        (0, 1, 0, 6)
    );
    use crate::{
        config::AuthSettings,
        modules::auth::{dto::LoginRequest, service::AuthService},
    };
    let service = AuthService::new(
        fixture.target.clone(),
        AuthSettings {
            jwt_secret: "test-secret-at-least-thirty-two-bytes-long".into(),
            jwt_issuer: "fixture".into(),
            jwt_audience: "fixture".into(),
            access_token_ttl_secs: 900,
            refresh_token_ttl_secs: 3600,
        },
    );
    let login = LoginRequest {
        username: "wp.alice".into(),
        password: "development".into(),
    };
    assert!(service.login(&login).await.is_err());
    sqlx::query("UPDATE users SET is_active=TRUE WHERE id=?")
        .bind(id)
        .execute(&fixture.target)
        .await
        .unwrap();
    assert!(service.login(&login).await.is_ok());
    let upgraded: String = sqlx::query_scalar("SELECT password_hash FROM users WHERE id=?")
        .bind(id)
        .fetch_one(&fixture.target)
        .await
        .unwrap();
    assert!(upgraded.starts_with("$argon2id$"));
    let again = transfer(
        &fixture.source,
        &fixture.target,
        &plan,
        "fixture",
        "shop_",
        2,
        false,
    )
    .await
    .unwrap();
    assert_eq!(again.users_existing, 1);
    let unchanged: String = sqlx::query_scalar("SELECT user_pass FROM shop_users WHERE ID=25")
        .fetch_one(&fixture.writer)
        .await
        .unwrap();
    assert_eq!(unchanged, hash);
    fixture.cleanup().await;
}

/// Roll back users, profiles, receipts and metadata when a later metadata batch is malformed.
/// Rollback toàn bộ user/profile/receipt khi metadata batch sau bị lỗi.
#[tokio::test]
#[ignore = "requires isolated MariaDB"]
async fn mariadb_late_failure_rolls_back_and_retry_succeeds() {
    let fixture = Fixture::new().await;
    sqlx::query("UPDATE shop_usermeta SET meta_value='O:1:\"X\":0:{}' WHERE umeta_id=3")
        .execute(&fixture.writer)
        .await
        .unwrap();
    let error = transfer(
        &fixture.source,
        &fixture.target,
        &fixture.plan(),
        "fixture",
        "shop_",
        1,
        false,
    )
    .await
    .unwrap_err();
    assert!(error.to_string().contains("source ID 3"));
    for table in [
        "users",
        "user_profiles",
        "legacy_id_mappings",
        "user_metadata",
        "wordpress_import_runs",
    ] {
        let count: i64 = sqlx::query_scalar(&format!("SELECT COUNT(*) FROM {table}"))
            .fetch_one(&fixture.target)
            .await
            .unwrap();
        assert_eq!(count, 0, "{table}");
    }
    sqlx::query(
        "UPDATE shop_usermeta SET meta_value='a:1:{s:13:\"administrator\";b:1;}' WHERE umeta_id=3",
    )
    .execute(&fixture.writer)
    .await
    .unwrap();
    transfer(
        &fixture.source,
        &fixture.target,
        &fixture.plan(),
        "fixture",
        "shop_",
        1,
        false,
    )
    .await
    .unwrap();
    fixture.cleanup().await;
}

/// Refuse account collisions, orphan rows and concurrent target imports without partial commits.
/// Từ chối tài khoản trùng, metadata mồ côi và import đồng thời, không commit một phần.
#[tokio::test]
#[ignore = "requires isolated MariaDB"]
async fn mariadb_conflicts_and_import_lock() {
    let fixture = Fixture::new().await;
    sqlx::query("INSERT INTO shop_users SELECT 26,'other','alice@example.test',user_pass,user_nicename,user_url,user_registered,user_status,display_name FROM shop_users WHERE ID=25").execute(&fixture.writer).await.unwrap();
    assert!(
        transfer(
            &fixture.source,
            &fixture.target,
            &fixture.plan(),
            "fixture",
            "shop_",
            1,
            false
        )
        .await
        .is_err()
    );
    assert_eq!(
        sqlx::query_scalar::<_, i64>("SELECT COUNT(*) FROM users")
            .fetch_one(&fixture.target)
            .await
            .unwrap(),
        0
    );
    sqlx::query("DELETE FROM shop_users WHERE ID=26")
        .execute(&fixture.writer)
        .await
        .unwrap();
    sqlx::query("INSERT INTO shop_usermeta VALUES(7,999,'orphan','private')")
        .execute(&fixture.writer)
        .await
        .unwrap();
    assert!(
        transfer(
            &fixture.source,
            &fixture.target,
            &fixture.plan(),
            "fixture",
            "shop_",
            1,
            false
        )
        .await
        .is_err()
    );
    sqlx::query("DELETE FROM shop_usermeta WHERE umeta_id=7")
        .execute(&fixture.writer)
        .await
        .unwrap();
    let mut blocker = fixture.target.acquire().await.unwrap();
    let lock = format!(
        "wp-identity:{}",
        &fingerprint(&fixture.target_name).unwrap()[..48]
    );
    sqlx::query("SELECT GET_LOCK(?,0)")
        .bind(&lock)
        .execute(&mut *blocker)
        .await
        .unwrap();
    assert!(
        transfer(
            &fixture.source,
            &fixture.target,
            &fixture.plan(),
            "fixture",
            "shop_",
            1,
            false
        )
        .await
        .unwrap_err()
        .to_string()
        .contains("lock")
    );
    sqlx::query("SELECT RELEASE_LOCK(?)")
        .bind(&lock)
        .execute(&mut *blocker)
        .await
        .unwrap();
    drop(blocker);
    fixture.cleanup().await;
}

/// Import users first, then only usermeta through existing source ID mappings.
/// Import riêng user, sau đó chỉ usermeta dựa trên mapping có sẵn.
#[tokio::test]
#[ignore = "requires isolated MariaDB"]
async fn mariadb_metadata_only_and_source_drift() {
    let fixture = Fixture::new().await;
    let users = selection(&["shop_users:users->users".into()], &[], None).unwrap();
    transfer(
        &fixture.source,
        &fixture.target,
        &users,
        "fixture",
        "shop_",
        1,
        false,
    )
    .await
    .unwrap();
    let metadata = selection(
        &[
            "shop_usermeta:usermeta->user_metadata".into(),
            "shop_options:roles->roles".into(),
        ],
        &["administrator=-".into()],
        Some("shop_users".into()),
    )
    .unwrap();
    transfer(
        &fixture.source,
        &fixture.target,
        &metadata,
        "fixture",
        "shop_",
        1,
        false,
    )
    .await
    .unwrap();
    let admin_count:i64=sqlx::query_scalar("SELECT COUNT(*) FROM user_roles JOIN roles ON roles.id=user_roles.role_id WHERE role_key='admin'").fetch_one(&fixture.target).await.unwrap();
    assert_eq!(admin_count, 0);
    sqlx::query("UPDATE shop_users SET display_name='Source changed' WHERE ID=25")
        .execute(&fixture.writer)
        .await
        .unwrap();
    assert!(
        transfer(
            &fixture.source,
            &fixture.target,
            &fixture.plan(),
            "fixture",
            "shop_",
            1,
            false
        )
        .await
        .unwrap_err()
        .to_string()
        .contains("source row changed")
    );
    fixture.cleanup().await;
}

/// Enforce explicit table mappings and reject SQL identifiers or role mappings outside the contract.
/// Kiểm tra bảng tường minh, từ chối SQL injection và role-map ngoài cấu hình.
#[test]
fn validates_cli_mapping_contract() {
    assert!(selection(&[], &[], None).is_err());
    assert!(selection(&["shop_users;DROP:users->users".into()], &[], None).is_err());
    assert!(selection(&["shop_users:users->orders".into()], &[], None).is_err());
    assert!(selection(&["shop_usermeta:usermeta->user_metadata".into()], &[], None).is_err());
    assert!(validate_options("fixture", "shop_", 0).is_err());
    assert!(validate_options("fixture", "shop_", 5001).is_err());
}

/// Validate retired migration checksums without executing their privileged SQL on new databases.
/// Kiểm tra checksum migration cũ và không chạy SQL cấp quyền/reset password ở database mới.
#[tokio::test]
#[ignore = "requires isolated MariaDB"]
async fn mariadb_retired_history_is_validated_without_replaying() {
    let fixture = Fixture::new().await;
    let worker:i64=sqlx::query_scalar("SELECT COUNT(*) FROM information_schema.tables WHERE TABLE_SCHEMA=DATABASE() AND TABLE_NAME='project_workers'").fetch_one(&fixture.target).await.unwrap();
    assert_eq!(worker, 0);
    let old_sql = include_str!(
        "../../../../migration-history/20261127000200_reset_tien_lavan_password.up.sql"
    );
    let checksum = sha2::Sha384::digest(old_sql.as_bytes()).to_vec();
    sqlx::query("INSERT INTO users (id,username,email,password_hash) VALUES (43,'tien.lavan','fixture@example.test','unchanged-fixture-value')").execute(&fixture.target).await.unwrap();
    sqlx::query("INSERT INTO _sqlx_migrations(version,description,success,checksum,execution_time) VALUES(20261127000200,'retired password reset',TRUE,?,1)").bind(&checksum).execute(&fixture.target).await.unwrap();
    run_migrations(&fixture.target).await.unwrap();
    let password: String = sqlx::query_scalar("SELECT password_hash FROM users WHERE id=43")
        .fetch_one(&fixture.target)
        .await
        .unwrap();
    assert_eq!(password, "unchanged-fixture-value");
    sqlx::query(
        "UPDATE _sqlx_migrations SET checksum=UNHEX(REPEAT('00',48)) WHERE version=20261127000200",
    )
    .execute(&fixture.target)
    .await
    .unwrap();
    assert!(matches!(
        run_migrations(&fixture.target).await,
        Err(sqlx::migrate::MigrateError::VersionMismatch(20261127000200))
    ));
    fixture.cleanup().await;
}
