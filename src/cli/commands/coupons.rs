//! Coupon catalog CLI for listing, creating, disabling and inspecting rules.
//! CLI quản trị catalog coupon với cùng cơ chế chọn database theo site.

use super::migration_config::{self, ConfigLocation};
use crate::shared::error::AppError;
use clap::{Args, Subcommand};
use serde_json::json;
use sqlx::mysql::MySqlPoolOptions;
use std::path::PathBuf;

/// Coupon command options and selected site environment.
#[derive(Debug, Args)]
pub struct CouponArgs {
    #[arg(long, global = true, conflicts_with = "env_file")]
    pub site: Option<String>,
    #[arg(long, global = true)]
    pub env_file: Option<PathBuf>,
    #[command(subcommand)]
    pub command: CouponCommand,
}

/// Supported coupon catalog operations.
#[derive(Debug, Subcommand)]
pub enum CouponCommand {
    /// List coupon definitions.
    List,
    /// Read one coupon definition.
    Get { id: u64 },
    /// Create one coupon definition.
    Create {
        code: String,
        discount_type: String,
        discount_value: String,
    },
    /// Disable a coupon without deleting its history.
    Disable { id: u64 },
}

/// Execute a coupon catalog operation against the selected site database.
pub async fn execute(args: CouponArgs) -> Result<(), AppError> {
    let path = ConfigLocation {
        site: args.site,
        env_file: args.env_file,
    }
    .resolve()?;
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
    let result = match args.command {
        CouponCommand::List => sqlx::query_as::<_, (u64, String, String, String, String)>("SELECT id,code,discount_type,CAST(discount_value AS CHAR),status FROM coupons ORDER BY id DESC").fetch_all(&pool).await?.into_iter().map(|(id,code,typ,value,status)| json!({"id":id.to_string(),"code":code,"discount_type":typ,"discount_value":value,"status":status})).collect::<Vec<_>>(),
        CouponCommand::Get { id } => { let row = sqlx::query_as::<_, (u64, String, String, String, String)>("SELECT id,code,discount_type,CAST(discount_value AS CHAR),status FROM coupons WHERE id=?").bind(id).fetch_optional(&pool).await?.ok_or(AppError::NotFound)?; vec![json!({"id":row.0.to_string(),"code":row.1,"discount_type":row.2,"discount_value":row.3,"status":row.4})] },
        CouponCommand::Create { code, discount_type, discount_value } => { let result = sqlx::query("INSERT INTO coupons(code,discount_type,discount_value) VALUES(?,?,?)").bind(code).bind(discount_type).bind(discount_value).execute(&pool).await?; vec![json!({"id":result.last_insert_id().to_string()})] },
        CouponCommand::Disable { id } => { let result = sqlx::query("UPDATE coupons SET status='disabled' WHERE id=?").bind(id).execute(&pool).await?; if result.rows_affected() == 0 { return Err(AppError::NotFound); } vec![json!({"id":id.to_string(),"status":"disabled"})] },
    };
    println!(
        "{}",
        serde_json::to_string_pretty(&result)
            .map_err(|e| AppError::InternalServerError(e.to_string()))?
    );
    Ok(())
}
