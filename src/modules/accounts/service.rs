//! Account aggregate operations with parent locks, last-admin protection and refresh-token revocation.
use super::{dto::*, repository as db};
use crate::{
    modules::auth::middleware::AuthenticatedUser,
    shared::{
        error::AppError,
        security::password::{hash_password, verify_password},
    },
};
use serde_json::{Value, json};
use sqlx::{MySqlPool, Row};

/// Require a catalog permission from current database state; seeded admin is a protected superuser role.
pub async fn permission(
    pool: &MySqlPool,
    actor: &AuthenticatedUser,
    key: &str,
) -> Result<(), AppError> {
    let allowed:i64=sqlx::query_scalar("SELECT COUNT(*) FROM user_roles ur JOIN roles r ON r.id=ur.role_id JOIN users u ON u.id=ur.user_id LEFT JOIN role_permissions rp ON rp.role_id=r.id LEFT JOIN permissions p ON p.id=rp.permission_id WHERE ur.user_id=? AND u.is_active=1 AND u.account_status='active' AND (r.role_key='admin' OR p.permission_key=?)")
        .bind(actor.id).bind(key).fetch_one(pool).await?;
    if allowed == 0 {
        return Err(AppError::Forbidden);
    }
    Ok(())
}

/// Validate a new credential before CPU-intensive hashing.
pub fn password_policy(password: &str) -> Result<(), AppError> {
    if !(12..=255).contains(&password.len()) || password.chars().any(char::is_control) {
        return Err(AppError::BadRequest(
            "Password must contain 12..255 bytes and no control characters".into(),
        ));
    }
    Ok(())
}

/// Hash on a blocking worker so Argon2 cannot stall asynchronous database/HTTP tasks.
pub async fn password_hash(password: String) -> Result<String, AppError> {
    password_policy(&password)?;
    tokio::task::spawn_blocking(move || hash_password(&password))
        .await
        .map_err(|_| AppError::InternalServerError("Password worker failed".into()))?
        .map_err(|_| AppError::InternalServerError("Password hashing failed".into()))
}

/// Validate normalized account identity without allowing control characters or malformed email.
fn identity(username: &str, email: &str) -> Result<(), AppError> {
    if username.trim().is_empty()
        || username.trim() != username
        || username.chars().count() > 100
        || username.chars().any(char::is_control)
        || email.trim() != email
        || email.len() > 191
        || !email.contains('@')
        || email.chars().any(char::is_whitespace)
    {
        return Err(AppError::BadRequest("Invalid username or email".into()));
    }
    Ok(())
}

/// List safe account projections using deterministic, bounded pagination.
pub async fn list(pool: &MySqlPool, page: Pagination) -> Result<Page, AppError> {
    let (page, size, offset) = page.bounds()?;
    let mut tx = pool.begin().await?;
    let total: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM users")
        .fetch_one(&mut *tx)
        .await?;
    let rows: Vec<String> = sqlx::query_scalar(&format!(
        "SELECT {} FROM users ORDER BY id LIMIT ? OFFSET ?",
        db::USER_JSON
    ))
    .bind(size)
    .bind(offset)
    .fetch_all(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(Page {
        items: rows.into_iter().map(db::decode).collect::<Result<_, _>>()?,
        pagination: PageInfo {
            page,
            per_page: size,
            total: total as u64,
        },
    })
}

/// Create a customer identity, empty profile and customer role atomically.
pub async fn create(pool: &MySqlPool, input: CreateUser) -> Result<Value, AppError> {
    identity(&input.username, &input.email)?;
    let hash = password_hash(input.password).await?;
    let mut tx = pool.begin().await?;
    let id = sqlx::query("INSERT INTO users(username,email,password_hash) VALUES(?,?,?)")
        .bind(input.username)
        .bind(input.email)
        .bind(hash)
        .execute(&mut *tx)
        .await?
        .last_insert_id();
    sqlx::query("INSERT INTO user_profiles(user_id) VALUES(?)")
        .bind(id)
        .execute(&mut *tx)
        .await?;
    let role: Option<u64> = sqlx::query_scalar("SELECT id FROM roles WHERE role_key='customer'")
        .fetch_optional(&mut *tx)
        .await?;
    let role =
        role.ok_or_else(|| AppError::InternalServerError("Customer role is missing".into()))?;
    sqlx::query("INSERT INTO user_roles(user_id,role_id) VALUES(?,?)")
        .bind(id)
        .bind(role)
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    db::user(pool, id).await
}

/// Modify account state with a global admin guard and revoke all sessions when identity/state changes.
pub async fn update(
    pool: &MySqlPool,
    actor: u64,
    id: u64,
    input: AccountPatch,
) -> Result<Value, AppError> {
    if input.username.is_none()
        && input.email.is_none()
        && input.is_active.is_none()
        && input.account_status.is_none()
    {
        return Err(AppError::BadRequest("No account fields supplied".into()));
    }
    let mut tx = pool.begin().await?;
    db::lock_admins(&mut tx).await?;
    db::lock_user(&mut tx, id).await?;
    let target_admin:i64=sqlx::query_scalar("SELECT COUNT(*) FROM user_roles ur JOIN roles r ON r.id=ur.role_id WHERE ur.user_id=? AND r.role_key='admin'").bind(id).fetch_one(&mut *tx).await?;
    if target_admin > 0 {
        let actor_admin:i64=sqlx::query_scalar("SELECT COUNT(*) FROM user_roles ur JOIN roles r ON r.id=ur.role_id JOIN users u ON u.id=ur.user_id WHERE ur.user_id=? AND r.role_key='admin' AND u.is_active=TRUE AND u.account_status='active'").bind(actor).fetch_one(&mut *tx).await?;
        if actor_admin == 0 {
            return Err(AppError::Forbidden);
        }
    }
    let row = sqlx::query("SELECT username,email,is_active,account_status FROM users WHERE id=?")
        .bind(id)
        .fetch_one(&mut *tx)
        .await?;
    let username = input.username.unwrap_or(row.try_get("username")?);
    let email = input.email.unwrap_or(row.try_get("email")?);
    identity(&username, &email)?;
    let status = input
        .account_status
        .unwrap_or(row.try_get("account_status")?);
    if !matches!(
        status.as_str(),
        "active" | "pending" | "blocked" | "deleted"
    ) {
        return Err(AppError::BadRequest("Invalid account_status".into()));
    }
    let active = if status == "active" {
        input.is_active.unwrap_or(row.try_get("is_active")?)
    } else {
        false
    };
    sqlx::query("UPDATE users SET username=?,email=?,is_active=?,account_status=? WHERE id=?")
        .bind(username)
        .bind(email)
        .bind(active)
        .bind(status)
        .bind(id)
        .execute(&mut *tx)
        .await?;
    db::retain_admin(&mut tx).await?;
    sqlx::query("UPDATE refresh_tokens SET revoked_at=UTC_TIMESTAMP(6) WHERE user_id=? AND revoked_at IS NULL")
        .bind(id).execute(&mut *tx).await?;
    tx.commit().await?;
    db::user(pool, id).await
}

/// Read the full nullable profile without exposing account authentication columns.
pub async fn profile(pool: &MySqlPool, id: u64) -> Result<Value, AppError> {
    db::user(pool, id).await?;
    let text: Option<String> = sqlx::query_scalar(&format!(
        "SELECT {} FROM user_profiles WHERE user_id=?",
        db::projection(db::PROFILE, "user_id")
    ))
    .bind(id)
    .fetch_optional(pool)
    .await?;
    match text {
        Some(text) => db::decode(text),
        None => Ok(json!({"id":id.to_string()})),
    }
}

/// Patch nullable profile fields, preserving omitted fields and protecting customer_code from self edits.
pub async fn patch_profile(
    pool: &MySqlPool,
    id: u64,
    value: Value,
    admin: bool,
) -> Result<Value, AppError> {
    let object = db::fields(value, db::PROFILE, admin)?;
    let mut tx = pool.begin().await?;
    db::lock_user(&mut tx, id).await?;
    if let Some(media) = object.get("avatar_media_id").and_then(Value::as_str) {
        let found: Option<u64> = sqlx::query_scalar(
            "SELECT id FROM media_files WHERE id=? AND deleted_at IS NULL FOR UPDATE",
        )
        .bind(
            media
                .parse::<u64>()
                .map_err(|_| AppError::BadRequest("Invalid media ID".into()))?,
        )
        .fetch_optional(&mut *tx)
        .await?;
        if found.is_none() {
            return Err(AppError::BadRequest("Avatar media does not exist".into()));
        }
    }
    sqlx::query("INSERT INTO user_profiles(user_id) VALUES(?) ON DUPLICATE KEY UPDATE user_id=VALUES(user_id)").bind(id).execute(&mut *tx).await?;
    db::patch(&mut tx, "user_profiles", "user_id", id, &object).await?;
    tx.commit().await?;
    profile(pool, id).await
}

/// Change a credential after verifying the currently locked hash; concurrent changes cannot be overwritten.
pub async fn change_password(
    pool: &MySqlPool,
    id: u64,
    input: PasswordChange,
) -> Result<(), AppError> {
    password_policy(&input.new_password)?;
    if input.current_password.len() > 4096 {
        return Err(AppError::BadRequest("Current password is too long".into()));
    }
    let old: String = sqlx::query_scalar("SELECT password_hash FROM users WHERE id=?")
        .bind(id)
        .fetch_optional(pool)
        .await?
        .ok_or(AppError::NotFound)?;
    let expected = old.clone();
    let supplied = input.current_password;
    let valid = tokio::task::spawn_blocking(move || verify_password(&supplied, &expected))
        .await
        .map_err(|_| AppError::InternalServerError("Password worker failed".into()))?
        .map_err(|_| AppError::Unauthorized)?;
    if !valid {
        return Err(AppError::Unauthorized);
    }
    let new = password_hash(input.new_password).await?;
    let mut tx = pool.begin().await?;
    db::lock_user(&mut tx, id).await?;
    let stored: String = sqlx::query_scalar("SELECT password_hash FROM users WHERE id=?")
        .bind(id)
        .fetch_one(&mut *tx)
        .await?;
    if stored != old {
        return Err(AppError::Conflict(
            "Password changed concurrently; retry".into(),
        ));
    }
    sqlx::query("UPDATE users SET password_hash=? WHERE id=?")
        .bind(new)
        .bind(id)
        .execute(&mut *tx)
        .await?;
    sqlx::query("UPDATE refresh_tokens SET revoked_at=UTC_TIMESTAMP(6) WHERE user_id=? AND revoked_at IS NULL").bind(id).execute(&mut *tx).await?;
    tx.commit().await?;
    Ok(())
}

/// List addresses belonging only to the selected account.
pub async fn addresses(pool: &MySqlPool, user: u64, page: Pagination) -> Result<Page, AppError> {
    db::user(pool, user).await?;
    let (page, size, offset) = page.bounds()?;
    let total: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM user_addresses WHERE user_id=?")
        .bind(user)
        .fetch_one(pool)
        .await?;
    let rows: Vec<String> = sqlx::query_scalar(&format!(
        "SELECT {} FROM user_addresses WHERE user_id=? ORDER BY id LIMIT ? OFFSET ?",
        db::projection(db::ADDRESS, "id")
    ))
    .bind(user)
    .bind(size)
    .bind(offset)
    .fetch_all(pool)
    .await?;
    Ok(Page {
        items: rows.into_iter().map(db::decode).collect::<Result<_, _>>()?,
        pagination: PageInfo {
            page,
            per_page: size,
            total: total as u64,
        },
    })
}

/// Read one address with the account predicate embedded in SQL to enforce ownership.
pub async fn address(pool: &MySqlPool, user: u64, id: u64) -> Result<Value, AppError> {
    let text: Option<String> = sqlx::query_scalar(&format!(
        "SELECT {} FROM user_addresses WHERE id=? AND user_id=?",
        db::projection(db::ADDRESS, "id")
    ))
    .bind(id)
    .bind(user)
    .fetch_optional(pool)
    .await?;
    db::decode(text.ok_or(AppError::NotFound)?)
}

/// Create/patch an address while locking its parent; address_type changes cannot break default uniqueness.
pub async fn write_address(
    pool: &MySqlPool,
    user: u64,
    id: Option<u64>,
    value: Value,
) -> Result<Value, AppError> {
    let object = db::fields(value, db::ADDRESS, true)?;
    if id.is_none() && !object.contains_key("address_type") {
        return Err(AppError::BadRequest("address_type is required".into()));
    }
    let mut tx = pool.begin().await?;
    db::lock_user(&mut tx, user).await?;
    let id = if let Some(id) = id {
        let row=sqlx::query("SELECT address_type,is_default FROM user_addresses WHERE id=? AND user_id=? FOR UPDATE").bind(id).bind(user).fetch_optional(&mut *tx).await?.ok_or(AppError::NotFound)?;
        let old: String = row.try_get("address_type")?;
        let default: bool = row.try_get("is_default")?;
        if default
            && object
                .get("address_type")
                .and_then(Value::as_str)
                .is_some_and(|s| s != old)
        {
            sqlx::query("UPDATE user_addresses SET is_default=FALSE WHERE id=?")
                .bind(id)
                .execute(&mut *tx)
                .await?;
        }
        id
    } else {
        sqlx::query("INSERT INTO user_addresses(user_id,address_type) VALUES(?,?)")
            .bind(user)
            .bind(object["address_type"].as_str())
            .execute(&mut *tx)
            .await?
            .last_insert_id()
    };
    db::patch(&mut tx, "user_addresses", "id", id, &object).await?;
    tx.commit().await?;
    address(pool, user, id).await
}

/// Remove an owned address without affecting immutable billing/shipping order snapshots.
pub async fn delete_address(pool: &MySqlPool, user: u64, id: u64) -> Result<(), AppError> {
    let mut tx = pool.begin().await?;
    db::lock_user(&mut tx, user).await?;
    let affected = sqlx::query("DELETE FROM user_addresses WHERE id=? AND user_id=?")
        .bind(id)
        .bind(user)
        .execute(&mut *tx)
        .await?
        .rows_affected();
    if affected != 1 {
        return Err(AppError::NotFound);
    }
    tx.commit().await?;
    Ok(())
}

/// Serialize default-address changes by parent account, keeping one default per billing/shipping type.
pub async fn default_address(pool: &MySqlPool, user: u64, id: u64) -> Result<Value, AppError> {
    let mut tx = pool.begin().await?;
    db::lock_user(&mut tx, user).await?;
    let kind: Option<String> = sqlx::query_scalar(
        "SELECT address_type FROM user_addresses WHERE id=? AND user_id=? FOR UPDATE",
    )
    .bind(id)
    .bind(user)
    .fetch_optional(&mut *tx)
    .await?;
    let kind = kind.ok_or(AppError::NotFound)?;
    sqlx::query("UPDATE user_addresses SET is_default=FALSE WHERE user_id=? AND address_type=?")
        .bind(user)
        .bind(kind)
        .execute(&mut *tx)
        .await?;
    sqlx::query("UPDATE user_addresses SET is_default=TRUE WHERE id=? AND user_id=?")
        .bind(id)
        .bind(user)
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    address(pool, user, id).await
}
