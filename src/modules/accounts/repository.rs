//! Account persistence with allow-listed profile/address columns and transaction-aware writes.
use crate::shared::error::AppError;
use serde_json::{Map, Value, json};
use sqlx::{MySql, MySqlConnection, MySqlPool, QueryBuilder};

/// Nullable profile fields and their schema character limits.
pub const PROFILE: &[(&str, usize)] = &[
    ("first_name", 100),
    ("last_name", 100),
    ("full_name", 255),
    ("phone", 40),
    ("customer_code", 64),
    ("avatar_media_id", 0),
    ("gender", 20),
    ("date_of_birth", 10),
    ("company_name", 255),
    ("tax_number", 50),
    ("website", 255),
    ("bio", 65535),
    ("locale", 20),
    ("timezone", 64),
    ("nickname", 250),
    ("user_nicename", 200),
    ("salutation", 30),
    ("company_industry", 255),
];
/// Address fields are allow-listed so request keys can never become arbitrary SQL identifiers.
pub const ADDRESS: &[(&str, usize)] = &[
    ("address_type", 20),
    ("recipient_name", 255),
    ("phone", 40),
    ("address_line", 500),
    ("ward", 150),
    ("district", 150),
    ("province", 150),
    ("country_code", 2),
    ("postal_code", 20),
    ("first_name", 100),
    ("last_name", 100),
    ("company_name", 255),
    ("email", 320),
    ("fax", 100),
    ("address_line_2", 500),
    ("city", 150),
];

/// Project account fields explicitly; never SELECT or serialize password_hash.
pub const USER_JSON: &str = "JSON_OBJECT('id',CAST(id AS CHAR),'username',username,'email',email,'is_active',is_active=1,'account_status',account_status,'created_at',DATE_FORMAT(created_at,'%Y-%m-%dT%H:%i:%s.%fZ'),'updated_at',DATE_FORMAT(updated_at,'%Y-%m-%dT%H:%i:%s.%fZ'))";

/// Decode JSON built by MariaDB without silently replacing malformed data.
pub fn decode(text: String) -> Result<Value, AppError> {
    serde_json::from_str(&text)
        .map_err(|e| AppError::InternalServerError(format!("Invalid database JSON: {e}")))
}

/// Create an allow-listed JSON projection preserving nullable profile/address fields.
pub fn projection(fields: &[(&str, usize)], id_column: &str) -> String {
    let mut parts = vec![format!("'id',CAST({id_column} AS CHAR)")];
    if id_column == "id" {
        parts.push("'user_id',CAST(user_id AS CHAR)".into());
    }
    for (name, _) in fields {
        parts.push(if *name == "avatar_media_id" {
            format!("'{name}',CAST({name} AS CHAR)")
        } else if *name == "date_of_birth" {
            "'date_of_birth',DATE_FORMAT(date_of_birth,'%Y-%m-%d')".into()
        } else {
            format!("'{name}',{name}")
        });
    }
    if id_column == "id" {
        parts.push("'is_default',is_default=1".into());
    }
    format!("JSON_OBJECT({})", parts.join(","))
}

/// Read a safe account projection or return a resource-level not found error.
pub async fn user(pool: &MySqlPool, id: u64) -> Result<Value, AppError> {
    let text: Option<String> =
        sqlx::query_scalar(&format!("SELECT {USER_JSON} FROM users WHERE id=?"))
            .bind(id)
            .fetch_optional(pool)
            .await?;
    decode(text.ok_or(AppError::NotFound)?)
}

/// Lock the parent account before checking ownership or changing a dependent aggregate.
pub async fn lock_user(connection: &mut MySqlConnection, id: u64) -> Result<(), AppError> {
    let found: Option<u64> = sqlx::query_scalar("SELECT id FROM users WHERE id=? FOR UPDATE")
        .bind(id)
        .fetch_optional(connection)
        .await?;
    found.ok_or(AppError::NotFound).map(|_| ())
}

/// Serialize account administration by locking the stable seeded admin role before users.
/// All writers that can remove an administrator must take this lock first.
pub async fn lock_admins(connection: &mut MySqlConnection) -> Result<(), AppError> {
    let found: Option<u64> =
        sqlx::query_scalar("SELECT id FROM roles WHERE role_key='admin' FOR UPDATE")
            .fetch_optional(connection)
            .await?;
    found
        .ok_or_else(|| AppError::InternalServerError("Admin role is missing".into()))
        .map(|_| ())
}

/// Verify the transaction still contains one active, nondeleted administrator.
pub async fn retain_admin(connection: &mut MySqlConnection) -> Result<(), AppError> {
    let count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM users u JOIN user_roles ur ON ur.user_id=u.id JOIN roles r ON r.id=ur.role_id WHERE r.role_key='admin' AND u.is_active=1 AND u.account_status='active'")
        .fetch_one(connection).await?;
    if count == 0 {
        return Err(AppError::Conflict(
            "Cannot remove the last active administrator".into(),
        ));
    }
    Ok(())
}

/// Validate and normalize a partial object while retaining explicit nulls for field clearing.
pub fn fields(
    value: Value,
    allowed: &[(&str, usize)],
    administrator: bool,
) -> Result<Map<String, Value>, AppError> {
    let mut object = value
        .as_object()
        .cloned()
        .ok_or_else(|| AppError::BadRequest("Expected a JSON object".into()))?;
    if object.is_empty() {
        return Err(AppError::BadRequest(
            "At least one field is required".into(),
        ));
    }
    for (key, value) in &mut object {
        let Some((_, max)) = allowed.iter().find(|(name, _)| name == key) else {
            return Err(AppError::BadRequest(format!("Unsupported field: {key}")));
        };
        if key == "customer_code" && !administrator {
            return Err(AppError::Forbidden);
        }
        if value.is_null() {
            continue;
        }
        if key == "avatar_media_id" {
            let id = value
                .as_str()
                .and_then(|v| v.parse::<u64>().ok())
                .filter(|v| *v > 0)
                .ok_or_else(|| {
                    AppError::BadRequest(
                        "avatar_media_id must be a positive ID string or null".into(),
                    )
                })?;
            *value = json!(id.to_string());
            continue;
        }
        let text = value
            .as_str()
            .ok_or_else(|| AppError::BadRequest(format!("{key} must be a string or null")))?;
        if text.chars().count() > *max || text.contains('\0') {
            return Err(AppError::BadRequest(format!(
                "Invalid length/value for {key}"
            )));
        }
        match key.as_str() {
            "date_of_birth" => {
                chrono::NaiveDate::parse_from_str(text, "%Y-%m-%d")
                    .map_err(|_| AppError::BadRequest("Invalid date_of_birth".into()))?;
            }
            "timezone" => {
                text.parse::<chrono_tz::Tz>()
                    .map_err(|_| AppError::BadRequest("Invalid timezone".into()))?;
            }
            "website" if !text.is_empty() => {
                let url = url::Url::parse(text)
                    .map_err(|_| AppError::BadRequest("Invalid website URL".into()))?;
                if !matches!(url.scheme(), "https" | "http")
                    || url.host_str().is_none()
                    || !url.username().is_empty()
                    || url.password().is_some()
                {
                    return Err(AppError::BadRequest("Invalid website URL".into()));
                }
            }
            "email" if !text.contains('@') => {
                return Err(AppError::BadRequest("Invalid email".into()));
            }
            "country_code" if text.len() != 2 || !text.bytes().all(|b| b.is_ascii_uppercase()) => {
                return Err(AppError::BadRequest(
                    "country_code must be two uppercase letters".into(),
                ));
            }
            "address_type" if !matches!(text, "billing" | "shipping") => {
                return Err(AppError::BadRequest(
                    "address_type must be billing or shipping".into(),
                ));
            }
            "customer_code" if text.is_empty() => {
                return Err(AppError::BadRequest("customer_code cannot be empty".into()));
            }
            _ => (),
        }
    }
    if object.get("address_type").is_some_and(Value::is_null) {
        return Err(AppError::BadRequest("address_type cannot be null".into()));
    }
    Ok(object)
}

/// Bind allow-listed scalar fields; all values remain prepared-statement parameters.
pub async fn patch(
    connection: &mut MySqlConnection,
    table: &str,
    key: &str,
    id: u64,
    object: &Map<String, Value>,
) -> Result<(), AppError> {
    let mut query = QueryBuilder::<MySql>::new(format!("UPDATE {table} SET "));
    let mut separated = query.separated(",");
    for (name, value) in object {
        separated.push(format!("`{name}`="));
        separated.push_bind_unseparated(value.as_str().map(str::to_owned));
    }
    query.push(format!(" WHERE {key}=")).push_bind(id);
    query.build().execute(connection).await?;
    Ok(())
}
