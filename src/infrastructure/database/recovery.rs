//! MariaDB migration runner with checksum-bound, statement-level schema checkpoints.
//! Runs DDL in autocommit mode and resumes only verified states without deleting site data.

use serde::Deserialize;
use sqlx::{
    MySqlConnection, MySqlPool, Row,
    migrate::{Migrate, MigrateError, Migrator},
};
use std::{
    collections::{BTreeMap, BTreeSet},
    time::Instant,
};

/// Reviewed migration statements and reference schemas generated on disposable MariaDB.
#[derive(Deserialize)]
struct Plan {
    checksum: String,
    steps: Vec<Step>,
}

/// One atomic DDL operation or explicitly reviewed, repeatable role/permission seed.
#[derive(Deserialize)]
struct Step {
    table: Option<String>,
    sql: String,
    before: Option<String>,
    after: Option<String>,
    repeatable: bool,
}

/// Report a version-specific conflict without printing row data or credentials.
fn conflict(version: i64, detail: impl std::fmt::Display) -> MigrateError {
    MigrateError::Source(Box::new(std::io::Error::other(format!(
        "migration {version}: {detail}; data and SQLx history preserved"
    ))))
}

/// Load compiled reference checkpoints; these are covered by the signed release binaries.
fn plans() -> Result<BTreeMap<i64, Plan>, MigrateError> {
    serde_json::from_str(include_str!(
        "../../../migration-history/schema-checkpoints.json"
    ))
    .map_err(|e| conflict(0, format!("invalid compiled checkpoint catalog: {e}")))
}

/// Ignore only the table's mutable AUTO_INCREMENT counter, retaining all schema definitions.
fn canonical_schema(create: &str) -> String {
    let Some((body, options)) = create.rsplit_once(") ENGINE=") else {
        return create.to_owned();
    };
    let options = options
        .split(' ')
        .filter(|part| !part.starts_with("AUTO_INCREMENT="))
        .collect::<Vec<_>>()
        .join(" ");
    format!("{body}) ENGINE={options}")
}

/// Read the full table schema and refuse automatic mutation when custom triggers are present.
async fn schema(
    connection: &mut MySqlConnection,
    table: &str,
) -> Result<Option<String>, MigrateError> {
    if !table.bytes().all(|c| c.is_ascii_lowercase() || c == b'_') {
        return Err(conflict(
            0,
            "invalid table identifier in checkpoint catalog",
        ));
    }
    let exists: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM information_schema.tables WHERE table_schema=DATABASE() AND table_name=?")
        .bind(table).fetch_one(&mut *connection).await?;
    if exists == 0 {
        return Ok(None);
    }
    let triggers: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM information_schema.triggers WHERE trigger_schema=DATABASE() AND event_object_table=?")
        .bind(table).fetch_one(&mut *connection).await?;
    if triggers != 0 {
        return Err(conflict(
            0,
            format!("custom triggers on {table} require review"),
        ));
    }
    let row = sqlx::query(&format!("SHOW CREATE TABLE `{table}`"))
        .fetch_one(connection)
        .await?;
    Ok(Some(canonical_schema(&row.try_get::<String, _>(1)?)))
}

/// Locate completed statement prefixes independently for every table before any mutation.
/// A divergent column, index, foreign key, check, engine or collation blocks replay.
async fn completed_steps(
    connection: &mut MySqlConnection,
    version: i64,
    plan: &Plan,
) -> Result<BTreeSet<usize>, MigrateError> {
    let mut completed = BTreeSet::new();
    let tables: BTreeSet<_> = plan
        .steps
        .iter()
        .filter_map(|s| s.table.as_deref())
        .collect();
    for table in tables {
        let actual = schema(connection, table).await?;
        let steps: Vec<_> = plan
            .steps
            .iter()
            .enumerate()
            .filter(|(_, s)| s.table.as_deref() == Some(table))
            .collect();
        let position = steps.iter().rposition(|(_, s)| s.after == actual);
        if let Some(position) = position {
            for (index, _) in &steps[..=position] {
                completed.insert(*index);
            }
        } else if actual != steps[0].1.before {
            return Err(conflict(
                version,
                format!(
                    "schema of {table} matches no reviewed checkpoint; automatic repair refused"
                ),
            ));
        }
    }
    Ok(completed)
}

/// Validate all applied history before allowing recovery, including missing/checksum/profile conflicts.
async fn history(
    connection: &mut MySqlConnection,
    migrator: &Migrator,
) -> Result<BTreeMap<i64, bool>, MigrateError> {
    let rows =
        sqlx::query("SELECT version,checksum,success FROM _sqlx_migrations ORDER BY version")
            .fetch_all(connection)
            .await?;
    let mut applied = BTreeMap::new();
    for row in rows {
        let version: i64 = row.try_get("version")?;
        let checksum: Vec<u8> = row.try_get("checksum")?;
        let found = migrator
            .iter()
            .find(|m| m.version == version && m.migration_type.is_up_migration())
            .ok_or(MigrateError::VersionMissing(version))?;
        let success: bool = row.try_get("success")?;
        let repairable_attribute_failure = version == 20261215004300
            && !success
            && checksum
                .iter()
                .map(|byte| format!("{byte:02x}"))
                .collect::<String>()
                == "72cc8caf25078740c5938b3fde36936eebbacb0e70f24a271fbf0d181e020e2c0644d1fac783db8e74da448348fa9513";
        if checksum.as_slice() != found.checksum.as_ref() && !repairable_attribute_failure {
            return Err(MigrateError::VersionMismatch(version));
        }
        // A failed migration may be resumed with a corrected reviewed script. The
        // schema checkpoint runner below must still prove every completed step.
        applied.insert(version, success);
    }
    if let Some((&dirty, _)) = applied.iter().find(|(_, success)| !**success) {
        if applied
            .range((std::ops::Bound::Excluded(dirty), std::ops::Bound::Unbounded))
            .any(|(_, success)| *success)
        {
            return Err(conflict(
                dirty,
                "completed later migrations prevent safe schema checkpoint recovery",
            ));
        }
    }
    Ok(applied)
}

/// Apply or resume reviewed migration steps with durable SQLx history and no DDL transaction wrapper.
async fn run_locked(
    connection: &mut MySqlConnection,
    migrator: &Migrator,
) -> Result<(), MigrateError> {
    let plans = plans()?;
    let applied = history(connection, migrator).await?;
    for migration in migrator
        .iter()
        .filter(|m| m.migration_type.is_up_migration())
    {
        if applied.get(&migration.version) == Some(&true) {
            continue;
        }
        let version = migration.version;
        let plan = plans
            .get(&version)
            .ok_or_else(|| conflict(version, "no reviewed statement checkpoint plan"))?;
        let expected: String = migration
            .checksum
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect();
        if expected != plan.checksum {
            return Err(MigrateError::VersionMismatch(version));
        }
        if plan
            .steps
            .iter()
            .any(|step| step.table.is_none() && step.sql.starts_with("INSERT"))
        {
            let triggers: i64 = sqlx::query_scalar(
                "SELECT COUNT(*) FROM information_schema.triggers WHERE trigger_schema=DATABASE()",
            )
            .fetch_one(&mut *connection)
            .await?;
            if triggers != 0 {
                return Err(conflict(
                    version,
                    "custom triggers prevent automatic seed replay",
                ));
            }
        }
        // Validate every affected table before changing the schema or the dirty history entry.
        let completed = completed_steps(connection, version, plan).await?;
        if applied.get(&version) == Some(&false) {
            sqlx::query("UPDATE _sqlx_migrations SET checksum=? WHERE version=? AND success=FALSE")
                .bind(&*migration.checksum)
                .bind(version)
                .execute(&mut *connection)
                .await?;
        }
        if !applied.contains_key(&version) {
            if !completed.is_empty() {
                return Err(conflict(
                    version,
                    "schema exists without its migration history; refusing adoption",
                ));
            }
            sqlx::query("INSERT INTO _sqlx_migrations(version,description,success,checksum,execution_time) VALUES(?,?,FALSE,?,-1)")
                .bind(version).bind(&*migration.description).bind(&*migration.checksum)
                .execute(&mut *connection).await?;
        }
        let start = Instant::now();
        for (index, step) in plan.steps.iter().enumerate() {
            if completed.contains(&index) {
                continue;
            }
            if let Some(table) = &step.table {
                if schema(connection, table).await? != step.before {
                    return Err(conflict(
                        version,
                        format!("schema changed before step {} on {table}", index + 1),
                    ));
                }
            } else if !step.repeatable {
                return Err(conflict(
                    version,
                    "non-repeatable data step requires review",
                ));
            }
            if let Err(error) = sqlx::raw_sql(&step.sql).execute(&mut *connection).await {
                // A reviewed data bundle may have opened a transaction; never return it to
                // the pool with partial writes or locks after a failed statement.
                if step.sql.starts_with("START TRANSACTION;") {
                    sqlx::query("ROLLBACK").execute(&mut *connection).await?;
                }
                return Err(MigrateError::ExecuteMigration(error, version));
            }
            if let Some(table) = &step.table {
                if schema(connection, table).await? != step.after {
                    return Err(conflict(
                        version,
                        format!(
                            "schema verification failed after step {} on {table}",
                            index + 1
                        ),
                    ));
                }
            }
        }
        let result = sqlx::query("UPDATE _sqlx_migrations SET success=TRUE,execution_time=? WHERE version=? AND checksum=? AND success=FALSE")
            .bind(i64::try_from(start.elapsed().as_nanos()).unwrap_or(i64::MAX))
            .bind(version).bind(&*migration.checksum).execute(&mut *connection).await?;
        if result.rows_affected() != 1 {
            return Err(conflict(
                version,
                "history completion did not update exactly one row",
            ));
        }
        tracing::info!(
            version,
            recovered = applied.contains_key(&version),
            "Verified schema migration completed"
        );
    }
    Ok(())
}

/// Hold the standard SQLx advisory lock on a dedicated autocommit connection for the whole run.
/// Closing this connection on every outcome also releases locks after errors or cancellation.
pub(super) async fn run(pool: &MySqlPool, migrator: &Migrator) -> Result<(), MigrateError> {
    let mut connection = pool.acquire().await?;
    connection.close_on_drop();
    let transaction: u64 = sqlx::query_scalar("SELECT @@in_transaction")
        .fetch_one(&mut *connection)
        .await?;
    if transaction != 0 {
        return Err(conflict(
            0,
            "migration connection already has an active transaction",
        ));
    }
    sqlx::raw_sql("SET SESSION autocommit=1; SET SESSION sql_quote_show_create=1")
        .execute(&mut *connection)
        .await?;
    connection.lock().await?;
    let result = async {
        connection.ensure_migrations_table().await?;
        run_locked(&mut connection, migrator).await
    }
    .await;
    let unlock = connection.unlock().await;
    result.and(unlock)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Open an isolated fixture schema; credentials and production socket paths are forbidden.
    async fn fixture() -> (MySqlPool, MySqlPool, String) {
        let socket = std::env::var("WEBSHOP_INSTALL_TEST_SOCKET").expect("disposable socket");
        assert!(socket.starts_with("/tmp/webshop-install-db-"));
        let options = sqlx::mysql::MySqlConnectOptions::new()
            .socket(&socket)
            .username("root");
        let admin = sqlx::mysql::MySqlPoolOptions::new()
            .max_connections(1)
            .connect_with(options.clone())
            .await
            .unwrap();
        let name = format!("recover_{}", uuid::Uuid::new_v4().simple());
        sqlx::query(&format!(
            "CREATE DATABASE `{name}` CHARACTER SET utf8mb4 COLLATE utf8mb4_unicode_ci"
        ))
        .execute(&admin)
        .await
        .unwrap();
        let pool = sqlx::mysql::MySqlPoolOptions::new()
            .max_connections(2)
            .connect_with(options.database(&name))
            .await
            .unwrap();
        (admin, pool, name)
    }

    /// Reproduce crashes before/after every reviewed DDL operation, including legacy whole-script SQL.
    /// Verify resume preserves rows and seeds, and a second resume performs no schema work.
    #[tokio::test]
    #[ignore = "Requires an explicitly configured disposable MariaDB socket"]
    async fn disposable_every_migration_checkpoint() {
        use crate::infrastructure::database::profile::{SiteProfile, migrator};
        let catalog = plans().unwrap();
        let all = migrator(SiteProfile::Shop);
        let up: Vec<_> = all
            .iter()
            .filter(|m| m.migration_type.is_up_migration())
            .collect();
        let mut cases = 0;
        for (target_index, target) in up.iter().enumerate() {
            let plan = &catalog[&target.version];
            for cut in 0..=plan.steps.len() + 1 {
                let (admin, pool, name) = fixture().await;
                let mut connection = pool.acquire().await.unwrap();
                connection.ensure_migrations_table().await.unwrap();
                // Replay original immutable scripts, as existing VPS releases did.
                for migration in &up[..target_index] {
                    sqlx::raw_sql(&migration.sql)
                        .execute(&mut *connection)
                        .await
                        .unwrap();
                    sqlx::query("INSERT INTO _sqlx_migrations(version,description,success,checksum,execution_time) VALUES(?,?,TRUE,?,1)")
                        .bind(migration.version).bind(&*migration.description).bind(&*migration.checksum).execute(&mut *connection).await.unwrap();
                }
                sqlx::query("INSERT INTO _sqlx_migrations(version,description,success,checksum,execution_time) VALUES(?,?,FALSE,?,-1)")
                    .bind(target.version).bind(&*target.description).bind(&*target.checksum).execute(&mut *connection).await.unwrap();
                if cut > plan.steps.len() {
                    sqlx::raw_sql(&target.sql)
                        .execute(&mut *connection)
                        .await
                        .unwrap();
                } else {
                    for step in &plan.steps[..cut] {
                        sqlx::raw_sql(&step.sql)
                            .execute(&mut *connection)
                            .await
                            .unwrap();
                    }
                }
                let sentinel = target_index > 1;
                if sentinel {
                    sqlx::query("INSERT INTO users(username,email,password_hash) VALUES('checkpoint_sentinel','checkpoint@example.test','unchanged_hash')")
                        .execute(&mut *connection).await.unwrap();
                }
                if target.version == 20261215003300 {
                    sqlx::query("INSERT INTO user_profiles(user_id,full_name) SELECT id,'Existing profile' FROM users WHERE username='checkpoint_sentinel'")
                        .execute(&mut *connection).await.unwrap();
                    sqlx::query("INSERT INTO user_addresses(user_id,recipient_name,phone,address_line,province) SELECT id,'Existing recipient','123','Existing address','Existing province' FROM users WHERE username='checkpoint_sentinel'")
                        .execute(&mut *connection).await.unwrap();
                }
                if target.version == 20261215004600 {
                    sqlx::query("INSERT INTO contents(entity_type,relation_id,language_code,body,body_format,content_hash,version,is_current) VALUES('post',9001,'vi','Existing HTML','html',REPEAT('a',64),1,1)")
                        .execute(&mut *connection).await.unwrap();
                }
                drop(connection);
                run(&pool, &all).await.unwrap_or_else(|error| {
                    panic!("version={} cut={cut}: {error}", target.version)
                });
                run(&pool, &all).await.unwrap();
                let dirty: i64 =
                    sqlx::query_scalar("SELECT COUNT(*) FROM _sqlx_migrations WHERE success=FALSE")
                        .fetch_one(&pool)
                        .await
                        .unwrap();
                assert_eq!(dirty, 0);
                if sentinel {
                    let hash: String = sqlx::query_scalar(
                        "SELECT password_hash FROM users WHERE username='checkpoint_sentinel'",
                    )
                    .fetch_one(&pool)
                    .await
                    .unwrap();
                    assert_eq!(hash, "unchanged_hash");
                }
                if target.version == 20261215003300 {
                    let full_name: String =
                        sqlx::query_scalar("SELECT full_name FROM user_profiles")
                            .fetch_one(&pool)
                            .await
                            .unwrap();
                    let address: String =
                        sqlx::query_scalar("SELECT address_line FROM user_addresses")
                            .fetch_one(&pool)
                            .await
                            .unwrap();
                    assert_eq!(full_name, "Existing profile");
                    assert_eq!(address, "Existing address");
                }
                if target.version == 20261215004600 {
                    let row: (String, String, String, u64, i64, Option<String>) = sqlx::query_as(
                        "SELECT body,body_format,content_hash,version,is_current,CAST(blocks AS CHAR) FROM contents WHERE entity_type='post' AND relation_id=9001 AND language_code='vi'",
                    )
                    .fetch_one(&pool)
                    .await
                    .unwrap();
                    assert_eq!(row.0, "Existing HTML");
                    assert_eq!(row.1, "html");
                    assert_eq!(row.2, "a".repeat(64));
                    assert_eq!(row.3, 1);
                    assert_eq!(row.4, 1);
                    assert!(row.5.is_none());
                }
                let roles: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM roles")
                    .fetch_one(&pool)
                    .await
                    .unwrap();
                assert_eq!(roles, 3);
                pool.close().await;
                sqlx::query(&format!("DROP DATABASE `{name}`"))
                    .execute(&admin)
                    .await
                    .unwrap();
                admin.close().await;
                cases += 1;
            }
        }
        eprintln!(
            "Verified {cases} interrupted migration checkpoints across {} migrations",
            up.len()
        );
    }

    /// Upgrade populated catalogs at every interruption boundary without double-remapping IDs.
    #[tokio::test]
    #[ignore = "Requires an explicitly configured disposable MariaDB socket"]
    async fn disposable_attribute_node_checkpoints() {
        use crate::infrastructure::database::profile::{SiteProfile, migrator};
        let all = migrator(SiteProfile::Shop);
        let catalog = plans().unwrap();
        let version = 20261215004300;
        let plan = &catalog[&version];
        let target = all
            .iter()
            .find(|m| m.version == version && m.migration_type.is_up_migration())
            .unwrap();
        for cut in 0..=plan.steps.len() {
            let (admin, pool, name) = fixture().await;
            let mut connection = pool.acquire().await.unwrap();
            connection.ensure_migrations_table().await.unwrap();
            for migration in all
                .iter()
                .filter(|m| m.version < version && m.migration_type.is_up_migration())
            {
                sqlx::raw_sql(&migration.sql)
                    .execute(&mut *connection)
                    .await
                    .unwrap();
                sqlx::query("INSERT INTO _sqlx_migrations(version,description,success,checksum,execution_time) VALUES(?,?,TRUE,?,1)")
                    .bind(migration.version).bind(&*migration.description).bind(&*migration.checksum).execute(&mut *connection).await.unwrap();
            }
            // Old value IDs overlap new node IDs, exercising replay protection.
            sqlx::raw_sql("INSERT INTO products(id,product_code,name,slug) VALUES(1,'fixture','Fixture','fixture');
                INSERT INTO product_variants(id,product_id,sku,variant_name) VALUES(1,1,'fixture','Fixture');
                INSERT INTO product_attributes(id,code,name) VALUES(1,'size','Size');
                INSERT INTO product_attribute_values(id,attribute_id,name,slug) VALUES(1,1,'Small','small'),(2,1,'Large','large');
                INSERT INTO product_attribute_assignments(id,product_id,attribute_id) VALUES(1,1,1);
                INSERT INTO product_attribute_value_assignments(product_attribute_assignment_id,attribute_value_id) VALUES(1,1),(1,2);
                INSERT INTO product_variant_attribute_values(product_variant_id,attribute_id,attribute_value_id) VALUES(1,1,2);
                INSERT INTO migration_entity_maps(source_system,source_entity_type,source_entity_id,target_entity_type,target_entity_id,source_fingerprint,run_id)
                VALUES('fixture','wc_attribute_value','large','product_attribute_values',2,REPEAT('a',64),'00000000-0000-0000-0000-000000000000');")
                .execute(&mut *connection).await.unwrap();
            sqlx::query("INSERT INTO _sqlx_migrations(version,description,success,checksum,execution_time) VALUES(?,?,FALSE,?,-1)")
                .bind(version).bind(&*target.description).bind(&*target.checksum).execute(&mut *connection).await.unwrap();
            sqlx::query("UPDATE _sqlx_migrations SET checksum=UNHEX('72cc8caf25078740c5938b3fde36936eebbacb0e70f24a271fbf0d181e020e2c0644d1fac783db8e74da448348fa9513') WHERE version=20261215004300")
                .execute(&mut *connection).await.unwrap();
            for step in &plan.steps[..cut] {
                sqlx::raw_sql(&step.sql)
                    .execute(&mut *connection)
                    .await
                    .unwrap();
            }
            drop(connection);
            run(&pool, &all)
                .await
                .unwrap_or_else(|error| panic!("cut={cut}: {error}"));
            run(&pool, &all).await.unwrap();
            let selected: String = sqlx::query_scalar("SELECT a.slug FROM product_variant_attribute_values v JOIN product_attributes a ON a.id=v.attribute_value_id AND a.parent_id=v.attribute_id")
                .fetch_one(&pool).await.unwrap();
            assert_eq!(selected, "large", "cut={cut}");
            let mapped: String = sqlx::query_scalar("SELECT a.slug FROM migration_entity_maps m JOIN product_attributes a ON a.id=m.target_entity_id WHERE m.source_system='fixture' AND m.target_entity_type='product_attributes'")
                .fetch_one(&pool).await.unwrap();
            assert_eq!(mapped, "large");
            let count: i64 =
                sqlx::query_scalar("SELECT COUNT(*) FROM product_attributes WHERE parent_id=1")
                    .fetch_one(&pool)
                    .await
                    .unwrap();
            assert_eq!(count, 2);
            let allowed: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM product_attribute_value_assignments a JOIN product_attributes n ON n.id=a.attribute_value_id AND n.parent_id=1").fetch_one(&pool).await.unwrap();
            assert_eq!(allowed, 2);
            pool.close().await;
            sqlx::query(&format!("DROP DATABASE `{name}`"))
                .execute(&admin)
                .await
                .unwrap();
            admin.close().await;
        }
    }

    /// Schema drift, unknown histories and checksum changes must never be marked successful.
    #[tokio::test]
    #[ignore = "Requires an explicitly configured disposable MariaDB socket"]
    async fn disposable_recovery_rejects_conflicts() {
        use crate::infrastructure::database::profile::{SiteProfile, migrator};
        let all = migrator(SiteProfile::Shop);
        let (admin, pool, name) = fixture().await;
        run(&pool, &all).await.unwrap();
        sqlx::query("UPDATE _sqlx_migrations SET checksum=X'00' WHERE version=20261215003300")
            .execute(&pool)
            .await
            .unwrap();
        assert!(matches!(
            run(&pool, &all).await,
            Err(MigrateError::VersionMismatch(20261215003300))
        ));
        let original = all
            .iter()
            .find(|m| m.version == 20261215003300 && m.migration_type.is_up_migration())
            .unwrap();
        sqlx::query("UPDATE _sqlx_migrations SET checksum=? WHERE version=?")
            .bind(&*original.checksum)
            .bind(original.version)
            .execute(&pool)
            .await
            .unwrap();
        sqlx::query("DELETE FROM _sqlx_migrations WHERE version>20261215003300")
            .execute(&pool)
            .await
            .unwrap();
        sqlx::query("UPDATE _sqlx_migrations SET success=FALSE WHERE version=20261215003300")
            .execute(&pool)
            .await
            .unwrap();
        sqlx::raw_sql("ALTER TABLE user_profiles MODIFY nickname VARCHAR(13) NULL")
            .execute(&pool)
            .await
            .unwrap();
        assert!(
            run(&pool, &all)
                .await
                .unwrap_err()
                .to_string()
                .contains("matches no reviewed checkpoint")
        );
        let success: bool =
            sqlx::query_scalar("SELECT success FROM _sqlx_migrations WHERE version=20261215003300")
                .fetch_one(&pool)
                .await
                .unwrap();
        assert!(!success);
        pool.close().await;
        sqlx::query(&format!("DROP DATABASE `{name}`"))
            .execute(&admin)
            .await
            .unwrap();
        admin.close().await;
    }

    /// Every shipped up migration must have a checksum-bound review plan before release.
    #[test]
    fn checkpoint_catalog_covers_immutable_migrations() {
        let plans = plans().unwrap();
        let migrations = crate::infrastructure::database::profile::migrator(
            crate::infrastructure::database::profile::SiteProfile::Shop,
        );
        for migration in migrations
            .iter()
            .filter(|m| m.migration_type.is_up_migration())
        {
            let plan = &plans[&migration.version];
            let checksum: String = migration
                .checksum
                .iter()
                .map(|b| format!("{b:02x}"))
                .collect();
            assert_eq!(plan.checksum, checksum);
            assert!(!plan.steps.is_empty());
            assert!(plan.steps.iter().all(|s| s.table.is_some() || s.repeatable));
        }
    }

    /// Changing a row's auto-increment counter must not hide a changed column or index.
    #[test]
    fn schema_comparison_ignores_only_table_counter() {
        assert_eq!(
            canonical_schema(
                "CREATE TABLE `t` (`id` bigint) ENGINE=InnoDB AUTO_INCREMENT=42 DEFAULT CHARSET=utf8mb4"
            ),
            "CREATE TABLE `t` (`id` bigint) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4"
        );
        assert_ne!(
            canonical_schema("CREATE TABLE `t` (`id` int) ENGINE=InnoDB"),
            canonical_schema("CREATE TABLE `t` (`id` bigint) ENGINE=InnoDB")
        );
    }
}
