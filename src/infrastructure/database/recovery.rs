//! Narrow recovery of completed MariaDB DDL with unfinished SQLx bookkeeping.
//! Repairs only pinned migrations after verifying every schema change under the migration lock.

use sqlx::{
    MySqlConnection, Row,
    migrate::{MigrateError, Migrator},
};

/// Compare SQL schema expressions across MariaDB formatting differences.
fn normalized(value: &str) -> String {
    value
        .chars()
        .filter(|c| !c.is_whitespace() && !matches!(c, '`' | '(' | ')'))
        .flat_map(char::to_lowercase)
        .collect()
}

/// Read exact index composition and uniqueness without inferring from the index name.
async fn index_matches(
    connection: &mut MySqlConnection,
    table: &str,
    name: &str,
    columns: &str,
    non_unique: i64,
) -> Result<bool, sqlx::Error> {
    let row = sqlx::query("SELECT GROUP_CONCAT(column_name ORDER BY seq_in_index SEPARATOR ',') AS cols, MIN(non_unique) AS nu, CAST(SUM(sub_part IS NOT NULL) AS SIGNED) AS prefixes FROM information_schema.statistics WHERE table_schema=DATABASE() AND table_name=? AND index_name=?")
        .bind(table).bind(name).fetch_one(connection).await?;
    Ok(
        row.try_get::<Option<String>, _>("cols")?.as_deref() == Some(columns)
            && row.try_get::<Option<i64>, _>("nu")? == Some(non_unique)
            && row.try_get::<Option<i64>, _>("prefixes")? == Some(0),
    )
}

/// Verify the versioning columns, indexes, checks and foreign key added by migration 02100.
async fn content_version_complete(connection: &mut MySqlConnection) -> Result<bool, sqlx::Error> {
    let rows = sqlx::query("SELECT column_name,data_type,column_type,is_nullable,column_default,character_maximum_length,generation_expression,extra FROM information_schema.columns WHERE table_schema=DATABASE() AND table_name='contents'")
        .fetch_all(&mut *connection).await?;
    for (name, kind, nullable, default, length) in [
        ("version", "bigint", "NO", Some("1"), None),
        ("is_current", "tinyint", "NO", Some("1"), None),
        ("current_marker", "tinyint", "YES", None, None),
        ("created_by", "bigint", "YES", Some("NULL"), None),
        ("change_note", "varchar", "YES", Some("NULL"), Some(500_u64)),
    ] {
        let Some(row) = rows
            .iter()
            .find(|r| r.get::<String, _>("column_name") == name)
        else {
            return Ok(false);
        };
        let actual_default: Option<String> = row.try_get("column_default")?;
        if row.try_get::<String, _>("data_type")? != kind
            || row.try_get::<String, _>("is_nullable")? != nullable
            || (name != "current_marker" && actual_default.as_deref() != default)
            || (length.is_some()
                && row.try_get::<Option<u64>, _>("character_maximum_length")? != length)
            || (kind == "bigint"
                && !row
                    .try_get::<String, _>("column_type")?
                    .contains("unsigned"))
        {
            return Ok(false);
        }
        if name == "current_marker" {
            let expression: String = row.try_get("generation_expression")?;
            if normalized(&expression) != "casewhenis_current=1then1elsenullend"
                || !row
                    .try_get::<String, _>("extra")?
                    .contains("STORED GENERATED")
            {
                return Ok(false);
            }
        }
    }
    for (name, columns) in [
        (
            "uq_contents_version",
            "entity_type,relation_id,language_code,version",
        ),
        (
            "uq_contents_current",
            "entity_type,relation_id,language_code,current_marker",
        ),
    ] {
        if !index_matches(connection, "contents", name, columns, 0).await? {
            return Ok(false);
        }
    }
    let old: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM information_schema.statistics WHERE table_schema=DATABASE() AND table_name='contents' AND index_name='uq_contents_entity_language'").fetch_one(&mut *connection).await?;
    if old != 0 {
        return Ok(false);
    }
    let checks = sqlx::query("SELECT constraint_name,check_clause FROM information_schema.check_constraints WHERE constraint_schema=DATABASE() AND table_name='contents'").fetch_all(&mut *connection).await?;
    for (name, expression) in [
        ("chk_contents_version", "version>0"),
        ("chk_contents_current", "is_currentin0,1"),
    ] {
        if !checks.iter().any(|r| {
            r.get::<String, _>("constraint_name") == name
                && normalized(&r.get::<String, _>("check_clause")) == expression
        }) {
            return Ok(false);
        }
    }
    let foreign_keys: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM information_schema.key_column_usage k JOIN information_schema.referential_constraints r ON r.constraint_schema=k.constraint_schema AND r.table_name=k.table_name AND r.constraint_name=k.constraint_name WHERE k.table_schema=DATABASE() AND k.table_name='contents' AND k.constraint_name='fk_contents_created_by' AND k.column_name='created_by' AND k.referenced_table_schema=DATABASE() AND k.referenced_table_name='users' AND k.referenced_column_name='id' AND r.delete_rule='SET NULL'").fetch_one(connection).await?;
    Ok(foreign_keys == 1)
}

/// Reconcile only a completed known DDL change with an exact embedded SQLx checksum.
/// Unknown, partially applied or modified migrations stay dirty and block installation.
pub(super) async fn recover(
    connection: &mut MySqlConnection,
    migrator: &Migrator,
) -> Result<(), MigrateError> {
    let rows = sqlx::query(
        "SELECT version,checksum FROM _sqlx_migrations WHERE success=FALSE ORDER BY version",
    )
    .fetch_all(&mut *connection)
    .await?;
    for row in rows {
        let version: i64 = row.try_get("version")?;
        let checksum: Vec<u8> = row.try_get("checksum")?;
        let migration = migrator
            .iter()
            .find(|m| m.version == version && m.migration_type.is_up_migration())
            .ok_or(MigrateError::VersionMissing(version))?;
        if checksum.as_slice() != migration.checksum.as_ref() {
            return Err(MigrateError::VersionMismatch(version));
        }
        let complete = match version {
            20261215002100 => content_version_complete(connection).await?,
            20261215003200 => {
                let old: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM information_schema.statistics WHERE table_schema=DATABASE() AND table_name='media_metadata' AND index_name='uq_media_checksum'").fetch_one(&mut *connection).await?;
                old == 0
                    && index_matches(
                        connection,
                        "media_metadata",
                        "idx_media_checksum",
                        "checksum_sha256",
                        1,
                    )
                    .await?
            }
            _ => false,
        };
        if !complete {
            return Err(MigrateError::Dirty(version));
        }
        let result = sqlx::query("UPDATE _sqlx_migrations SET success=TRUE WHERE version=? AND checksum=? AND success=FALSE")
            .bind(version).bind(checksum).execute(&mut *connection).await?;
        if result.rows_affected() != 1 {
            return Err(MigrateError::Dirty(version));
        }
        tracing::warn!(
            version,
            "Verified completed DDL and recovered SQLx migration bookkeeping"
        );
    }
    Ok(())
}
