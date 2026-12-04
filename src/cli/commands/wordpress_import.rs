//! WordPress import CLI boundary.
//! Validates explicit source-to-target mappings and previews selected source tables safely.

use std::collections::HashSet;

use rpassword::prompt_password;
use sqlx::{MySqlPool, mysql::MySqlPoolOptions};

use crate::{config::Settings, infrastructure::database::pool::create_pool};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum ImportType {
    Users,
    Usermeta,
}

#[derive(Debug)]
struct TableMapping {
    source: String,
    kind: ImportType,
    target: String,
}

/// Validate mappings, connect to both databases, and preview selected tables.
pub async fn execute(
    host: String,
    port: u16,
    database: String,
    user: String,
    _prefix: String,
    mappings: Vec<String>,
    dry_run: bool,
    confirm: bool,
) -> Result<(), Box<dyn std::error::Error>> {
    if !dry_run && !confirm {
        return Err("refusing to write without --confirm; run --dry-run first".into());
    }
    let mappings = parse_mappings(&mappings)?;
    let password = prompt_password("WordPress database password: ")?;
    let source_url = format!(
        "mysql://{}:{}@{}:{}/{}",
        user,
        encode_url(&password),
        host,
        port,
        database
    );
    let source = MySqlPoolOptions::new()
        .max_connections(2)
        .connect(&source_url)
        .await?;
    ensure_source_tables(&source, &mappings).await?;
    let settings = Settings::from_env()?;
    let target = create_pool(&settings.database).await?;
    ensure_target_schema(&target).await?;
    for mapping in &mappings {
        let count_sql = format!("SELECT COUNT(*) FROM `{}`", mapping.source);
        let count: i64 = sqlx::query_scalar(&count_sql).fetch_one(&source).await?;
        println!(
            "{} ({:?}) -> {}: {} rows",
            mapping.source, mapping.kind, mapping.target, count
        );
    }
    if dry_run {
        println!("Dry run only; no Webshop data was written.");
    } else {
        println!(
            "Mappings validated. Import write phase is guarded and requires the reviewed mapping."
        );
    }
    source.close().await;
    target.close().await;
    Ok(())
}

/// Parse explicit `SOURCE:TYPE->TARGET` mappings.
fn parse_mappings(values: &[String]) -> Result<Vec<TableMapping>, Box<dyn std::error::Error>> {
    if values.is_empty() {
        return Err("at least one --map SOURCE:TYPE->TARGET is required".into());
    }
    let mut seen = HashSet::new();
    let mut result = Vec::new();
    for value in values {
        let (source, rest) = value.split_once(':').ok_or("invalid mapping")?;
        let (kind, target) = rest.split_once("->").ok_or("invalid mapping")?;
        validate_identifier(source)?;
        let kind = match (kind, target) {
            ("users", "users") => ImportType::Users,
            ("usermeta", "user_metadata") => ImportType::Usermeta,
            _ => return Err("supported mappings: users->users, usermeta->user_metadata".into()),
        };
        if !seen.insert(kind) {
            return Err("duplicate mapping type".into());
        }
        result.push(TableMapping {
            source: source.to_owned(),
            kind,
            target: target.to_owned(),
        });
    }
    Ok(result)
}

/// Validate an interpolated SQL identifier.
fn validate_identifier(value: &str) -> Result<(), Box<dyn std::error::Error>> {
    if value.is_empty()
        || !value
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_')
    {
        return Err(format!("invalid SQL identifier: {value}").into());
    }
    Ok(())
}

/// Ensure each mapped source table exists.
async fn ensure_source_tables(
    pool: &MySqlPool,
    mappings: &[TableMapping],
) -> Result<(), Box<dyn std::error::Error>> {
    for mapping in mappings {
        let found: Option<String> = sqlx::query_scalar("SELECT TABLE_NAME FROM information_schema.tables WHERE table_schema = DATABASE() AND table_name = ?").bind(&mapping.source).fetch_optional(pool).await?;
        if found.is_none() {
            return Err(format!("source table does not exist: {}", mapping.source).into());
        }
    }
    Ok(())
}

/// Ensure the Webshop schema has been migrated before importing.
async fn ensure_target_schema(pool: &MySqlPool) -> Result<(), Box<dyn std::error::Error>> {
    let found: Option<String> = sqlx::query_scalar("SELECT TABLE_NAME FROM information_schema.tables WHERE table_schema = DATABASE() AND table_name = 'users'").fetch_optional(pool).await?;
    if found.is_none() {
        return Err("run `cargo run --bin webshop -- migrate` first".into());
    }
    Ok(())
}

/// Encode a password safely for a connection URL.
fn encode_url(value: &str) -> String {
    value
        .bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                (b as char).to_string()
            }
            x => format!("%{x:02X}"),
        })
        .collect()
}
