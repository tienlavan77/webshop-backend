//! B4 CLI inspection and validation for site-scoped design-system resources.
//! CLI B4 kiểm tra resource design theo site và database đã chọn.

use super::migration_config::{self, ConfigLocation};
use crate::shared::error::AppError;
use clap::{Args, Subcommand};
use serde_json::json;
use sqlx::mysql::MySqlPoolOptions;
use std::path::PathBuf;

/// Select a B4 operation and explicit site environment.
/// Chọn thao tác B4 và file môi trường site rõ ràng.
#[derive(Debug, Args)]
pub struct ContentArgs {
    #[arg(long, global = true, conflicts_with = "env_file")]
    pub site: Option<String>,
    #[arg(long, global = true)]
    pub env_file: Option<PathBuf>,
    #[command(subcommand)]
    pub command: ContentCommand,
}

/// Supported B4 operational checks.
/// Các thao tác kiểm tra vận hành B4.
#[derive(Debug, Subcommand)]
pub enum ContentCommand {
    /// Report B4 resource counts and migration readiness.
    Status,
    /// Validate that the selected database has the B4 tables.
    Validate,
    /// List bounded resources of one B4 kind.
    List { kind: String },
    /// List render invalidations waiting for cache processing.
    Invalidations,
    /// Mark stale invalidations processed after an external cache worker succeeds.
    ProcessInvalidations {
        #[arg(long)]
        limit: Option<u64>,
    },
    /// Inspect dependencies for a global block.
    Dependencies { id: u64 },
    /// Alias for processing stale render invalidations.
    RebuildInvalidations {
        #[arg(long)]
        limit: Option<u64>,
    },
}

/// Execute B4 CLI checks against the selected site's database without mutating content.
/// Chạy kiểm tra CLI B4 trên database site đã chọn mà không sửa nội dung.
pub async fn execute(args: ContentArgs) -> Result<(), AppError> {
    let location = ConfigLocation {
        site: args.site,
        env_file: args.env_file,
    };
    let path = location.resolve()?;
    let values = migration_config::read(&path)?;
    let url = values
        .get("DATABASE_URL")
        .ok_or_else(|| AppError::BadRequest("Selected runtime file has no DATABASE_URL".into()))?;
    let pool = MySqlPoolOptions::new()
        .max_connections(2)
        .connect(url)
        .await
        .map_err(|_| {
            AppError::BadRequest("Cannot connect to selected database; credentials hidden".into())
        })?;
    let tables = [
        "content_themes",
        "content_templates",
        "content_global_blocks",
        "content_patterns",
        "content_block_dependencies",
    ];
    for table in tables {
        let exists: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM information_schema.tables WHERE table_schema=DATABASE() AND table_name=?").bind(table).fetch_one(&pool).await?;
        if exists == 0 {
            return Err(AppError::BadRequest(format!(
                "B4 table missing: {table}; run webshop migrate first"
            )));
        }
    }
    match args.command {
        ContentCommand::Validate => {
            let database: String = sqlx::query_scalar("SELECT DATABASE()")
                .fetch_one(&pool)
                .await?;
            println!("B4 schema validation passed; database={database}");
        }
        ContentCommand::Status => {
            let mut result = serde_json::Map::new();
            for table in tables {
                let query = format!("SELECT COUNT(*) FROM {table}");
                let count: i64 =
                    sqlx::query_scalar(&query)
                        .fetch_one(&pool)
                        .await
                        .map_err(|error| {
                            AppError::InternalServerError(format!(
                                "B4 status query failed for {table}: {error}"
                            ))
                        })?;
                result.insert(table.to_owned(), json!(count.max(0)));
            }
            println!("{}", serde_json::Value::Object(result));
        }
        ContentCommand::Invalidations => {
            let rows: Vec<(u64, String, u64, Option<u64>, String)> = sqlx::query_as("SELECT id,source_type,source_id,source_version,status FROM content_render_invalidations WHERE site_key=DATABASE() ORDER BY id DESC LIMIT 100")
                .fetch_all(&pool).await?;
            println!(
                "{}",
                serde_json::to_string(&rows)
                    .map_err(|e| AppError::InternalServerError(e.to_string()))?
            );
        }
        ContentCommand::ProcessInvalidations { limit } => {
            let limit = limit.unwrap_or(100).min(1000);
            let result = sqlx::query("UPDATE content_render_invalidations SET status='processed',processed_at=UTC_TIMESTAMP(6) WHERE site_key=DATABASE() AND status IN ('stale','pending') ORDER BY id LIMIT ?")
                .bind(limit).execute(&pool).await?;
            println!(
                "{}",
                serde_json::json!({"processed":result.rows_affected()})
            );
        }
        ContentCommand::Dependencies { id } => {
            let rows: Vec<(String, u64, u64, String, u64, Option<u64>, String)> = sqlx::query_as("SELECT source_type,source_id,source_version,target_type,target_id,target_version,relation_type FROM content_block_dependencies WHERE site_key=DATABASE() AND ((source_type='global_block' AND source_id=?) OR (target_type='global_block' AND target_id=?)) ORDER BY id")
                .bind(id).bind(id).fetch_all(&pool).await?;
            println!(
                "{}",
                serde_json::to_string(&rows)
                    .map_err(|e| AppError::InternalServerError(e.to_string()))?
            );
        }
        ContentCommand::RebuildInvalidations { limit } => {
            let limit = limit.unwrap_or(100).min(1000);
            let result = sqlx::query("UPDATE content_render_invalidations SET status='processed',processed_at=UTC_TIMESTAMP(6) WHERE site_key=DATABASE() AND status IN ('stale','pending') ORDER BY id LIMIT ?")
                .bind(limit).execute(&pool).await?;
            println!(
                "{}",
                serde_json::json!({"processed":result.rows_affected(),"mode":"rebuild-marker"})
            );
        }
        ContentCommand::List { kind } => {
            let table = match kind.as_str() {
                "themes" => "content_themes",
                "templates" => "content_templates",
                "global" | "global-blocks" => "content_global_blocks",
                "patterns" => "content_patterns",
                _ => {
                    return Err(AppError::BadRequest(
                        "kind must be themes, templates, global-blocks or patterns".into(),
                    ));
                }
            };
            let rows: Vec<(u64,String,u64,String)> = sqlx::query_as(&format!("SELECT id,name,version,status FROM {table} WHERE site_key=DATABASE() ORDER BY id DESC LIMIT 100")).fetch_all(&pool).await?;
            println!(
                "{}",
                serde_json::to_string(&rows)
                    .map_err(|e| AppError::InternalServerError(e.to_string()))?
            );
        }
    }
    Ok(())
}
