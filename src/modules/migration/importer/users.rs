//! Complete WordPress users/customer import with profile, address and RBAC mappings.
//! Import đầy đủ user/customer với profile, address và RBAC.
use super::{
    super::{report::MigrationReport, source::WordPressSource},
    common, user_source, user_target,
};
use sha2::{Digest, Sha256};
use sqlx::MySqlPool;
use std::collections::BTreeMap;

/// Materialize verified WordPress role definitions without copying capabilities into API permissions.
async fn persist_role_definitions(
    tx: &mut sqlx::Transaction<'_, sqlx::MySql>,
    definitions: &BTreeMap<String, String>,
    warnings: &mut Vec<String>,
    confirm: bool,
) -> Result<BTreeMap<String, u64>, String> {
    let mut roles = BTreeMap::new();
    for (key, name) in definitions {
        let target: Option<u64> =
            sqlx::query_scalar("SELECT id FROM roles WHERE role_key=? LIMIT 1")
                .bind(key)
                .fetch_optional(&mut **tx)
                .await
                .map_err(common::db_error)?;
        let id = if let Some(id) = target {
            id
        } else if confirm {
            sqlx::query("INSERT INTO roles(role_key,name,description) VALUES (?,?,?)")
                .bind(key)
                .bind(name)
                .bind("Imported WordPress role; capabilities are not Webshop API permissions")
                .execute(&mut **tx)
                .await
                .map_err(common::db_error)?
                .last_insert_id()
        } else {
            0
        };
        if id == 0 {
            warnings.push(format!("role {key}: pending role definition"));
        } else {
            roles.insert(key.clone(), id);
        }
    }
    Ok(roles)
}

/// Import identities and all approved profile/address fields atomically.
pub async fn import_users(
    source: &WordPressSource,
    target: &MySqlPool,
    confirm: bool,
) -> Result<MigrationReport, String> {
    let (users, audit) = user_source::load(source).await?;
    let role_definitions = user_source::role_definitions(source)
        .await
        .unwrap_or_default();
    let run_id = uuid::Uuid::new_v4().to_string();
    let mut report = MigrationReport {
        run_id: run_id.clone(),
        module: "users".into(),
        checked: users.len() as u64,
        ..Default::default()
    };
    let mut user_warnings = Vec::new();
    let mut tx = target.begin().await.map_err(common::db_error)?;
    sqlx::query("SELECT wp_user_id,duplicate FROM users WHERE 1=0")
        .fetch_all(&mut *tx)
        .await
        .map_err(|_| {
            "users identity extension migration is missing; run webshop migrate".to_string()
        })?;
    sqlx::query(
        "SELECT nickname,user_nicename,salutation,company_industry FROM user_profiles WHERE 1=0",
    )
    .fetch_all(&mut *tx)
    .await
    .map_err(|_| "run webshop migrate: user profile extension migration is missing".to_string())?;
    sqlx::query("SELECT first_name,last_name,company_name,email,fax,address_line_2,city FROM user_addresses WHERE 1=0").fetch_all(&mut *tx).await.map_err(|_|"run webshop migrate: user address extension migration is missing".to_string())?;
    let role_map =
        persist_role_definitions(&mut tx, &role_definitions, &mut user_warnings, confirm).await?;
    let collation: String = sqlx::query_scalar("SELECT COLLATION_NAME FROM information_schema.COLUMNS WHERE TABLE_SCHEMA=DATABASE() AND TABLE_NAME='users' AND COLUMN_NAME='username'")
        .fetch_one(&mut *tx).await.map_err(common::db_error)?;
    // Only the schema-owned collation is interpolated; credentials/source values are always bound.
    if !collation.starts_with("utf8mb4_")
        || !collation
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_')
    {
        return Err("users.username has an unsupported collation; no imports authorized".into());
    }
    let mut usernames = BTreeMap::new();
    for user in &users {
        user_source::validate_identity(user)?;
        let key: String = sqlx::query_scalar(&format!("SELECT HEX(WEIGHT_STRING(CAST(? AS CHAR CHARACTER SET utf8mb4) COLLATE {collation} AS CHAR(100)))"))
            .bind(&user.username).fetch_one(&mut *tx).await.map_err(common::db_error)?;
        if let Some(other) = usernames.insert(key, user.id) {
            return Err(format!(
                "user source ID {}: duplicate source username under target collation with source ID {other}; source values preserved",
                user.id
            ));
        }
    }
    for user in users {
        let roles = user_source::role_keys(&user, source.prefix()).unwrap_or_default();
        let hash = user_source::identity_hash(&user);
        let mapped = common::existing(
            &mut *tx,
            source.identity(),
            "users",
            user.id,
            "users",
            &hash,
        )
        .await?;
        if let Some(id) = mapped {
            let identity: (String, String, Option<u64>, Option<String>) =
                sqlx::query_as("SELECT username,email,wp_user_id,wp_source_system FROM users WHERE id=? FOR UPDATE")
                    .bind(id)
                    .fetch_one(&mut *tx)
                    .await
                    .map_err(common::db_error)?;
            if (identity.2 != Some(user.id) || identity.3.as_deref() != Some(source.identity()))
                && (identity.0 != user.username || identity.1 != user.email)
            {
                return Err(format!(
                    "user source ID {}: mapped target ID {id} identity fields differ; target data and mapping preserved",
                    user.id
                ));
            }
        }
        // Check read-only preflight too; never adopt an account by matching identity fields.
        let mut duplicate_of = None;
        let mut destination_username = user.username.clone();
        if mapped.is_none() {
            let collision: Option<u64> =
                sqlx::query_scalar("SELECT id FROM users WHERE username=? LIMIT 1")
                    .bind(&user.username)
                    .fetch_optional(&mut *tx)
                    .await
                    .map_err(common::db_error)?;
            if let Some(id) = collision {
                let source_tag = format!("{:x}", Sha256::digest(source.identity().as_bytes()));
                destination_username = format!("wp-{}-{}", &source_tag[..12], user.id);
                if destination_username.chars().count() > 100 {
                    destination_username.truncate(100);
                }
                let occupied: bool = sqlx::query_scalar(
                    "SELECT EXISTS(SELECT 1 FROM users WHERE username=? LIMIT 1)",
                )
                .bind(&destination_username)
                .fetch_one(&mut *tx)
                .await
                .map_err(common::db_error)?;
                if occupied {
                    user_warnings.push(format!("user source ID {}: duplicate username fallback {} is occupied; record deferred", user.id, destination_username));
                    report.errors += 1;
                    continue;
                }
                duplicate_of = Some(id);
                user_warnings.push(format!("user source ID {}: username collision with target ID {}; created copy username {}", user.id, id, destination_username));
            }
        }
        let uid = if let Some(id) = mapped {
            report.existing += 1;
            id
        } else if confirm {
            let id=sqlx::query("INSERT INTO users (username,email,password_hash,is_active,account_status,created_at,updated_at,wp_user_id,duplicate) VALUES (?,?,?,?,?,?,?,?,?)").bind(&destination_username).bind(&user.email).bind(&user.password).bind(user.status==0).bind(if user.status==0{"active"}else{"blocked"}).bind(user.registered).bind(user.registered).bind(user.id).bind(duplicate_of).execute(&mut *tx).await.map_err(common::db_error)?.last_insert_id();
            common::save(
                &mut *tx,
                source.identity(),
                "users",
                user.id,
                "users",
                id,
                &hash,
                &run_id,
            )
            .await?;
            report.inserted += 1;
            id
        } else {
            0
        };
        let profile = user_source::profile(&user)?;
        user_target::profile(
            &mut tx,
            source.identity(),
            user.id,
            uid,
            &profile,
            confirm,
            &run_id,
        )
        .await?;
        for kind in ["billing", "shipping"] {
            if let Some(fields) = user_source::address(&user, kind)? {
                user_target::address(
                    &mut tx,
                    source.identity(),
                    user.id,
                    uid,
                    kind,
                    &fields,
                    confirm,
                    &run_id,
                )
                .await?;
            } else {
                user_target::absent_address(&mut tx, source.identity(), user.id, kind).await?;
            }
        }
        if confirm {
            for key in roles {
                if let Some(role) = role_map.get(&key) {
                    sqlx::query("INSERT INTO user_roles (user_id,role_id) VALUES (?,?) ON DUPLICATE KEY UPDATE user_id=VALUES(user_id)").bind(uid).bind(role).execute(&mut *tx).await.map_err(common::db_error)?;
                } else {
                    user_warnings.push(format!("user source ID {}: role {key} has no verified definition; membership skipped", user.id));
                }
            }
        }
    }
    if confirm {
        for (key, count) in audit {
            let (d, t) = user_source::disposition(&key, source.prefix());
            sqlx::query("INSERT INTO migration_meta_audits (source_system,source_table,meta_key,source_count,disposition,target_table,reason) VALUES (?,?,?,?,?,?,?) ON DUPLICATE KEY UPDATE source_count=VALUES(source_count),disposition=VALUES(disposition),target_table=VALUES(target_table)").bind(source.identity()).bind(format!("{}usermeta",source.prefix())).bind(key).bind(count).bind(d).bind(t).bind(if d=="review"{Some("requires review")}else{None}).execute(&mut *tx).await.map_err(common::db_error)?;
        }
        tx.commit().await.map_err(common::db_error)?
    } else {
        tx.rollback().await.map_err(common::db_error)?
    }
    report.user_warnings = Some(user_warnings);
    Ok(report)
}
