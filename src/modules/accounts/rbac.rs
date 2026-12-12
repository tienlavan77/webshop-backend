//! Role and permission administration with serialized last-administrator and assignment guards.
use super::{dto::*, repository as db};
use crate::shared::error::AppError;
use serde_json::{Value, json};
use sqlx::MySqlPool;

/// Return roles or application-defined permissions without exposing internal credentials.
pub async fn list(pool: &MySqlPool, permissions: bool) -> Result<Value, AppError> {
    if permissions {
        return Ok(
            json!({"items":super::permissions::CATALOG.iter().map(|(key,name)|json!({"permission_key":key,"name":name})).collect::<Vec<_>>()}),
        );
    }

    let rows: Vec<String> = if permissions {
        sqlx::query_scalar("SELECT JSON_OBJECT('id',CAST(id AS CHAR),'permission_key',permission_key,'name',name,'description',description) FROM permissions ORDER BY permission_key").fetch_all(pool).await?
    } else {
        sqlx::query_scalar("SELECT JSON_OBJECT('id',CAST(id AS CHAR),'role_key',role_key,'name',name,'description',description) FROM roles ORDER BY id").fetch_all(pool).await?
    };
    Ok(json!({"items":rows.into_iter().map(db::decode).collect::<Result<Vec<_>,_>>()?}))
}

/// Read a single role for administrative detail and mutation responses.
pub async fn role(pool: &MySqlPool, id: u64) -> Result<Value, AppError> {
    let text:Option<String>=sqlx::query_scalar("SELECT JSON_OBJECT('id',CAST(id AS CHAR),'role_key',role_key,'name',name,'description',description) FROM roles WHERE id=?").bind(id).fetch_optional(pool).await?;
    db::decode(text.ok_or(AppError::NotFound)?)
}

/// Protect seeded role keys and bound custom role identity.
fn validate(input: &RoleInput) -> Result<(), AppError> {
    if input.role_key.is_empty()
        || input.role_key.len() > 100
        || !input
            .role_key
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_' || b == b'-')
        || input.name.trim().is_empty()
        || input.name.chars().count() > 150
        || input
            .description
            .as_ref()
            .is_some_and(|s| s.chars().count() > 65535)
    {
        return Err(AppError::BadRequest(
            "Invalid role key/name/description".into(),
        ));
    }
    Ok(())
}

/// Create a custom role; seeded role names may not be recreated through alternate casing.
pub async fn create(pool: &MySqlPool, input: RoleInput) -> Result<Value, AppError> {
    validate(&input)?;
    if matches!(input.role_key.as_str(), "admin" | "user" | "customer") {
        return Err(AppError::Conflict("System role already exists".into()));
    }
    let id = sqlx::query("INSERT INTO roles(role_key,name,description) VALUES(?,?,?)")
        .bind(input.role_key)
        .bind(input.name)
        .bind(input.description)
        .execute(pool)
        .await?
        .last_insert_id();
    role(pool, id).await
}

/// Update a custom role atomically; seeded role identities are immutable.
pub async fn update(pool: &MySqlPool, id: u64, input: RoleInput) -> Result<Value, AppError> {
    validate(&input)?;
    let mut tx = pool.begin().await?;
    db::lock_admins(&mut tx).await?;
    let key: Option<String> =
        sqlx::query_scalar("SELECT role_key FROM roles WHERE id=? FOR UPDATE")
            .bind(id)
            .fetch_optional(&mut *tx)
            .await?;
    let key = key.ok_or(AppError::NotFound)?;
    if matches!(key.as_str(), "admin" | "user" | "customer")
        || matches!(input.role_key.as_str(), "admin" | "user" | "customer")
    {
        return Err(AppError::Conflict("System roles cannot be modified".into()));
    }
    sqlx::query("UPDATE roles SET role_key=?,name=?,description=? WHERE id=?")
        .bind(input.role_key)
        .bind(input.name)
        .bind(input.description)
        .bind(id)
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    role(pool, id).await
}

/// Delete only unassigned custom roles; permissions are detached by the existing FK cascade.
pub async fn delete(pool: &MySqlPool, id: u64) -> Result<(), AppError> {
    let mut tx = pool.begin().await?;
    db::lock_admins(&mut tx).await?;
    let key: Option<String> =
        sqlx::query_scalar("SELECT role_key FROM roles WHERE id=? FOR UPDATE")
            .bind(id)
            .fetch_optional(&mut *tx)
            .await?;
    let key = key.ok_or(AppError::NotFound)?;
    if matches!(key.as_str(), "admin" | "user" | "customer") {
        return Err(AppError::Conflict("System roles cannot be deleted".into()));
    }
    let count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM user_roles WHERE role_id=?")
        .bind(id)
        .fetch_one(&mut *tx)
        .await?;
    if count != 0 {
        return Err(AppError::Conflict(
            "Role is assigned to users; remove assignments first".into(),
        ));
    }
    sqlx::query("DELETE FROM roles WHERE id=?")
        .bind(id)
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    Ok(())
}

/// List a user's live role assignments.
pub async fn user_roles(pool: &MySqlPool, user: u64) -> Result<Value, AppError> {
    db::user(pool, user).await?;
    let rows:Vec<String>=sqlx::query_scalar("SELECT JSON_OBJECT('id',CAST(r.id AS CHAR),'role_key',r.role_key,'name',r.name) FROM roles r JOIN user_roles ur ON ur.role_id=r.id WHERE ur.user_id=? ORDER BY r.id").bind(user).fetch_all(pool).await?;
    Ok(json!({"items":rows.into_iter().map(db::decode).collect::<Result<Vec<_>,_>>()?}))
}

/// Replace a user's roles under the shared administrator guard and revoke refresh sessions.
/// Only a current administrator may delegate roles, preventing permission-based self escalation.
pub async fn replace_user_roles(
    pool: &MySqlPool,
    actor: u64,
    user: u64,
    input: RoleAssignments,
) -> Result<Value, AppError> {
    if input.role_ids.len() > 100 {
        return Err(AppError::BadRequest("Too many roles".into()));
    }
    let ids: std::collections::BTreeSet<u64> = input
        .role_ids
        .iter()
        .map(|id| {
            id.parse::<u64>().ok().filter(|id| *id > 0).ok_or_else(|| {
                AppError::BadRequest("Role IDs must be positive numeric strings".into())
            })
        })
        .collect::<Result<_, _>>()?;
    if ids.len() != input.role_ids.len() {
        return Err(AppError::BadRequest("Duplicate role IDs".into()));
    }
    let mut tx = pool.begin().await?;
    db::lock_admins(&mut tx).await?;
    let admin:i64=sqlx::query_scalar("SELECT COUNT(*) FROM user_roles ur JOIN roles r ON r.id=ur.role_id JOIN users u ON u.id=ur.user_id WHERE ur.user_id=? AND r.role_key='admin' AND u.is_active=1 AND u.account_status='active'").bind(actor).fetch_one(&mut *tx).await?;
    if admin == 0 {
        return Err(AppError::Forbidden);
    }
    db::lock_user(&mut tx, user).await?;
    for id in &ids {
        let found: Option<u64> = sqlx::query_scalar("SELECT id FROM roles WHERE id=? FOR UPDATE")
            .bind(id)
            .fetch_optional(&mut *tx)
            .await?;
        if found.is_none() {
            return Err(AppError::BadRequest("Unknown role ID".into()));
        }
    }
    sqlx::query("DELETE FROM user_roles WHERE user_id=?")
        .bind(user)
        .execute(&mut *tx)
        .await?;
    for id in ids {
        sqlx::query("INSERT INTO user_roles(user_id,role_id) VALUES(?,?)")
            .bind(user)
            .bind(id)
            .execute(&mut *tx)
            .await?;
    }
    db::retain_admin(&mut tx).await?;
    sqlx::query("UPDATE refresh_tokens SET revoked_at=UTC_TIMESTAMP(6) WHERE user_id=? AND revoked_at IS NULL").bind(user).execute(&mut *tx).await?;
    tx.commit().await?;
    user_roles(pool, user).await
}

/// Read the permissions assigned to one role from the fixed application catalog.
pub async fn permissions(pool: &MySqlPool, id: u64) -> Result<Value, AppError> {
    role(pool, id).await?;
    let rows:Vec<String>=sqlx::query_scalar("SELECT JSON_OBJECT('id',CAST(p.id AS CHAR),'permission_key',p.permission_key,'name',p.name) FROM permissions p JOIN role_permissions rp ON rp.permission_id=p.id WHERE rp.role_id=? ORDER BY p.permission_key").bind(id).fetch_all(pool).await?;
    Ok(json!({"items":rows.into_iter().map(db::decode).collect::<Result<Vec<_>,_>>()?}))
}

/// Replace custom-role permissions; current superuser status is checked while holding the guard.
pub async fn replace_permissions(
    pool: &MySqlPool,
    actor: u64,
    id: u64,
    input: PermissionAssignments,
) -> Result<Value, AppError> {
    if input.permission_keys.len() > 200 {
        return Err(AppError::BadRequest("Too many permissions".into()));
    }
    let keys: std::collections::BTreeSet<_> = input.permission_keys.iter().collect();
    if keys.len() != input.permission_keys.len() {
        return Err(AppError::BadRequest("Duplicate permission keys".into()));
    }
    let mut tx = pool.begin().await?;
    db::lock_admins(&mut tx).await?;
    let admin:i64=sqlx::query_scalar("SELECT COUNT(*) FROM user_roles ur JOIN roles r ON r.id=ur.role_id JOIN users u ON u.id=ur.user_id WHERE ur.user_id=? AND r.role_key='admin' AND u.is_active=1 AND u.account_status='active'").bind(actor).fetch_one(&mut *tx).await?;
    if admin == 0 {
        return Err(AppError::Forbidden);
    }
    let key: Option<String> =
        sqlx::query_scalar("SELECT role_key FROM roles WHERE id=? FOR UPDATE")
            .bind(id)
            .fetch_optional(&mut *tx)
            .await?;
    let key = key.ok_or(AppError::NotFound)?;
    if matches!(key.as_str(), "admin" | "user" | "customer") {
        return Err(AppError::Conflict(
            "System role permissions cannot be changed".into(),
        ));
    }
    let mut ids = Vec::new();
    for key in keys {
        let (_, name) = super::permissions::CATALOG
            .iter()
            .find(|(known, _)| *known == key.as_str())
            .ok_or_else(|| {
                AppError::BadRequest(format!("Unknown application permission: {key}"))
            })?;
        // Materialize code-owned catalog entries using the current schema; no arbitrary permission keys are accepted.
        sqlx::query("INSERT INTO permissions(permission_key,name) VALUES(?,?) ON DUPLICATE KEY UPDATE permission_key=VALUES(permission_key)")
            .bind(key).bind(name).execute(&mut *tx).await?;
        let found: u64 =
            sqlx::query_scalar("SELECT id FROM permissions WHERE permission_key=? FOR UPDATE")
                .bind(key)
                .fetch_one(&mut *tx)
                .await?;
        ids.push(found);
    }

    sqlx::query("DELETE FROM role_permissions WHERE role_id=?")
        .bind(id)
        .execute(&mut *tx)
        .await?;
    for permission in ids {
        sqlx::query("INSERT INTO role_permissions(role_id,permission_id) VALUES(?,?)")
            .bind(id)
            .bind(permission)
            .execute(&mut *tx)
            .await?;
    }
    tx.commit().await?;
    permissions(pool, id).await
}
