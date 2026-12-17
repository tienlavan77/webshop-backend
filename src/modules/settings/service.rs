//! Shared shop settings service validates values, resolves defaults and writes batches atomically.
use super::{
    dto::{Issue, SettingsError},
    registry, repository,
};
use crate::shared::error::AppError;
use serde_json::{Map, Value, json};
use sqlx::{MySqlConnection, MySqlPool};

/// Validate requested keys before touching database records, collecting every field error.
pub fn prepare(values: Map<String, Value>) -> Result<Map<String, Value>, SettingsError> {
    let catalog = registry::definitions();
    let mut result = Map::new();
    let mut issues = Vec::new();
    for (key, value) in values {
        match catalog.iter().find(|def| def.key == key) {
            None => issues.push(Issue {
                key,
                code: "unknown_key",
                message: "Setting is not editable".into(),
            }),
            Some(def) => match registry::validate(def, &value) {
                Ok(value) => {
                    result.insert(key, value);
                }
                Err(message) => issues.push(Issue {
                    key,
                    code: "invalid_value",
                    message,
                }),
            },
        }
    }
    if issues.is_empty() {
        if result.contains_key("shop.thousand_separator")
            && result.contains_key("shop.decimal_separator")
        {
            validate_separators(&result)?;
        }
        Ok(result)
    } else {
        Err(SettingsError::Validation(issues))
    }
}

/// Reject ambiguous number formats using the two effective separator values.
fn validate_separators(values: &Map<String, Value>) -> Result<(), SettingsError> {
    let thousands = values
        .get("shop.thousand_separator")
        .and_then(Value::as_str)
        .unwrap_or(".");
    let decimal = values
        .get("shop.decimal_separator")
        .and_then(Value::as_str)
        .unwrap_or(",");
    if thousands == decimal {
        return Err(SettingsError::Validation(
            ["shop.thousand_separator", "shop.decimal_separator"]
                .into_iter()
                .map(|key| Issue {
                    key: key.into(),
                    code: "separator_conflict",
                    message: "Thousands and decimal separators must differ".into(),
                })
                .collect(),
        ));
    }
    Ok(())
}

/// Serialize separator updates against their stored counterparts and validate the resulting pair.
/// Default rows are created inside the transaction, so check mode and failed updates leave no changes.
async fn lock_separators(
    conn: &mut MySqlConnection,
    values: &Map<String, Value>,
) -> Result<(), SettingsError> {
    let mut effective = Map::new();
    for (key, default) in [
        ("shop.decimal_separator", ","),
        ("shop.thousand_separator", "."),
    ] {
        repository::put(conn, key, &json!(default), true).await?;
        let stored: String = sqlx::query_scalar("SELECT CAST(data AS CHAR CHARACTER SET utf8mb4) FROM settings WHERE `key`=? FOR UPDATE")
            .bind(key).fetch_one(&mut *conn).await?;
        effective.insert(
            key.into(),
            serde_json::from_str(&stored).map_err(|_| {
                AppError::InternalServerError("Invalid stored separator JSON".into())
            })?,
        );
    }
    effective.extend(values.clone());
    let effective = prepare(effective)?;
    validate_separators(&effective)
}

/// Lock media references before settings writes, serializing with media deletion.
pub async fn validate_media(
    conn: &mut MySqlConnection,
    values: &Map<String, Value>,
) -> Result<(), SettingsError> {
    let mut issues = Vec::new();
    // Sort IDs to keep lock acquisition consistent across batches.
    let mut refs: Vec<_> = values
        .iter()
        .filter(|(k, _)| matches!(k.as_str(), "site.logo_media_id" | "site.favicon_media_id"))
        .filter_map(|(k, v)| {
            v.as_str()
                .and_then(|s| s.parse::<u64>().ok())
                .map(|id| (id, k))
        })
        .collect();
    refs.sort();
    for (id, key) in refs {
        let found: Option<u64> = sqlx::query_scalar("SELECT id FROM media_files WHERE id=? AND deleted_at IS NULL AND status='active' AND mime_type LIKE 'image/%' FOR UPDATE").bind(id).fetch_optional(&mut *conn).await?;
        if found.is_none() {
            issues.push(Issue {
                key: key.clone(),
                code: "invalid_media",
                message: "Expected an existing image that is not deleted".into(),
            });
        }
    }
    if issues.is_empty() {
        Ok(())
    } else {
        Err(SettingsError::Validation(issues))
    }
}

/// Apply all changes in one transaction; check mode validates but always rolls back.
pub async fn apply(
    pool: &MySqlPool,
    values: Map<String, Value>,
    check: bool,
    missing_only: bool,
) -> Result<Value, SettingsError> {
    let mut values = prepare(values)?;
    let mut tx = pool.begin().await?;
    if missing_only {
        for key in values.keys().cloned().collect::<Vec<_>>() {
            let exists: Option<u64> = sqlx::query_scalar("SELECT id FROM settings WHERE `key`=?")
                .bind(&key)
                .fetch_optional(&mut *tx)
                .await?;
            if exists.is_some() {
                values.remove(&key);
            }
        }
    }
    if values.contains_key("shop.thousand_separator")
        || values.contains_key("shop.decimal_separator")
    {
        lock_separators(&mut tx, &values).await?;
    }
    validate_media(&mut tx, &values).await?;
    if check {
        tx.rollback().await?;
    } else {
        for (key, value) in &values {
            repository::put(&mut tx, key, value, missing_only).await?;
        }
        tx.commit().await?;
    }
    Ok(json!({"settings":values}))
}

/// Resolve a reviewed group or reject mistyped filters.
pub fn validate_group(group: Option<&str>) -> Result<(), AppError> {
    if group.is_some_and(|g| !registry::definitions().iter().any(|d| d.group == g)) {
        return Err(AppError::BadRequest("Unknown settings group".into()));
    }
    Ok(())
}

/// Diagnose stored media references without locking or exposing deleted files publicly.
async fn media_error(
    pool: &MySqlPool,
    def: &registry::Definition,
    value: &Value,
) -> Result<Option<String>, AppError> {
    if def.kind != "media" || value.is_null() {
        return Ok(None);
    }
    let Some(id) = value.as_str().and_then(|v| v.parse::<u64>().ok()) else {
        return Ok(Some("Invalid media ID".into()));
    };
    let found: Option<u64> = sqlx::query_scalar("SELECT id FROM media_files WHERE id=? AND deleted_at IS NULL AND status='active' AND mime_type LIKE 'image/%'")
        .bind(id).fetch_optional(pool).await?;
    Ok(found
        .is_none()
        .then(|| "Referenced image is missing, inactive or deleted".into()))
}

/// Return valid effective values with safe defaults; corrupt stored values are visible in schema diagnostics.
pub async fn values(
    pool: &MySqlPool,
    group: Option<&str>,
    public: bool,
) -> Result<Value, AppError> {
    validate_group(group)?;
    let stored = repository::stored(pool).await?;
    let mut result = Map::new();
    for def in registry::definitions() {
        if group.is_some_and(|g| g != def.group) || (public && !def.public) {
            continue;
        }
        let value = match stored.get(def.key) {
            Some(value) => match registry::validate(&def, value) {
                Ok(v) => v,
                Err(_) => {
                    if public {
                        continue;
                    }
                    value.clone()
                }
            },
            None => {
                if def.key == "shop.address" {
                    registry::address(&effective_country(&stored))
                } else {
                    def.default.clone().unwrap_or(Value::Null)
                }
            }
        };
        if public && media_error(pool, &def, &value).await?.is_some() {
            continue;
        }
        result.insert(def.key.into(), value);
    }
    Ok(result.into())
}

/// Select a valid stored shop country for address defaults.
fn effective_country(stored: &Map<String, Value>) -> String {
    let def = registry::definitions()
        .into_iter()
        .find(|def| def.key == "shop.country")
        .expect("country setting exists");
    stored
        .get("shop.country")
        .and_then(|value| registry::validate(&def, value).ok())
        .and_then(|v| v.as_str().map(str::to_owned))
        .unwrap_or_else(|| "VN".into())
}

/// Return metadata and stored validity without exposing internal settings.
pub async fn schema(pool: &MySqlPool) -> Result<Value, AppError> {
    let stored = repository::stored(pool).await?;
    let mut result = Vec::new();
    for def in registry::definitions() {
        let mut issue = stored
            .get(def.key)
            .and_then(|v| registry::validate(&def, v).err());
        if issue.is_none() {
            if let Some(value) = stored.get(def.key) {
                issue = media_error(pool, &def, value).await?;
            }
        }
        let configured = stored.contains_key(def.key);
        let mut item = serde_json::to_value(&def).expect("catalog serializes");
        item["editable"] = json!(true);
        item["required"] = json!(matches!(def.key, "site.name" | "site.url"));
        item["constraints"] = match def.key {
            "shop.number_of_decimals" => json!({"minimum":0,"maximum":4}),
            "site.url" => json!({"format":"http-url", "credentials":false}),
            "site.timezone" => json!({"format":"iana-timezone"}),
            "shop.email" => json!({"format":"email", "allow_empty":true}),
            "shop.address" => {
                json!({"additional_properties":false,"required":["address_line","address_line_2","ward","province","country_code","postal_code"],"max_lengths":{"address_line":500,"address_line_2":500,"ward":150,"province":150,"country_code":2,"postal_code":20}})
            }
            _ if def.kind == "media" => {
                json!({"nullable":true,"format":"positive-id-string","active_image":true})
            }
            _ => json!({}),
        };
        item["configured"] = json!(configured);
        item["valid"] = json!(issue.is_none() && (configured || def.default.is_some()));
        item["error"] = json!(issue.or_else(|| {
            (!configured && def.default.is_none()).then(|| "Not configured".into())
        }));
        if def.key == "shop.address" {
            item["default"] = registry::address(&effective_country(&stored));
        }
        result.push(item);
    }
    Ok(Value::Array(result))
}

/// Fill missing default keys without overwriting existing site configuration.
pub async fn init(pool: &MySqlPool, check: bool) -> Result<Value, SettingsError> {
    let stored = repository::stored(pool).await?;
    let mut defaults = Map::new();
    let mut required = Vec::new();
    for def in registry::definitions() {
        if stored.contains_key(def.key) {
            continue;
        }
        if let Some(value) = def.default {
            defaults.insert(
                def.key.into(),
                if def.key == "shop.address" {
                    registry::address(&effective_country(&stored))
                } else {
                    value
                },
            );
        } else if matches!(def.key, "site.name" | "site.url") {
            required.push(def.key);
        }
    }
    let mut result = apply(pool, defaults, check, true).await?;
    result["missing_required"] = json!(required);
    Ok(result)
}
