//! Thin account HTTP adapters; validation, ownership and transactional rules remain in services.
use super::{dto::*, rbac, repository, service as svc};
use crate::shared::http::Payload;
use crate::{
    app_state::AppState, modules::auth::middleware::AuthenticatedUser, shared::error::AppError,
};
use axum::{
    Extension, Json,
    extract::{Path, Query, State},
    http::StatusCode,
};
use serde_json::Value;

/// Return the authenticated account without credential hashes.
pub async fn me(
    State(state): State<AppState>,
    Extension(actor): Extension<AuthenticatedUser>,
) -> Result<Json<Value>, AppError> {
    Ok(Json(repository::user(&state.db, actor.id).await?))
}
/// Read the authenticated account's full profile.
pub async fn my_profile(
    State(state): State<AppState>,
    Extension(actor): Extension<AuthenticatedUser>,
) -> Result<Json<Value>, AppError> {
    Ok(Json(svc::profile(&state.db, actor.id).await?))
}
/// Patch only self-service profile fields; explicit null clears a nullable value.
pub async fn patch_my_profile(
    State(state): State<AppState>,
    Extension(actor): Extension<AuthenticatedUser>,
    Payload(value): Payload<Value>,
) -> Result<Json<Value>, AppError> {
    Ok(Json(
        svc::patch_profile(&state.db, actor.id, value, false).await?,
    ))
}
/// Verify and replace the current password, revoking refresh sessions.
pub async fn change_password(
    State(state): State<AppState>,
    Extension(actor): Extension<AuthenticatedUser>,
    Payload(value): Payload<PasswordChange>,
) -> Result<StatusCode, AppError> {
    svc::change_password(&state.db, actor.id, value).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// List owned addresses.
pub async fn my_addresses(
    State(state): State<AppState>,
    Extension(actor): Extension<AuthenticatedUser>,
    Query(page): Query<Pagination>,
) -> Result<Json<Page>, AppError> {
    Ok(Json(svc::addresses(&state.db, actor.id, page).await?))
}

/// Read one owned address.
pub async fn my_address(
    State(state): State<AppState>,
    Extension(actor): Extension<AuthenticatedUser>,
    Path(id): Path<u64>,
) -> Result<Json<Value>, AppError> {
    Ok(Json(svc::address(&state.db, actor.id, id).await?))
}

/// Create an address owned by the authenticated account.
pub async fn create_my_address(
    State(state): State<AppState>,
    Extension(actor): Extension<AuthenticatedUser>,
    Payload(value): Payload<Value>,
) -> Result<Json<Value>, AppError> {
    Ok(Json(
        svc::write_address(&state.db, actor.id, None, value).await?,
    ))
}

/// Patch an address only when it belongs to the authenticated account.
pub async fn patch_my_address(
    State(state): State<AppState>,
    Extension(actor): Extension<AuthenticatedUser>,
    Path(id): Path<u64>,
    Payload(value): Payload<Value>,
) -> Result<Json<Value>, AppError> {
    Ok(Json(
        svc::write_address(&state.db, actor.id, Some(id), value).await?,
    ))
}

/// Delete an owned address without touching order snapshots.
pub async fn delete_my_address(
    State(state): State<AppState>,
    Extension(actor): Extension<AuthenticatedUser>,
    Path(id): Path<u64>,
) -> Result<StatusCode, AppError> {
    svc::delete_address(&state.db, actor.id, id).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// Set the owned address as default under its parent account lock.
pub async fn default_my_address(
    State(state): State<AppState>,
    Extension(actor): Extension<AuthenticatedUser>,
    Path(id): Path<u64>,
) -> Result<Json<Value>, AppError> {
    Ok(Json(svc::default_address(&state.db, actor.id, id).await?))
}

/// List accounts through a safe paginated projection.
pub async fn users(
    State(state): State<AppState>,
    Extension(actor): Extension<AuthenticatedUser>,
    Query(page): Query<Pagination>,
) -> Result<Json<Page>, AppError> {
    svc::permission(&state.db, &actor, "users.view").await?;
    Ok(Json(svc::list(&state.db, page).await?))
}

/// Read an administrative account detail.
pub async fn user(
    State(state): State<AppState>,
    Extension(actor): Extension<AuthenticatedUser>,
    Path(id): Path<u64>,
) -> Result<Json<Value>, AppError> {
    svc::permission(&state.db, &actor, "users.view").await?;
    Ok(Json(repository::user(&state.db, id).await?))
}

/// Create a customer account using a validated Argon2 credential.
pub async fn create_user(
    State(state): State<AppState>,
    Extension(actor): Extension<AuthenticatedUser>,
    Payload(value): Payload<CreateUser>,
) -> Result<Json<Value>, AppError> {
    svc::permission(&state.db, &actor, "users.manage").await?;
    Ok(Json(svc::create(&state.db, value).await?))
}

/// Update identity/state with last-administrator protection.
pub async fn patch_user(
    State(state): State<AppState>,
    Extension(actor): Extension<AuthenticatedUser>,
    Path(id): Path<u64>,
    Payload(value): Payload<AccountPatch>,
) -> Result<Json<Value>, AppError> {
    svc::permission(&state.db, &actor, "users.manage").await?;
    Ok(Json(svc::update(&state.db, actor.id, id, value).await?))
}

/// Soft-delete an account and revoke refresh sessions.
pub async fn delete_user(
    State(state): State<AppState>,
    Extension(actor): Extension<AuthenticatedUser>,
    Path(id): Path<u64>,
) -> Result<Json<Value>, AppError> {
    svc::permission(&state.db, &actor, "users.manage").await?;
    Ok(Json(
        svc::update(
            &state.db,
            actor.id,
            id,
            AccountPatch {
                username: None,
                email: None,
                is_active: Some(false),
                account_status: Some("deleted".into()),
            },
        )
        .await?,
    ))
}

/// Read an administrative profile.
pub async fn profile(
    State(state): State<AppState>,
    Extension(actor): Extension<AuthenticatedUser>,
    Path(id): Path<u64>,
) -> Result<Json<Value>, AppError> {
    svc::permission(&state.db, &actor, "users.view").await?;
    Ok(Json(svc::profile(&state.db, id).await?))
}

/// Patch full profile fields including administrator-managed customer code.
pub async fn patch_profile(
    State(state): State<AppState>,
    Extension(actor): Extension<AuthenticatedUser>,
    Path(id): Path<u64>,
    Payload(value): Payload<Value>,
) -> Result<Json<Value>, AppError> {
    svc::permission(&state.db, &actor, "users.manage").await?;
    Ok(Json(svc::patch_profile(&state.db, id, value, true).await?))
}

/// List addresses for the specified account.
pub async fn addresses(
    State(state): State<AppState>,
    Extension(actor): Extension<AuthenticatedUser>,
    Path(id): Path<u64>,
    Query(page): Query<Pagination>,
) -> Result<Json<Page>, AppError> {
    svc::permission(&state.db, &actor, "users.view").await?;
    Ok(Json(svc::addresses(&state.db, id, page).await?))
}

/// Read an address scoped to its parent account.
pub async fn address(
    State(state): State<AppState>,
    Extension(actor): Extension<AuthenticatedUser>,
    Path((user, id)): Path<(u64, u64)>,
) -> Result<Json<Value>, AppError> {
    svc::permission(&state.db, &actor, "users.view").await?;
    Ok(Json(svc::address(&state.db, user, id).await?))
}

/// Create an address scoped to its parent account.
pub async fn create_address(
    State(state): State<AppState>,
    Extension(actor): Extension<AuthenticatedUser>,
    Path(id): Path<u64>,
    Payload(value): Payload<Value>,
) -> Result<Json<Value>, AppError> {
    svc::permission(&state.db, &actor, "users.manage").await?;
    Ok(Json(svc::write_address(&state.db, id, None, value).await?))
}

/// Patch an address after checking parent ownership.
pub async fn patch_address(
    State(state): State<AppState>,
    Extension(actor): Extension<AuthenticatedUser>,
    Path((user, id)): Path<(u64, u64)>,
    Payload(value): Payload<Value>,
) -> Result<Json<Value>, AppError> {
    svc::permission(&state.db, &actor, "users.manage").await?;
    Ok(Json(
        svc::write_address(&state.db, user, Some(id), value).await?,
    ))
}

/// Delete an address after checking parent ownership.
pub async fn delete_address(
    State(state): State<AppState>,
    Extension(actor): Extension<AuthenticatedUser>,
    Path((user, id)): Path<(u64, u64)>,
) -> Result<StatusCode, AppError> {
    svc::permission(&state.db, &actor, "users.manage").await?;
    svc::delete_address(&state.db, user, id).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// Change a parent account default address atomically.
pub async fn default_address(
    State(state): State<AppState>,
    Extension(actor): Extension<AuthenticatedUser>,
    Path((user, id)): Path<(u64, u64)>,
) -> Result<Json<Value>, AppError> {
    svc::permission(&state.db, &actor, "users.manage").await?;
    Ok(Json(svc::default_address(&state.db, user, id).await?))
}

/// Read role definitions.
pub async fn roles(
    State(state): State<AppState>,
    Extension(actor): Extension<AuthenticatedUser>,
) -> Result<Json<Value>, AppError> {
    svc::permission(&state.db, &actor, "roles.view").await?;
    Ok(Json(rbac::list(&state.db, false).await?))
}

/// Read one role definition.
pub async fn role(
    State(state): State<AppState>,
    Extension(actor): Extension<AuthenticatedUser>,
    Path(id): Path<u64>,
) -> Result<Json<Value>, AppError> {
    svc::permission(&state.db, &actor, "roles.view").await?;
    Ok(Json(rbac::role(&state.db, id).await?))
}

/// Create a custom role without assigning privileges.
pub async fn create_role(
    State(state): State<AppState>,
    Extension(actor): Extension<AuthenticatedUser>,
    Payload(value): Payload<RoleInput>,
) -> Result<Json<Value>, AppError> {
    svc::permission(&state.db, &actor, "roles.manage").await?;
    Ok(Json(rbac::create(&state.db, value).await?))
}

/// Modify a custom role while preserving seeded system roles.
pub async fn patch_role(
    State(state): State<AppState>,
    Extension(actor): Extension<AuthenticatedUser>,
    Path(id): Path<u64>,
    Payload(value): Payload<RoleInput>,
) -> Result<Json<Value>, AppError> {
    svc::permission(&state.db, &actor, "roles.manage").await?;
    Ok(Json(rbac::update(&state.db, id, value).await?))
}

/// Delete only unassigned custom roles.
pub async fn delete_role(
    State(state): State<AppState>,
    Extension(actor): Extension<AuthenticatedUser>,
    Path(id): Path<u64>,
) -> Result<StatusCode, AppError> {
    svc::permission(&state.db, &actor, "roles.manage").await?;
    rbac::delete(&state.db, id).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// Read an account role relation.
pub async fn user_roles(
    State(state): State<AppState>,
    Extension(actor): Extension<AuthenticatedUser>,
    Path(id): Path<u64>,
) -> Result<Json<Value>, AppError> {
    svc::permission(&state.db, &actor, "roles.view").await?;
    Ok(Json(rbac::user_roles(&state.db, id).await?))
}

/// Replace roles only through a live superuser guarded transaction.
pub async fn replace_user_roles(
    State(state): State<AppState>,
    Extension(actor): Extension<AuthenticatedUser>,
    Path(id): Path<u64>,
    Payload(value): Payload<RoleAssignments>,
) -> Result<Json<Value>, AppError> {
    svc::permission(&state.db, &actor, "roles.manage").await?;
    Ok(Json(
        rbac::replace_user_roles(&state.db, actor.id, id, value).await?,
    ))
}

/// Read a role permission relation.
pub async fn permissions(
    State(state): State<AppState>,
    Extension(actor): Extension<AuthenticatedUser>,
    Path(id): Path<u64>,
) -> Result<Json<Value>, AppError> {
    svc::permission(&state.db, &actor, "roles.view").await?;
    Ok(Json(rbac::permissions(&state.db, id).await?))
}

/// Replace custom-role permission assignments through a guarded transaction.
pub async fn replace_permissions(
    State(state): State<AppState>,
    Extension(actor): Extension<AuthenticatedUser>,
    Path(id): Path<u64>,
    Payload(value): Payload<PermissionAssignments>,
) -> Result<Json<Value>, AppError> {
    svc::permission(&state.db, &actor, "roles.manage").await?;
    Ok(Json(
        rbac::replace_permissions(&state.db, actor.id, id, value).await?,
    ))
}

/// Read the application-defined permission catalog.
pub async fn permission_catalog(
    State(state): State<AppState>,
    Extension(actor): Extension<AuthenticatedUser>,
) -> Result<Json<Value>, AppError> {
    svc::permission(&state.db, &actor, "roles.view").await?;
    Ok(Json(rbac::list(&state.db, true).await?))
}

/// Allow a user to change only their username; email verification and administrative state stay separate.
pub async fn patch_me(
    State(state): State<AppState>,
    Extension(actor): Extension<AuthenticatedUser>,
    Payload(input): Payload<Value>,
) -> Result<Json<Value>, AppError> {
    let object = input
        .as_object()
        .filter(|o| o.len() == 1 && o.contains_key("username"))
        .ok_or_else(|| AppError::BadRequest("Only username may be changed here".into()))?;
    let username = object["username"]
        .as_str()
        .ok_or_else(|| AppError::BadRequest("username must be a string".into()))?;
    Ok(Json(
        svc::update(
            &state.db,
            actor.id,
            actor.id,
            AccountPatch {
                username: Some(username.into()),
                email: None,
                is_active: None,
                account_status: None,
            },
        )
        .await?,
    ))
}
/// List active refresh grants using their stable earliest database row ID; never expose token hashes/family values.
pub async fn sessions(
    State(state): State<AppState>,
    Extension(actor): Extension<AuthenticatedUser>,
    Query(page): Query<Pagination>,
) -> Result<Json<Page>, AppError> {
    let (page, size, offset) = page.bounds()?;
    let total:i64=sqlx::query_scalar("SELECT COUNT(DISTINCT token_family_id) FROM refresh_tokens WHERE user_id=? AND revoked_at IS NULL AND expires_at>UTC_TIMESTAMP(6)").bind(actor.id).fetch_one(&state.db).await?;
    let rows:Vec<String>=sqlx::query_scalar("SELECT JSON_OBJECT('id',CAST((SELECT MIN(t.id) FROM refresh_tokens t WHERE t.user_id=r.user_id AND t.token_family_id=r.token_family_id) AS CHAR),'created_at',DATE_FORMAT(MIN(r.created_at),'%Y-%m-%dT%H:%i:%s.%fZ'),'expires_at',DATE_FORMAT(MAX(r.expires_at),'%Y-%m-%dT%H:%i:%s.%fZ')) FROM refresh_tokens r WHERE r.user_id=? AND r.revoked_at IS NULL AND r.expires_at>UTC_TIMESTAMP(6) GROUP BY r.user_id,r.token_family_id ORDER BY MIN(r.id) LIMIT ? OFFSET ?").bind(actor.id).bind(size).bind(offset).fetch_all(&state.db).await?;
    Ok(Json(Page {
        items: rows
            .into_iter()
            .map(repository::decode)
            .collect::<Result<_, _>>()?,
        pagination: PageInfo {
            page,
            per_page: size,
            total: total as u64,
        },
    }))
}
/// Revoke only a refresh family owned by the requesting account without disclosing its internal family identifier.
pub async fn revoke_session(
    State(state): State<AppState>,
    Extension(actor): Extension<AuthenticatedUser>,
    Path(id): Path<u64>,
) -> Result<StatusCode, AppError> {
    let mut tx = state.db.begin().await?;
    repository::lock_user(&mut tx, actor.id).await?;
    let family: Option<String> = sqlx::query_scalar(
        "SELECT token_family_id FROM refresh_tokens WHERE id=? AND user_id=? FOR UPDATE",
    )
    .bind(id)
    .bind(actor.id)
    .fetch_optional(&mut *tx)
    .await?;
    let family = family.ok_or(AppError::NotFound)?;
    sqlx::query("UPDATE refresh_tokens SET revoked_at=UTC_TIMESTAMP(6) WHERE user_id=? AND token_family_id=? AND revoked_at IS NULL").bind(actor.id).bind(family).execute(&mut *tx).await?;
    tx.commit().await?;
    Ok(StatusCode::NO_CONTENT)
}
