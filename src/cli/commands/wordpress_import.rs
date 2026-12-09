//! Explicit WordPress identity import with a read-only source snapshot and atomic target commit.
//! Import user WordPress theo bảng được chọn, snapshot chỉ đọc và transaction đích nguyên tử.

mod parser;

use crate::{
    config::Settings, infrastructure::database::pool::create_pool,
    shared::security::password::validate_import_hash,
};
use chrono::NaiveDateTime;
use serde::Serialize;
use sha2::{Digest, Sha256};
use sqlx::{
    Connection, MySqlConnection, MySqlPool,
    mysql::{MySqlConnectOptions, MySqlPoolOptions},
};
use std::{
    collections::{BTreeMap, HashSet},
    time::Duration,
};
use uuid::Uuid;

type Error = Box<dyn std::error::Error + Send + Sync>;

#[derive(Default, Debug, Serialize)]
struct Selection {
    users: Option<String>,
    usermeta: Option<String>,
    roles: Option<String>,
    source_users: String,
    role_maps: BTreeMap<String, String>,
}

#[derive(sqlx::FromRow, Serialize)]
struct SourceUser {
    id: u64,
    username: String,
    email: String,
    password_hash: String,
    nicename: String,
    website_url: String,
    registered_at: String,
    legacy_status: i32,
    display_name: String,
}

#[derive(sqlx::FromRow)]
struct SourceMeta {
    id: u64,
    user_id: u64,
    meta_key: Option<String>,
    meta_value: Option<String>,
}

#[derive(Default, Debug, Serialize)]
struct Report {
    users_checked: u64,
    users_inserted: u64,
    users_existing: u64,
    metadata_checked: u64,
    metadata_inserted: u64,
    metadata_existing: u64,
    duplicate_profile_keys: u64,
    run_id: String,
}

/// Connect to the explicit source and configured target without exposing credentials.
/// Kết nối nguồn được chỉ định và đích cấu hình; không hiển thị mật khẩu hoặc dữ liệu riêng.
#[allow(clippy::too_many_arguments)]
pub async fn execute(
    host: String,
    port: u16,
    database: String,
    user: String,
    prefix: String,
    source_system: String,
    batch_size: u32,
    mappings: Vec<String>,
    role_maps: Vec<String>,
    source_users_table: Option<String>,
    dry_run: bool,
    confirm: bool,
) -> Result<(), Error> {
    if dry_run == confirm {
        return Err("choose exactly one of --dry-run or --confirm".into());
    }
    let selection = selection(&mappings, &role_maps, source_users_table)?;
    validate_options(&source_system, &prefix, batch_size)?;
    let password = std::env::var("WP_PASSWORD")
        .or_else(|_| rpassword::prompt_password("WordPress database password: "))?;
    let options = MySqlConnectOptions::new()
        .host(&host)
        .port(port)
        .username(&user)
        .password(&password)
        .database(&database)
        .charset("utf8mb4");
    let source = MySqlPoolOptions::new()
        .max_connections(1)
        .acquire_timeout(Duration::from_secs(10))
        .connect_with(options)
        .await?;
    let settings = Settings::from_env()?;
    let target = create_pool(&settings.database).await?;
    let result = transfer(
        &source,
        &target,
        &selection,
        &source_system,
        &prefix,
        batch_size,
        dry_run,
    )
    .await;
    source.close().await;
    target.close().await;
    match result {
        Ok(report) => {
            println!("{}", serde_json::to_string_pretty(&report)?);
            if dry_run {
                println!(
                    "Validation completed; all target test writes rolled back (AUTO_INCREMENT gaps are possible)."
                );
            } else {
                println!("Import reconciled and committed atomically. Keep the run ID for audit.");
            }
            Ok(())
        }
        Err(error) => Err(error),
    }
}

/// Parse only allowlisted transformations; metadata-only imports require an explicit lookup table.
/// Chỉ chấp nhận ánh xạ đã hỗ trợ; import metadata riêng cần khai báo bảng nguồn user để tra ID.
fn selection(
    mappings: &[String],
    role_maps: &[String],
    source_users: Option<String>,
) -> Result<Selection, Error> {
    let mut plan = Selection::default();
    let mut seen = HashSet::new();
    for mapping in mappings {
        let (source, rest) = mapping
            .split_once(':')
            .ok_or("mapping must be SOURCE:TYPE->TARGET")?;
        let (kind, target) = rest
            .split_once("->")
            .ok_or("mapping must be SOURCE:TYPE->TARGET")?;
        identifier(source)?;
        if !seen.insert(source) {
            return Err("a source table cannot have two transformations".into());
        }
        let slot = match (kind, target) {
            ("users", "users") => &mut plan.users,
            ("usermeta", "user_metadata") => &mut plan.usermeta,
            ("roles", "roles") => &mut plan.roles,
            _ => return Err("supported mappings: users->users, usermeta->user_metadata, roles->roles, posts->content_items, postmeta->content_metadata".into()),
        };
        if slot.replace(source.to_owned()).is_some() {
            return Err("duplicate transformation type".into());
        }
    }
    if plan.users.is_none() && plan.usermeta.is_none() {
        return Err("select users and/or usermeta explicitly with --map".into());
    }
    plan.source_users = match (&plan.users, source_users) {
        (Some(users), Some(lookup)) if users != &lookup => return Err("--source-users-table conflicts with users mapping".into()),
        (Some(users), _) => users.clone(),
        (None, Some(lookup)) => { identifier(&lookup)?; lookup },
        _ => return Err("metadata-only import requires --source-users-table and previously imported user mappings".into()),
    };
    for mapping in role_maps {
        let (source, target) = mapping
            .split_once('=')
            .ok_or("--role-map must be WP_ROLE=WEBSHOP_ROLE or WP_ROLE=-")?;
        if source.is_empty() || source.len() > 100 || target.is_empty() || target.len() > 100 {
            return Err("invalid role mapping".into());
        }
        if plan
            .role_maps
            .insert(source.to_owned(), target.to_owned())
            .is_some()
        {
            return Err("duplicate role mapping".into());
        }
    }
    if !plan.role_maps.is_empty() && plan.roles.is_none() {
        return Err("--role-map requires an explicit SOURCE_OPTIONS:roles->roles mapping".into());
    }
    Ok(plan)
}

/// Bound SQL identifiers before interpolating them in quoted SQL.
/// Giới hạn tên bảng trước khi đưa vào SQL; không cho phép schema tùy ý hoặc SQL injection.
fn identifier(value: &str) -> Result<(), Error> {
    if value.is_empty()
        || value.len() > 64
        || !value
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_')
    {
        return Err(
            "table identifiers must contain 1..64 ASCII letters, digits or underscores".into(),
        );
    }
    Ok(())
}

/// Validate stable source identity and bounded input batches.
/// Kiểm tra định danh nguồn và số dòng đọc mỗi batch; batch không phải điểm commit.
fn validate_options(source: &str, prefix: &str, batch: u32) -> Result<(), Error> {
    if source.is_empty()
        || source.len() > 100
        || !source
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"_-.".contains(&b))
    {
        return Err("source-system must be 1..100 ASCII letters, digits, '_', '-', or '.'".into());
    }
    identifier(prefix)?;
    if !prefix.ends_with('_') || prefix.len() > 48 {
        return Err("WordPress prefix must end in '_' and be at most 48 bytes".into());
    }
    if !(1..=5000).contains(&batch) {
        return Err("batch-size must be between 1 and 5000".into());
    }
    Ok(())
}

/// Run the same transformation for rehearsal and commit, releasing named locks by closing connections.
/// Dùng cùng luồng cho dry-run và ghi thật; kết nối riêng đóng để luôn giải phóng khóa khi lỗi/hủy.
async fn transfer(
    source: &MySqlPool,
    target: &MySqlPool,
    plan: &Selection,
    system: &str,
    prefix: &str,
    batch: u32,
    dry_run: bool,
) -> Result<Report, Error> {
    let mut source = source.acquire().await?.detach();
    let mut target = target.acquire().await?.detach();
    for conn in [&mut source, &mut target] {
        sqlx::query("SET SESSION time_zone = '+00:00'")
            .execute(&mut *conn)
            .await?;
        sqlx::query("SET SESSION sql_mode = 'STRICT_ALL_TABLES,NO_ZERO_DATE,NO_ZERO_IN_DATE,ERROR_FOR_DIVISION_BY_ZERO,NO_ENGINE_SUBSTITUTION'").execute(&mut *conn).await?;
        sqlx::query("SET SESSION TRANSACTION ISOLATION LEVEL REPEATABLE READ")
            .execute(&mut *conn)
            .await?;
    }
    let source_db: String = sqlx::query_scalar("SELECT DATABASE()")
        .fetch_one(&mut source)
        .await?;
    let target_db: String = sqlx::query_scalar("SELECT DATABASE()")
        .fetch_one(&mut target)
        .await?;
    if source_db == target_db {
        return Err("source and target database names must differ".into());
    }
    let lock = format!("wp-identity:{}", &fingerprint(&target_db)?[..48]);
    let acquired: Option<i64> = sqlx::query_scalar("SELECT GET_LOCK(?, 0)")
        .bind(&lock)
        .fetch_one(&mut target)
        .await?;
    if acquired != Some(1) {
        return Err("another identity import holds the target database lock".into());
    }
    for table in [
        "users",
        "roles",
        "user_roles",
        "user_profiles",
        "user_metadata",
        "user_capabilities",
        "legacy_id_mappings",
        "wordpress_import_runs",
    ] {
        transactional_table(&mut target, table, true).await?;
    }
    for table in std::iter::once(&plan.source_users)
        .chain(plan.usermeta.iter())
        .chain(plan.roles.iter())
    {
        transactional_table(&mut source, table, false).await?;
    }
    sqlx::query("SET TRANSACTION READ ONLY")
        .execute(&mut source)
        .await?;
    let mut src = source.begin().await?;
    // The first SELECT pins the consistent source snapshot before validation and writes.
    let _: i64 = sqlx::query_scalar(&format!("SELECT COUNT(*) FROM `{}`", plan.source_users))
        .fetch_one(&mut *src)
        .await?;
    let endpoint: (String, u64) = sqlx::query_as("SELECT @@hostname, CAST(@@port AS UNSIGNED)")
        .fetch_one(&mut *src)
        .await?;
    let source_identity = fingerprint(&(endpoint, &source_db))?;
    let mut dst = target.begin().await?;
    let outcome = transform(
        &mut src,
        &mut dst,
        plan,
        system,
        prefix,
        &source_db,
        &source_identity,
        batch,
    )
    .await;
    match outcome {
        Ok(report) => {
            src.rollback().await?;
            if dry_run {
                dst.rollback().await?;
            } else {
                dst.commit().await?;
            }
            Ok(report)
        }
        Err(error) => {
            dst.rollback().await?;
            src.rollback().await?;
            Err(redact_error(error))
        }
    }
}

/// Reject non-transactional tables, missing schema and unexpected target triggers.
/// Từ chối bảng không hỗ trợ transaction và trigger đích có thể gây tác dụng ngoài dự kiến.
async fn transactional_table(
    conn: &mut MySqlConnection,
    table: &str,
    target: bool,
) -> Result<(), Error> {
    let engine: Option<String> = sqlx::query_scalar("SELECT ENGINE FROM information_schema.tables WHERE TABLE_SCHEMA=DATABASE() AND TABLE_NAME=? AND TABLE_TYPE='BASE TABLE'").bind(table).fetch_optional(&mut *conn).await?;
    if engine.as_deref() != Some("InnoDB") {
        return Err(format!(
            "table {table} must exist with engine InnoDB; migrate the target first"
        )
        .into());
    }
    if target {
        let count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM information_schema.triggers WHERE TRIGGER_SCHEMA=DATABASE() AND EVENT_OBJECT_TABLE=?").bind(table).fetch_one(&mut *conn).await?;
        if count > 0 {
            return Err(
                format!("target table {table} has triggers; review them before import").into(),
            );
        }
    }
    Ok(())
}

/// Transform selected identities and reconcile all source rows before one atomic target commit.
/// Ánh xạ bảng được chọn, đối soát đủ từng dòng trước một lần commit đích duy nhất.
#[allow(clippy::too_many_arguments)]
async fn transform(
    src: &mut MySqlConnection,
    dst: &mut MySqlConnection,
    plan: &Selection,
    system: &str,
    prefix: &str,
    database: &str,
    source_identity: &str,
    batch: u32,
) -> Result<Report, Error> {
    let mut report = Report {
        run_id: Uuid::new_v4().to_string(),
        ..Report::default()
    };
    let source_databases: Vec<String> = sqlx::query_scalar(
        "SELECT DISTINCT CAST(source_identity AS CHAR CHARACTER SET utf8mb4) FROM wordpress_import_runs WHERE source_system=?",
    )
    .bind(system)
    .fetch_all(&mut *dst)
    .await?;
    if source_databases.iter().any(|name| name != source_identity) {
        return Err("source-system already identifies a different source database".into());
    }
    let registry_raw: Option<String> = if let Some(table) = &plan.roles {
        let values: Vec<String> = sqlx::query_scalar(&format!(
            "SELECT option_value FROM `{table}` WHERE option_name = ?"
        ))
        .bind(format!("{prefix}user_roles"))
        .fetch_all(&mut *src)
        .await?;
        if values.len() != 1 {
            return Err("role registry option must exist exactly once; multisite requires a separate site-scoped plan".into());
        }
        values.into_iter().next()
    } else {
        None
    };
    let registry = registry_raw.as_deref().map(parser::registry).transpose()?;
    for (role, target) in &plan.role_maps {
        if !registry
            .as_ref()
            .is_some_and(|registry| registry.contains_key(role))
        {
            return Err("role-map references a role absent from the discovered registry".into());
        }
        if target != "-" {
            role_id(dst, target).await?;
        }
    }
    sqlx::query("INSERT INTO wordpress_import_runs (id, source_system, source_database, source_identity, selection_json, role_registry_raw) VALUES (?, ?, ?, ?, ?, ?)")
        .bind(&report.run_id).bind(system).bind(database).bind(source_identity).bind(serde_json::to_string(plan)?).bind(&registry_raw).execute(&mut *dst).await?;
    let users_count: i64 =
        sqlx::query_scalar(&format!("SELECT COUNT(*) FROM `{}`", plan.source_users))
            .fetch_one(&mut *src)
            .await?;
    let zero_ids: i64 = sqlx::query_scalar(&format!(
        "SELECT COUNT(*) FROM `{}` WHERE ID = 0",
        plan.source_users
    ))
    .fetch_one(&mut *src)
    .await?;
    if zero_ids != 0 {
        return Err("source user ID zero is unsupported".into());
    }
    let mut cursor = 0_u64;
    if plan.users.is_some() {
        loop {
            let rows: Vec<SourceUser> = sqlx::query_as(&format!("SELECT ID AS id, user_login AS username, user_email AS email, user_pass AS password_hash, user_nicename AS nicename, user_url AS website_url, CAST(user_registered AS CHAR) AS registered_at, user_status AS legacy_status, display_name FROM `{}` WHERE ID > ? ORDER BY ID LIMIT {batch}", plan.source_users)).bind(cursor).fetch_all(&mut *src).await?;
            if rows.is_empty() {
                break;
            }
            for user in &rows {
                import_user(dst, user, plan, system, &mut report)
                    .await
                    .map_err(|e| row_error("users", user.id, e))?;
                cursor = user.id;
            }
        }
        if report.users_checked != users_count as u64 {
            return Err("user source count reconciliation failed".into());
        }
    }
    let mut promoted = HashSet::new();
    if let Some(table) = &plan.usermeta {
        let orphan_count: i64 = sqlx::query_scalar(&format!("SELECT COUNT(*) FROM `{table}` m LEFT JOIN `{}` u ON u.ID=m.user_id WHERE u.ID IS NULL OR m.umeta_id=0", plan.source_users)).fetch_one(&mut *src).await?;
        if orphan_count > 0 {
            return Err(format!(
                "source has {orphan_count} orphan/zero-ID metadata rows; nothing will be committed"
            )
            .into());
        }
        let expected: i64 = sqlx::query_scalar(&format!("SELECT COUNT(*) FROM `{table}`"))
            .fetch_one(&mut *src)
            .await?;
        cursor = 0;
        loop {
            let rows: Vec<SourceMeta> = sqlx::query_as(&format!("SELECT umeta_id AS id, user_id, meta_key, meta_value FROM `{table}` WHERE umeta_id > ? ORDER BY umeta_id LIMIT {batch}")).bind(cursor).fetch_all(&mut *src).await?;
            if rows.is_empty() {
                break;
            }
            for meta in &rows {
                import_meta(
                    dst,
                    meta,
                    table,
                    plan,
                    system,
                    prefix,
                    registry.as_ref(),
                    &mut promoted,
                    &mut report,
                )
                .await
                .map_err(|e| row_error("usermeta", meta.id, e))?;
                cursor = meta.id;
            }
        }
        if report.metadata_checked != expected as u64 {
            return Err("metadata source count reconciliation failed".into());
        }
    }
    sqlx::query("UPDATE wordpress_import_runs SET user_count=?, metadata_count=? WHERE id=?")
        .bind(report.users_checked)
        .bind(report.metadata_checked)
        .bind(&report.run_id)
        .execute(&mut *dst)
        .await?;
    Ok(report)
}

/// Validate immutable source fingerprints and preserve already-existing target accounts.
/// Xác minh fingerprint nguồn để chạy lại an toàn; không ghi đè tài khoản Webshop đã tồn tại.
async fn import_user(
    dst: &mut MySqlConnection,
    user: &SourceUser,
    plan: &Selection,
    system: &str,
    report: &mut Report,
) -> Result<(), Error> {
    if user.username.trim().is_empty() || user.email.trim().is_empty() {
        return Err("empty username/email conflicts with Webshop identity policy".into());
    }
    for (value, limit) in [
        (&user.username, 100),
        (&user.email, 191),
        (&user.password_hash, 255),
        (&user.nicename, 200),
        (&user.website_url, 500),
        (&user.display_name, 250),
    ] {
        if value.chars().count() > limit {
            return Err("source field exceeds target column length".into());
        }
    }
    if user.username.trim() != user.username {
        return Err(
            "username has surrounding whitespace; an explicit conflict decision is required".into(),
        );
    }
    validate_import_hash(&user.password_hash)?;
    let registered = NaiveDateTime::parse_from_str(&user.registered_at, "%Y-%m-%d %H:%M:%S")
        .map_err(|_| "invalid/zero registration date (expected UTC)")?;
    let source_fingerprint = fingerprint(user)?;
    let mapping: Option<(u64, String, String)> = sqlx::query_as("SELECT target_id, target_table, CAST(source_fingerprint AS CHAR CHARACTER SET utf8mb4) FROM legacy_id_mappings WHERE source_system=? AND source_table=? AND source_id=? FOR UPDATE")
        .bind(system).bind(&plan.source_users).bind(user.id.to_string()).fetch_optional(&mut *dst).await?;
    if let Some((id, table, old_fingerprint)) = mapping {
        if table != "users" || old_fingerprint != source_fingerprint {
            return Err("source row changed since the committed import; review the run instead of overwriting".into());
        }
        let existing: Option<(String, String)> =
            sqlx::query_as("SELECT username, email FROM users WHERE id=? FOR UPDATE")
                .bind(id)
                .fetch_optional(&mut *dst)
                .await?;
        if existing != Some((user.username.clone(), user.email.clone())) {
            return Err("mapped target identity changed or is missing".into());
        }
        // Password rehashes and user-owned profile edits after cutover must be preserved.
        report.users_existing += 1;
    } else {
        let exists: i64 =
            sqlx::query_scalar("SELECT COUNT(*) FROM users WHERE username=? OR email=?")
                .bind(&user.username)
                .bind(&user.email)
                .fetch_one(&mut *dst)
                .await?;
        if exists > 0 {
            return Err("target username/email collision; automatic merging is forbidden".into());
        }
        // Imported accounts stay inactive until authentication/cutover validation is accepted.
        let result = sqlx::query("INSERT INTO users (username,email,password_hash,is_active,legacy_status,created_at,updated_at) VALUES (?,?,?,FALSE,?,?,?)")
            .bind(&user.username).bind(&user.email).bind(&user.password_hash).bind(user.legacy_status).bind(registered).bind(registered).execute(&mut *dst).await?;
        let id = result.last_insert_id();
        sqlx::query("INSERT INTO legacy_id_mappings (source_system,source_table,source_id,target_table,target_id,source_fingerprint,import_run_id) VALUES (?,?,?,'users',?,?,?)")
            .bind(system).bind(&plan.source_users).bind(user.id.to_string()).bind(id).bind(source_fingerprint).bind(&report.run_id).execute(&mut *dst).await?;
        sqlx::query("INSERT INTO user_profiles (user_id,display_name,user_nicename,website_url) VALUES (?,?,?,?)").bind(id).bind(&user.display_name).bind(&user.nicename).bind(&user.website_url).execute(&mut *dst).await?;
        assign_role(dst, id, "user").await?;
        let actual: (String, String, String, chrono::DateTime<chrono::Utc>, i32) = sqlx::query_as(
            "SELECT username,email,password_hash,created_at,legacy_status FROM users WHERE id=?",
        )
        .bind(id)
        .fetch_one(&mut *dst)
        .await?;
        if (actual.0, actual.1, actual.2, actual.3.naive_utc(), actual.4)
            != (
                user.username.clone(),
                user.email.clone(),
                user.password_hash.clone(),
                registered,
                user.legacy_status,
            )
        {
            return Err("inserted user failed exact field reconciliation".into());
        }
        report.users_inserted += 1;
    }
    report.users_checked += 1;
    Ok(())
}

/// Preserve raw metadata and promote only the first source row for each known field.
/// Giữ nguyên từng dòng metadata, kể cả khóa trùng; chọn umeta_id nhỏ nhất cho trường profile/quyền.
#[allow(clippy::too_many_arguments)]
async fn import_meta(
    dst: &mut MySqlConnection,
    meta: &SourceMeta,
    table: &str,
    plan: &Selection,
    system: &str,
    prefix: &str,
    registry: Option<&BTreeMap<String, String>>,
    promoted: &mut HashSet<(u64, String)>,
    report: &mut Report,
) -> Result<(), Error> {
    let mapping: Option<(u64, String)> = sqlx::query_as("SELECT target_id,target_table FROM legacy_id_mappings WHERE source_system=? AND source_table=? AND source_id=? FOR UPDATE").bind(system).bind(&plan.source_users).bind(meta.user_id.to_string()).fetch_optional(&mut *dst).await?;
    let Some((user_id, target_table)) = mapping else {
        return Err("missing imported user mapping; import selected users first".into());
    };
    if target_table != "users" {
        return Err("source mapping points to an incompatible target table".into());
    }
    let key = meta.meta_key.as_deref();
    let value = meta.meta_value.as_deref();
    if key.is_some_and(|key| key.chars().count() > 255) {
        return Err("metadata key exceeds target length".into());
    }
    let transform_fingerprint = fingerprint(&(prefix, &plan.role_maps, registry))?;
    let existing: Option<(u64, Option<String>, Option<String>, String)> = sqlx::query_as("SELECT user_id,meta_key,meta_value,CAST(transform_fingerprint AS CHAR CHARACTER SET utf8mb4) FROM user_metadata WHERE source_system=? AND source_table=? AND source_meta_id=? FOR UPDATE")
        .bind(system).bind(table).bind(meta.id).fetch_optional(&mut *dst).await?;
    let already_exists = existing.is_some();
    if let Some(existing) = existing {
        if existing
            != (
                user_id,
                meta.meta_key.clone(),
                meta.meta_value.clone(),
                transform_fingerprint.clone(),
            )
        {
            return Err(
                "source metadata changed since import; automatic overwrite is forbidden".into(),
            );
        }
        report.metadata_existing += 1;
    } else {
        let format = if value
            .is_some_and(|v| v.starts_with("a:") || v.starts_with("O:") || v.starts_with("s:"))
        {
            "php_serialized"
        } else {
            "plain"
        };
        sqlx::query("INSERT INTO user_metadata (user_id,meta_key,meta_value,value_format,source_system,source_table,source_meta_id,import_run_id,transform_fingerprint) VALUES (?,?,?,?,?,?,?,?,?)")
            .bind(user_id).bind(&meta.meta_key).bind(&meta.meta_value).bind(format).bind(system).bind(table).bind(meta.id).bind(&report.run_id).bind(&transform_fingerprint).execute(&mut *dst).await?;
        let actual: (Option<String>, Option<String>) = sqlx::query_as("SELECT meta_key,meta_value FROM user_metadata WHERE source_system=? AND source_table=? AND source_meta_id=?")
            .bind(system).bind(table).bind(meta.id).fetch_one(&mut *dst).await?;
        if actual != (meta.meta_key.clone(), meta.meta_value.clone()) {
            return Err("metadata failed raw-value reconciliation".into());
        }
        report.metadata_inserted += 1;
    }
    if let Some(key) = key {
        if key.ends_with("_capabilities") && key != format!("{prefix}capabilities") {
            return Err("capability key belongs to another prefix/site; multisite requires a separate reviewed mapping".into());
        }
        let column = match key {
            "first_name" => Some(("first_name", 100)),
            "last_name" => Some(("last_name", 100)),
            "nickname" => Some(("nickname", 250)),
            "description" => Some(("biography", usize::MAX)),
            "locale" => Some(("locale", 20)),
            _ => None,
        };
        let caps_key = format!("{prefix}capabilities");
        if column.is_some() || key == caps_key {
            let first = promoted.insert((user_id, key.to_owned()));
            if !first {
                report.duplicate_profile_keys += 1;
            }
            if first {
                if let Some((column, limit)) = column {
                    if value.is_some_and(|v| v.chars().count() > limit) {
                        return Err("promoted profile field exceeds column length".into());
                    }
                    if !already_exists {
                        sqlx::query(&format!("UPDATE user_profiles SET `{column}`=? WHERE user_id=? AND `{column}` IS NULL")).bind(value).bind(user_id).execute(&mut *dst).await?;
                    }
                } else {
                    let registry = registry.ok_or("capability metadata requires explicit SOURCE_OPTIONS:roles->roles registry mapping")?;
                    let caps = parser::booleans(value.ok_or("capability payload is NULL")?)?;
                    for (cap, enabled) in caps {
                        if cap.chars().count() > 191 {
                            return Err("capability key exceeds target length".into());
                        }
                        if registry.contains_key(&cap) {
                            // Only explicitly mapped WordPress roles are promoted;
                            // unmapped roles remain preserved in raw metadata without Webshop access.
                            if let Some(mapped) = plan.role_maps.get(&cap) {
                                if enabled && mapped != "-" && !already_exists {
                                    assign_role(dst, user_id, mapped).await?;
                                }
                            }
                        } else if !already_exists {
                            sqlx::query("INSERT INTO user_capabilities (user_id,capability_key,capability_value,source) VALUES (?,?,?,'wordpress')")
                                .bind(user_id).bind(cap).bind(enabled).execute(&mut *dst).await?;
                        }
                    }
                }
            }
        }
    }
    report.metadata_checked += 1;
    Ok(())
}

/// Resolve only existing Webshop roles; never create permission definitions implicitly.
/// Chỉ tra role Webshop tồn tại; không tự tạo quyền quản trị theo dữ liệu WordPress.
async fn role_id(dst: &mut MySqlConnection, key: &str) -> Result<u64, Error> {
    sqlx::query_scalar("SELECT id FROM roles WHERE role_key=?")
        .bind(key)
        .fetch_optional(dst)
        .await?
        .ok_or_else(|| "mapped target role does not exist".into())
}

/// Assign a validated role with an idempotent insert.
/// Gán role đã kiểm tra, không tạo trùng liên kết user-role.
async fn assign_role(dst: &mut MySqlConnection, user: u64, role: &str) -> Result<(), Error> {
    let role = role_id(dst, role).await?;
    sqlx::query("INSERT INTO user_roles (user_id,role_id) VALUES (?,?) ON DUPLICATE KEY UPDATE user_id=VALUES(user_id)").bind(user).bind(role).execute(dst).await?;
    Ok(())
}

/// Fingerprint source data without logging password hashes or metadata values.
/// Tính fingerprint nội bộ để nhận diện thay đổi; không in thông tin nhạy cảm.
fn fingerprint(value: &impl Serialize) -> Result<String, Error> {
    Ok(format!("{:x}", Sha256::digest(serde_json::to_vec(value)?)))
}

/// Annotate a failing source row with a redacted database error.
/// Chỉ báo bảng và ID nguồn khi lỗi; không đưa giá trị cá nhân vào thông báo.
fn row_error(kind: &str, id: u64, error: Error) -> Error {
    format!("{kind} source ID {id}: {}", redact_error(error)).into()
}

/// Hide database/server diagnostics that can contain email addresses or source values.
/// Che thông báo SQL có thể chứa email, hash hay giá trị nguồn.
fn redact_error(error: Error) -> Error {
    if let Some(error) = error.downcast_ref::<sqlx::Error>() {
        match error {
            sqlx::Error::Database(error) => return format!("database rejected import (code {}); transaction rolled back", error.code().as_deref().unwrap_or("unknown")).into(),
            sqlx::Error::ColumnDecode { index, .. } => return format!("column decoding failed at {index}; check target column types").into(),
            _ => return "database/connection failure; rerun safely after checking connectivity and schema".into(),
        }
    }
    error
}

#[cfg(test)]
mod tests;
