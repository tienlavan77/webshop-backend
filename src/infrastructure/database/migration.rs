//! Verified MariaDB migrations with checksum validation of retired, already-applied scripts.
//! Chạy migration SQLx và xác minh checksum lịch sử đã áp dụng, không chạy lại SQL đã loại bỏ.

use std::borrow::Cow;

use sqlx::{
    MySqlPool,
    migrate::{MigrateError, Migration, MigrationType, Migrator},
};

/// Apply current migrations while retaining validation of retired migration history.
/// Chỉ nạp migration lưu trữ nếu database đã áp dụng; không bỏ qua checksum hay lịch sử lạ.
pub async fn run_migrations(pool: &MySqlPool) -> Result<(), MigrateError> {
    let profile = super::profile::installed_profile(pool)
        .await
        .map_err(|error| {
            MigrateError::Source(Box::new(std::io::Error::other(format!("{error:?}"))))
        })?;
    let mut migrator = super::profile::migrator(profile);
    let exists: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM information_schema.tables WHERE table_schema = DATABASE() AND table_name = '_sqlx_migrations'")
        .fetch_one(pool).await?;
    if exists != 0 {
        let applied: Vec<i64> = sqlx::query_scalar("SELECT version FROM _sqlx_migrations")
            .fetch_all(pool)
            .await?;
        let mut migrations = migrator.migrations.into_owned();
        for (version, description, sql) in [
            (
                20261127000100,
                "grant admin to tien lavan",
                include_str!(
                    "../../../migration-history/20261127000100_grant_admin_to_tien_lavan.up.sql"
                ),
            ),
            (
                20261127000200,
                "reset tien lavan password",
                include_str!(
                    "../../../migration-history/20261127000200_reset_tien_lavan_password.up.sql"
                ),
            ),
            (
                20261129000200,
                "create project workers",
                include_str!(
                    "../../../migration-history/20261129000200_create_project_workers.up.sql"
                ),
            ),
        ] {
            if applied.contains(&version) {
                migrations.push(Migration::new(
                    version,
                    Cow::Borrowed(description),
                    MigrationType::ReversibleUp,
                    Cow::Borrowed(sql),
                    false,
                ));
            }
        }
        migrations.sort_by_key(|migration| migration.version);
        migrator = Migrator {
            migrations: Cow::Owned(migrations),
            ..Migrator::DEFAULT
        };
    }
    super::recovery::run(pool, &migrator).await?;
    Ok(())
}
