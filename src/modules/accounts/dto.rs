//! Safe account request/response contracts; database password and token hashes never leave this module.
use crate::shared::error::AppError;
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// Bound account collection sizes before querying MariaDB.
#[derive(Debug, Deserialize, Default)]
#[serde(deny_unknown_fields)]
pub struct Pagination {
    pub page: Option<u64>,
    pub per_page: Option<u64>,
}
impl Pagination {
    /// Reject invalid pagination instead of allocating an unbounded result.
    pub fn bounds(&self) -> Result<(u64, u64, u64), AppError> {
        let page = self.page.unwrap_or(1);
        let size = self.per_page.unwrap_or(20);
        if page == 0 || !(1..=100).contains(&size) || page > 1_000_000 {
            return Err(AppError::BadRequest(
                "page must be 1..1000000 and per_page 1..100".into(),
            ));
        }
        Ok((page, size, (page - 1) * size))
    }
}

/// List metadata shared by account resources.
#[derive(Serialize)]
pub struct Page {
    pub items: Vec<Value>,
    pub pagination: PageInfo,
}
/// Stable page metadata independent of database row representation.
#[derive(Serialize)]
pub struct PageInfo {
    pub page: u64,
    pub per_page: u64,
    pub total: u64,
}

/// Administrator-created account; roles are assigned through the separately protected relation endpoint.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CreateUser {
    pub username: String,
    pub email: String,
    pub password: String,
}

/// User identity fields safe for account administration; deleted accounts cannot be reactivated implicitly.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AccountPatch {
    pub username: Option<String>,
    pub email: Option<String>,
    pub is_active: Option<bool>,
    pub account_status: Option<String>,
}

/// Password change requires the current credential and revokes all refresh tokens.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PasswordChange {
    pub current_password: String,
    pub new_password: String,
}

/// Role administration does not accept user assignments through the role payload.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RoleInput {
    pub role_key: String,
    pub name: String,
    pub description: Option<String>,
}

/// Atomic assignment replacement with bounded, explicit identifiers.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RoleAssignments {
    pub role_ids: Vec<String>,
}

/// Permission keys must refer to the application-owned catalog.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PermissionAssignments {
    pub permission_keys: Vec<String>,
}
