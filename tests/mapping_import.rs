//! Exercise mapping provenance, immutable reruns and user ownership on disposable MariaDB only.
//! The explicit fixture port/account never reads project or production environment credentials.

use sqlx::{MySqlPool, mysql::MySqlConnectOptions};
use webshop::{
    infrastructure::database::migration::run_migrations,
    modules::migration::{
        MigrationModule, MigrationOrchestrator,
        importer::{common, users::import_users},
        policy::{self, ValidationState},
        registry,
        source::{WordPressSource, WordPressSourceConfig},
    },
};

/// Create a minimal WordPress source containing distinct usernames sharing the same email.
async fn source_fixture(pool: &MySqlPool) {
    sqlx::raw_sql("CREATE TABLE wp_users(ID BIGINT UNSIGNED PRIMARY KEY,user_login VARCHAR(100),user_email VARCHAR(191),user_pass VARCHAR(255),user_registered DATETIME,user_status INT,display_name VARCHAR(255),user_nicename VARCHAR(200),user_url VARCHAR(255));
        CREATE TABLE wp_usermeta(umeta_id BIGINT UNSIGNED AUTO_INCREMENT PRIMARY KEY,user_id BIGINT UNSIGNED,meta_key VARCHAR(255),meta_value LONGTEXT);
        INSERT INTO wp_users VALUES
          (1,'first','shared@example.test','fixture-only','2025-01-01',0,'First','first',''),
          (2,'second','shared@example.test','fixture-only','2025-01-01',0,'Second','second','');
        INSERT INTO wp_usermeta(user_id,meta_key,meta_value) VALUES
          (1,'first_name','First'),(1,'billing_city','City'),(2,'shipping_phone','123');")
        .execute(pool).await.unwrap();
}

/// Connect to the isolated fixture source without deriving identity from credentials.
async fn source(port: u16, database: &str) -> WordPressSource {
    WordPressSource::connect(WordPressSourceConfig {
        host: "127.0.0.1".into(),
        port,
        database: database.into(),
        user: "mapping_test".into(),
        password: "mapping-test-only".into(),
        prefix: "wp_".into(),
    })
    .await
    .unwrap()
}

/// Assert actual schema coverage, zero-write preflight, rerun stability and explicit identity isolation.
#[tokio::test]
#[ignore = "requires disposable MariaDB MAPPING_TEST_PORT and mapping_test fixture account"]
async fn mapping_identity_and_user_ownership() {
    let port: u16 = std::env::var("MAPPING_TEST_PORT")
        .expect("explicit disposable port")
        .parse()
        .unwrap();
    assert_ne!(
        port, 3306,
        "never use the default database server for this test"
    );
    let options = MySqlConnectOptions::new()
        .host("127.0.0.1")
        .port(port)
        .username("mapping_test")
        .password("mapping-test-only");
    let admin = MySqlPool::connect_with(options.clone().database("mysql"))
        .await
        .unwrap();
    let suffix = uuid::Uuid::new_v4().simple().to_string();
    let databases: Vec<_> = ["target", "source", "copy"]
        .into_iter()
        .map(|name| format!("mapping_test_{name}_{suffix}"))
        .collect();
    let mut pools = Vec::new();
    for database in &databases {
        sqlx::query(&format!(
            "CREATE DATABASE `{database}` CHARACTER SET utf8mb4 COLLATE utf8mb4_unicode_ci"
        ))
        .execute(&admin)
        .await
        .unwrap();
        pools.push(
            MySqlPool::connect_with(options.clone().database(database))
                .await
                .unwrap(),
        );
    }
    let target = &pools[0];
    run_migrations(target).await.unwrap();
    let registry = registry::load().unwrap();
    registry
        .validate_target(target, &registry.tables.iter().collect::<Vec<_>>())
        .await
        .unwrap();
    source_fixture(&pools[1]).await;
    source_fixture(&pools[2]).await;
    let original = source(port, &databases[1]).await;
    let copied = source(port, &databases[2]).await;
    assert_ne!(original.identity(), copied.identity());
    let orchestrator = MigrationOrchestrator::new(target.clone());
    let before = orchestrator
        .run(&original, MigrationModule::Users, false)
        .await
        .unwrap();
    assert_eq!(before.checked, 2);
    for table in [
        "users",
        "user_profiles",
        "user_addresses",
        "migration_entity_maps",
        "migration_meta_audits",
    ] {
        assert_eq!(
            sqlx::query_scalar::<_, i64>(&format!("SELECT COUNT(*) FROM {table}"))
                .fetch_one(target)
                .await
                .unwrap(),
            0
        );
    }
    let first = orchestrator
        .run(&original, MigrationModule::Users, true)
        .await
        .unwrap();
    assert_eq!(first.inserted, 2);
    assert_eq!(
        sqlx::query_scalar::<_, i64>(
            "SELECT COUNT(*) FROM users WHERE email='shared@example.test'"
        )
        .fetch_one(target)
        .await
        .unwrap(),
        2
    );
    let maps: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM migration_entity_maps")
        .fetch_one(target)
        .await
        .unwrap();
    let second = orchestrator
        .run(&original, MigrationModule::Users, true)
        .await
        .unwrap();
    assert_eq!(second.existing, 2);
    assert_eq!(
        sqlx::query_scalar::<_, i64>("SELECT COUNT(*) FROM migration_entity_maps")
            .fetch_one(target)
            .await
            .unwrap(),
        maps
    );
    assert_eq!(
        sqlx::query_scalar::<_, i64>("SELECT COUNT(*) FROM user_addresses")
            .fetch_one(target)
            .await
            .unwrap(),
        2
    );

    // A copied database cannot silently adopt accounts or mappings from the original source.
    let error = import_users(&copied, target, false).await.unwrap_err();
    assert!(error.contains("target username collision"), "{error}");
    assert_eq!(policy::validation_state(&error), ValidationState::Invalid);
    assert_eq!(
        sqlx::query_scalar::<_, i64>(
            "SELECT COUNT(*) FROM migration_entity_maps WHERE source_system=?"
        )
        .bind(copied.identity())
        .fetch_one(target)
        .await
        .unwrap(),
        0
    );

    let uid: u64 = sqlx::query_scalar("SELECT id FROM users WHERE username='first'")
        .fetch_one(target)
        .await
        .unwrap();
    sqlx::query("UPDATE user_profiles SET full_name='Edited in Webshop' WHERE user_id=?")
        .bind(uid)
        .execute(target)
        .await
        .unwrap();
    let error = import_users(&original, target, true).await.unwrap_err();
    assert!(error.contains("user_profiles.full_name"), "{error}");
    assert_eq!(
        sqlx::query_scalar::<_, String>("SELECT full_name FROM user_profiles WHERE user_id=?")
            .bind(uid)
            .fetch_one(target)
            .await
            .unwrap(),
        "Edited in Webshop"
    );
    sqlx::query("UPDATE user_profiles SET full_name='First' WHERE user_id=?")
        .bind(uid)
        .execute(target)
        .await
        .unwrap();
    sqlx::query("UPDATE wp_usermeta SET meta_value='Changed source name' WHERE user_id=1 AND meta_key='first_name'").execute(&pools[1]).await.unwrap();
    assert!(
        import_users(&original, target, false)
            .await
            .unwrap_err()
            .contains("source changed")
    );
    sqlx::query(
        "UPDATE wp_usermeta SET meta_value='First' WHERE user_id=1 AND meta_key='first_name'",
    )
    .execute(&pools[1])
    .await
    .unwrap();

    // Collation-aware source duplicates must fail even during zero-write preflight.
    sqlx::query("UPDATE wp_users SET user_login='FIRST' WHERE ID=2")
        .execute(&pools[1])
        .await
        .unwrap();
    assert!(
        import_users(&original, target, false)
            .await
            .unwrap_err()
            .contains("duplicate source username")
    );
    sqlx::query("UPDATE wp_users SET user_login='second' WHERE ID=2")
        .execute(&pools[1])
        .await
        .unwrap();

    // A later collision rolls back users, profiles and mappings created earlier in the module.
    sqlx::query("INSERT INTO users(username,email,password_hash) VALUES ('reserved','shared@example.test','fixture-only')").execute(target).await.unwrap();
    sqlx::raw_sql("INSERT INTO wp_users VALUES
        (3,'third','shared@example.test','fixture-only','2025-01-01',0,'Third','third',''),
        (4,'reserved','shared@example.test','fixture-only','2025-01-01',0,'Reserved','reserved','');").execute(&pools[1]).await.unwrap();
    assert!(
        import_users(&original, target, true)
            .await
            .unwrap_err()
            .contains("target username collision")
    );
    assert_eq!(
        sqlx::query_scalar::<_, i64>("SELECT COUNT(*) FROM users WHERE username='third'")
            .fetch_one(target)
            .await
            .unwrap(),
        0
    );
    assert_eq!(
        sqlx::query_scalar::<_, i64>("SELECT COUNT(*) FROM migration_entity_maps")
            .fetch_one(target)
            .await
            .unwrap(),
        maps
    );
    assert_eq!(
        sqlx::query_scalar::<_, i64>("SELECT COUNT(*) FROM user_profiles")
            .fetch_one(target)
            .await
            .unwrap(),
        2
    );
    assert_eq!(
        sqlx::query_scalar::<_, i64>("SELECT COUNT(*) FROM wp_users")
            .fetch_one(&pools[1])
            .await
            .unwrap(),
        4
    );
    sqlx::query("DELETE FROM wp_users WHERE ID IN(3,4)")
        .execute(&pools[1])
        .await
        .unwrap();

    sqlx::query("DELETE FROM wp_usermeta WHERE user_id=1 AND meta_key='billing_city'")
        .execute(&pools[1])
        .await
        .unwrap();
    assert!(
        import_users(&original, target, false)
            .await
            .unwrap_err()
            .contains("mapped billing address is now absent")
    );
    sqlx::query(
        "INSERT INTO wp_usermeta(user_id,meta_key,meta_value) VALUES (1,'billing_city','City')",
    )
    .execute(&pools[1])
    .await
    .unwrap();

    // Legacy address backfill must not pick one of multiple candidate addresses.
    sqlx::query("DELETE FROM migration_entity_maps WHERE source_system=? AND source_entity_type='user_address_billing_v1'").bind(original.identity()).execute(target).await.unwrap();
    sqlx::query("INSERT INTO user_addresses(user_id,address_type) VALUES (?,'billing')")
        .bind(uid)
        .execute(target)
        .await
        .unwrap();
    assert!(
        import_users(&original, target, false)
            .await
            .unwrap_err()
            .contains("ambiguous legacy billing addresses")
    );

    let mut tx = target.begin().await.unwrap();
    let error = common::resolve(&mut tx, original.identity(), "users", 999, "users")
        .await
        .unwrap_err();
    assert_eq!(
        policy::validation_state(&error),
        ValidationState::PendingPrerequisite
    );
    assert!(
        common::save(
            &mut tx,
            original.identity(),
            "users",
            999,
            "users",
            999999,
            &"a".repeat(64),
            "fixture"
        )
        .await
        .unwrap_err()
        .contains("dangling_target")
    );
    sqlx::query("INSERT INTO migration_entity_maps(source_system,source_entity_type,source_entity_id,target_entity_type,target_entity_id,source_fingerprint,run_id) VALUES (?,'users','999','users',999999,?,'fixture')").bind(original.identity()).bind("a".repeat(64)).execute(&mut *tx).await.unwrap();
    let error = common::resolve(&mut tx, original.identity(), "users", 999, "users")
        .await
        .unwrap_err();
    assert!(error.contains("dangling_target"));
    assert_eq!(policy::validation_state(&error), ValidationState::Invalid);
    sqlx::query(
        "UPDATE migration_entity_maps SET target_entity_type='posts' WHERE source_entity_id='999'",
    )
    .execute(&mut *tx)
    .await
    .unwrap();
    assert!(
        common::resolve(&mut tx, original.identity(), "users", 999, "users")
            .await
            .unwrap_err()
            .contains("mapping_conflict")
    );
    tx.rollback().await.unwrap();
    assert_eq!(
        sqlx::query_scalar::<_, String>("SELECT user_login FROM wp_users WHERE ID=1")
            .fetch_one(&pools[1])
            .await
            .unwrap(),
        "first"
    );
    original.pool().close().await;
    copied.pool().close().await;
    for pool in pools {
        pool.close().await;
    }
    for database in databases {
        sqlx::query(&format!("DROP DATABASE `{database}`"))
            .execute(&admin)
            .await
            .unwrap();
    }
    admin.close().await;
}
