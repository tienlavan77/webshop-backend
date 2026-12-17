//! Complete registered-user snapshots and explicit profile/address transformations.
//! Snapshot user đăng ký và ánh xạ hồ sơ/địa chỉ tường minh; không lấy dữ liệu guest.
use super::{
    super::{source::WordPressSource, transformer::php_serialized},
    common,
};
use chrono::NaiveDateTime;
use serde::Serialize;
use sqlx::{Acquire, Row};
use std::collections::{BTreeMap, BTreeSet};

pub type Fields = BTreeMap<&'static str, Option<String>>;

/// User identity and relevant metadata from one consistent source transaction.
/// Identity và metadata user từ cùng transaction nguồn nhất quán.
pub struct User {
    pub id: u64,
    pub username: String,
    pub email: String,
    pub password: String,
    pub registered: NaiveDateTime,
    pub status: i32,
    pub display: String,
    pub nicename: String,
    pub website: String,
    pub meta: BTreeMap<String, String>,
}

/// Enforce mandatory identity fields and schema bounds without trimming or rewriting source values.
pub fn validate_identity(user: &User) -> Result<(), String> {
    if user.username.trim().is_empty()
        || user.username.chars().count() > 100
        || user.email.chars().count() > 191
        || user.password.is_empty()
        || user.password.chars().count() > 255
    {
        return Err(format!(
            "user source ID {}: invalid required identity or schema length; source values were not changed",
            user.id
        ));
    }
    Ok(())
}

/// Count every source metadata key without persisting sensitive values.
/// Đếm từng key metadata nguồn, không lưu giá trị nhạy cảm vào audit.
pub type Audit = BTreeMap<String, u64>;

/// Classify explicitly mapped fields, excluded secrets and deferred metadata.
/// Phân loại trường đã ánh xạ, secret bị loại và metadata chờ review.
pub fn disposition(key: &str, prefix: &str) -> (&'static str, Option<&'static str>) {
    if key == format!("{prefix}capabilities") {
        return ("mapped", Some("user_roles"));
    }
    if matches!(
        key,
        "first_name"
            | "last_name"
            | "nickname"
            | "description"
            | "locale"
            | "billing_company"
            | "billing_industry"
            | "billing_phone"
            | "billing_taxcode"
            | "billing_sex"
            | "shipping_phone"
    ) {
        return ("mapped", Some("user_profiles/user_addresses"));
    }
    if ["billing_", "shipping_"].iter().any(|p| {
        key.strip_prefix(p).is_some_and(|k| {
            matches!(
                k,
                "first_name"
                    | "last_name"
                    | "company"
                    | "email"
                    | "phone"
                    | "fax"
                    | "address_1"
                    | "address_2"
                    | "city"
                    | "state"
                    | "country"
                    | "postcode"
            )
        })
    }) {
        return ("mapped", Some("user_addresses"));
    }
    if key.contains("token")
        || key.contains("secret")
        || key.contains("password")
        || key == "_consumer_key"
        || key.starts_with("_woocommerce_persistent_cart_")
        || key == format!("{prefix}user_level")
    {
        return ("excluded", None);
    }
    ("review", None)
}

/// Read source users and usermeta without joining rows into duplicate identities.
/// Đọc users/usermeta riêng, không JOIN làm nhân bản user.
pub async fn load(source: &WordPressSource) -> Result<(Vec<User>, Audit), String> {
    let mut conn = source.pool().acquire().await.map_err(common::db_error)?;
    sqlx::query("SET SESSION TRANSACTION ISOLATION LEVEL REPEATABLE READ")
        .execute(&mut *conn)
        .await
        .map_err(common::db_error)?;
    let mut tx = conn.begin().await.map_err(common::db_error)?;
    let rows=sqlx::query(&format!("SELECT ID,user_login,user_email,user_pass,user_registered,user_status,display_name,user_nicename,user_url FROM \x60{}users\x60 ORDER BY ID",source.prefix()))
        .fetch_all(&mut *tx).await.map_err(common::db_error)?;
    let mut users = Vec::new();
    let mut audit = Audit::new();
    for row in rows {
        let id = row.try_get("ID").map_err(common::db_error)?;
        let rows = sqlx::query(&format!(
            "SELECT meta_key,meta_value FROM \x60{}usermeta\x60 WHERE user_id=? ORDER BY umeta_id",
            source.prefix()
        ))
        .bind(id)
        .fetch_all(&mut *tx)
        .await
        .map_err(common::db_error)?;
        let mut meta = BTreeMap::new();
        for row in rows {
            let key: Option<String> = row.try_get("meta_key").map_err(common::db_error)?;
            let key = key.ok_or("NULL usermeta key requires review")?;
            *audit.entry(key.clone()).or_default() += 1;
            // Excluded secrets/preferences are not collected into the transformation snapshot.
            if disposition(&key, source.prefix()).0 != "mapped" {
                continue;
            }
            let value: Option<String> = row.try_get("meta_value").map_err(common::db_error)?;
            let value = value.unwrap_or_default();
            if let Some(old) = meta.insert(key.clone(), value.clone()) {
                if old != value {
                    return Err(format!(
                        "user source ID {id}: conflicting usermeta key {key}"
                    ));
                }
            }
        }
        users.push(User {
            id,
            username: row.try_get("user_login").map_err(common::db_error)?,
            email: row.try_get("user_email").map_err(common::db_error)?,
            password: row.try_get("user_pass").map_err(common::db_error)?,
            registered: row.try_get("user_registered").map_err(common::db_error)?,
            status: row.try_get("user_status").map_err(common::db_error)?,
            display: row.try_get("display_name").map_err(common::db_error)?,
            nicename: row.try_get("user_nicename").map_err(common::db_error)?,
            website: row.try_get("user_url").map_err(common::db_error)?,
            meta,
        });
    }
    tx.rollback().await.map_err(common::db_error)?;
    Ok((users, audit))
}

/// Convert blank strings to absent values without inventing replacements.
/// Chuẩn hóa chuỗi rỗng thành thiếu dữ liệu, không tạo giá trị thay thế.
fn text(value: &str) -> Option<String> {
    let value = value.trim();
    if value.is_empty() {
        None
    } else {
        Some(value.into())
    }
}

/// Get optional trimmed source metadata.
/// Đọc metadata nguồn đã loại khoảng trắng thừa.
fn value(user: &User, key: &str) -> Option<String> {
    user.meta.get(key).and_then(|v| text(v))
}

/// Validate optional strings against target character limits.
/// Kiểm tra độ dài ký tự theo schema đích, không cắt dữ liệu.
fn validate(fields: &Fields, limits: &[(&str, usize)]) -> Result<(), String> {
    for (key, limit) in limits {
        if fields
            .get(key)
            .and_then(|s| s.as_ref())
            .is_some_and(|s| s.chars().count() > *limit)
        {
            return Err(format!("profile/address field {key} exceeds schema length"));
        }
    }
    Ok(())
}

/// Produce complete explicit profile fields; salutation is not gender.
/// Ánh xạ hồ sơ đầy đủ; salutation không phải giới tính.
pub fn profile(user: &User) -> Result<Fields, String> {
    let first = value(user, "first_name").or_else(|| value(user, "billing_first_name"));
    let last = value(user, "last_name").or_else(|| value(user, "billing_last_name"));
    let full = text(&user.display).or_else(|| {
        text(&format!(
            "{} {}",
            first.as_deref().unwrap_or(""),
            last.as_deref().unwrap_or("")
        ))
    });
    let fields = BTreeMap::from([
        ("first_name", first),
        ("last_name", last),
        ("full_name", full),
        ("nickname", value(user, "nickname")),
        ("user_nicename", text(&user.nicename)),
        (
            "phone",
            value(user, "billing_phone").or_else(|| value(user, "shipping_phone")),
        ),
        ("company_name", value(user, "billing_company")),
        ("company_industry", value(user, "billing_industry")),
        ("tax_number", value(user, "billing_taxcode")),
        ("salutation", value(user, "billing_sex")),
        ("website", text(&user.website)),
        ("bio", value(user, "description")),
        ("locale", value(user, "locale")),
    ]);
    validate(
        &fields,
        &[
            ("first_name", 100),
            ("last_name", 100),
            ("full_name", 255),
            ("nickname", 250),
            ("user_nicename", 200),
            ("phone", 40),
            ("company_name", 255),
            ("company_industry", 255),
            ("tax_number", 50),
            ("salutation", 30),
            ("website", 255),
            ("locale", 20),
        ],
    )?;
    if fields["bio"].as_ref().is_some_and(|v| v.len() > 65535) {
        return Err("profile bio exceeds TEXT capacity".into());
    }
    Ok(fields)
}

/// Produce independent billing/shipping snapshots, retaining missing fields as NULL.
/// Tạo billing/shipping riêng, giữ trường thiếu là NULL.
pub fn address(user: &User, kind: &str) -> Result<Option<Fields>, String> {
    if !matches!(kind, "billing" | "shipping") {
        return Err("invalid address kind".into());
    }
    let get = |key: &str| value(user, &format!("{kind}_{key}"));
    let first = get("first_name");
    let last = get("last_name");
    let name = text(&format!(
        "{} {}",
        first.as_deref().unwrap_or(""),
        last.as_deref().unwrap_or("")
    ));
    let fields = BTreeMap::from([
        ("first_name", first),
        ("last_name", last),
        ("recipient_name", name),
        ("company_name", get("company")),
        ("email", get("email")),
        ("phone", get("phone")),
        ("fax", get("fax")),
        ("address_line", get("address_1")),
        ("address_line_2", get("address_2")),
        ("city", get("city")),
        ("province", get("state")),
        ("country_code", get("country")),
        ("postal_code", get("postcode")),
    ]);
    if fields.values().all(Option::is_none) {
        return Ok(None);
    }
    validate(
        &fields,
        &[
            ("first_name", 100),
            ("last_name", 100),
            ("recipient_name", 255),
            ("company_name", 255),
            ("email", 320),
            ("phone", 40),
            ("fax", 100),
            ("address_line", 500),
            ("address_line_2", 500),
            ("city", 150),
            ("province", 150),
            ("country_code", 2),
            ("postal_code", 20),
        ],
    )?;
    if fields["country_code"]
        .as_ref()
        .is_some_and(|v| !v.bytes().all(|c| c.is_ascii_uppercase()))
    {
        return Err("invalid address country code".into());
    }
    Ok(Some(fields))
}

/// Grant only customer plus administrator-to-admin; preserve all other existing target roles.
/// Chỉ cấp customer và administrator→admin; không suy diễn quyền từ role WP khác.
pub fn roles(user: &User, prefix: &str) -> Result<BTreeSet<&'static str>, String> {
    let mut roles = BTreeSet::from(["customer"]);
    if let Some(raw) = user
        .meta
        .get(&format!("{prefix}capabilities"))
        .filter(|v| !v.is_empty())
    {
        let caps = php_serialized::booleans(raw)?;
        if caps.get("administrator") == Some(&true) {
            roles.insert("admin");
        }
    }
    Ok(roles)
}

/// Extract enabled role keys from the source capabilities array.
pub fn role_keys(user: &User, prefix: &str) -> Result<BTreeSet<String>, String> {
    let Some(raw) = user
        .meta
        .get(&format!("{prefix}capabilities"))
        .filter(|value| !value.is_empty())
    else {
        return Ok(BTreeSet::new());
    };
    Ok(php_serialized::booleans(raw)?
        .into_iter()
        .filter_map(|(key, enabled)| enabled.then_some(key))
        .collect())
}

/// Read the WordPress role registry from the prefixed options table.
pub async fn role_definitions(
    source: &WordPressSource,
) -> Result<BTreeMap<String, String>, String> {
    let table = format!("{}options", source.prefix());
    let key = format!("{}user_roles", source.prefix());
    let raw: Option<String> = sqlx::query_scalar(&format!(
        "SELECT option_value FROM `{table}` WHERE option_name=? ORDER BY option_id LIMIT 1"
    ))
    .bind(key)
    .fetch_optional(source.pool())
    .await
    .map_err(common::db_error)?;
    raw.map(|value| php_serialized::registry(&value))
        .transpose()
        .map(|value| value.unwrap_or_default())
}

/// Fill only missing fields on first adoption; tracked changes must conflict.
/// Chỉ điền trường trống lần đầu; thay đổi dữ liệu đã theo dõi phải báo conflict.
pub fn merge(current: Option<&str>, incoming: Option<&str>, tracked: bool) -> Result<bool, String> {
    let Some(incoming) = incoming else {
        return Ok(false);
    };
    if current == Some(incoming) {
        return Ok(false);
    }
    if tracked {
        return Err("mapped profile/address field was changed or cleared".into());
    }
    if current.is_some_and(|s| !s.trim().is_empty()) {
        return Err("profile/address field conflicts with source".into());
    }
    Ok(true)
}

/// Fingerprint the original identity exactly as the previous users importer did.
/// Giữ fingerprint identity giống importer cũ để không tạo lại user.
pub fn identity_hash(user: &User) -> String {
    use sha2::{Digest, Sha256};
    format!(
        "{:x}",
        Sha256::digest(format!(
            "{}:{}:{}:{}:{}:{}",
            user.id, user.username, user.email, user.password, user.registered, user.status
        ))
    )
}

/// Typed profile/address input for deterministic fingerprints.
/// Input hồ sơ/địa chỉ có kiểu để fingerprint xác định.
#[derive(Serialize)]
pub struct InputFingerprint<'a> {
    pub user_id: u64,
    pub kind: &'a str,
    pub fields: &'a Fields,
}

#[cfg(test)]
mod tests {
    use super::*;
    /// Build a fixture without real personal or authentication data.
    /// Tạo fixture không có dữ liệu cá nhân/thông tin xác thực thật.
    fn fixture() -> User {
        User {
            id: 7,
            username: "fixture".into(),
            email: "fixture@example.test".into(),
            password: "test-hash".into(),
            registered: NaiveDateTime::parse_from_str("2020-01-01 00:00:00", "%Y-%m-%d %H:%M:%S")
                .unwrap(),
            status: 0,
            display: "Display".into(),
            nicename: "fixture".into(),
            website: "https://example.test".into(),
            meta: BTreeMap::new(),
        }
    }
    /// Preserve distinct recipient, company, city, street, tax code and salutation.
    /// Giữ riêng người nhận, công ty, thành phố, đường, mã thuế và xưng hô.
    #[test]
    fn complete_mapping() {
        let mut u = fixture();
        for (k, v) in [
            ("first_name", "First"),
            ("billing_first_name", "Billing"),
            ("shipping_first_name", "Shipping"),
            ("billing_address_1", "Street"),
            ("billing_city", "City"),
            ("billing_taxcode", "123"),
            ("billing_sex", "Chị"),
            ("billing_fax", "456"),
            ("shipping_phone", "789"),
        ] {
            u.meta.insert(k.into(), v.into());
        }
        let p = profile(&u).unwrap();
        assert_eq!(p["first_name"].as_deref(), Some("First"));
        assert_eq!(p["salutation"].as_deref(), Some("Chị"));
        assert_eq!(p["tax_number"].as_deref(), Some("123"));
        assert_eq!(p["phone"].as_deref(), Some("789"));
        let b = address(&u, "billing").unwrap().unwrap();
        assert_eq!(b["address_line"].as_deref(), Some("Street"));
        assert_eq!(b["city"].as_deref(), Some("City"));
        assert_eq!(b["fax"].as_deref(), Some("456"));
        assert_eq!(b["country_code"], None);
        assert_eq!(
            address(&u, "shipping").unwrap().unwrap()["first_name"].as_deref(),
            Some("Shipping")
        );
    }
    /// Grant no administrative privileges to unrelated WooCommerce roles.
    /// Không cấp quyền admin cho role WooCommerce không liên quan.
    #[test]
    fn limited_role_mapping() {
        let mut u = fixture();
        u.meta.insert(
            "shop_capabilities".into(),
            "a:1:{s:12:\"shop_manager\";b:1;}".into(),
        );
        assert_eq!(roles(&u, "shop_").unwrap(), BTreeSet::from(["customer"]));
        u.meta.insert(
            "shop_capabilities".into(),
            "a:1:{s:13:\"administrator\";b:1;}".into(),
        );
        assert!(roles(&u, "shop_").unwrap().contains("admin"));
    }
    /// Backfill blanks but refuse conflicting or later edited values.
    /// Bổ sung ô trống và từ chối giá trị xung đột/đã chỉnh sửa.
    #[test]
    fn safe_backfill() {
        assert!(merge(None, Some("A"), false).unwrap());
        assert!(!merge(Some("A"), Some("A"), true).unwrap());
        assert!(merge(Some("B"), Some("A"), false).is_err());
        assert!(merge(None, Some("A"), true).is_err());
        assert!(address(&fixture(), "billing").unwrap().is_none());
        assert_eq!(disposition("access_jwt_token", "shop_").0, "excluded");
        assert_eq!(disposition("billing_taxcode", "shop_").0, "mapped");
    }
}
