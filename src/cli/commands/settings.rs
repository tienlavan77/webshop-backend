//! Shop settings CLI selects one existing runtime file and shares API validation and transactions.
use super::migration_config::{self, ConfigLocation};
use crate::{
    modules::settings::{
        dto::{self, Batch, SettingsError},
        service,
    },
    shared::error::AppError,
};
use clap::{Args, Subcommand, ValueEnum};
use serde_json::{Value, json};
use std::path::PathBuf;

/// Settings command arguments accept site selection in any subcommand position.
#[derive(Debug, Args)]
pub struct SettingsArgs {
    #[arg(long, global = true, conflicts_with = "env_file")]
    pub site: Option<String>,
    #[arg(long, global = true)]
    pub env_file: Option<PathBuf>,
    #[command(subcommand)]
    pub command: Command,
}
/// Available output encodings; JSON is machine-readable and the current default.
#[derive(Debug, Clone, ValueEnum)]
pub enum Output {
    Json,
}
/// Supported inspection and atomic mutation operations.
#[derive(Debug, Subcommand)]
pub enum Command {
    List {
        #[arg(long)]
        group: Option<String>,
        #[arg(long, value_enum, default_value = "json")]
        output: Output,
    },
    Schema,
    Get {
        key: String,
    },
    Set {
        key: String,
        #[arg(long, conflicts_with = "json", required_unless_present = "json")]
        value: Option<String>,
        #[arg(long)]
        json: Option<String>,
        #[arg(long)]
        check: bool,
    },
    Apply {
        #[arg(long)]
        file: PathBuf,
        #[arg(long)]
        check: bool,
    },
    Init {
        #[arg(long)]
        check: bool,
    },
}

/// Resolve one selected database without changing process environment or runtime files.
pub async fn execute(args: SettingsArgs) -> Result<(), SettingsError> {
    let location = ConfigLocation {
        site: args.site,
        env_file: args.env_file,
    };
    let path = location.resolve()?;
    if !path.is_file() {
        return Err(AppError::BadRequest("Selected environment file does not exist".into()).into());
    }
    let values = migration_config::read(&path)?;
    if values
        .get("APP_ENV")
        .is_some_and(|s| !matches!(s.as_str(), "development" | "production" | "test"))
    {
        return Err(AppError::BadRequest("Invalid APP_ENV in selected runtime file".into()).into());
    }
    if (location.site.is_some()
        || path.file_name().is_some_and(|s| s == "webshop.env")
        || values.contains_key("WEBSHOP_INSTALL_ID"))
        && !values.contains_key("APP_ENV")
    {
        return Err(
            AppError::BadRequest("Installed runtime file must declare APP_ENV".into()).into(),
        );
    }

    if values.get("APP_ENV").is_some_and(|s| s == "production")
        && path.file_name().is_some_and(|s| s == ".env")
        && location.site.is_none()
        && location.env_file.is_none()
        && std::env::var_os("WEBSHOP_ENV_FILE").is_none()
    {
        return Err(AppError::BadRequest(
            "Production .env requires explicit --site or --env-file".into(),
        )
        .into());
    }
    let url = values
        .get("DATABASE_URL")
        .filter(|s| !s.trim().is_empty())
        .ok_or_else(|| AppError::BadRequest("Selected runtime file has no DATABASE_URL".into()))?;
    let parsed = url::Url::parse(url).map_err(|_| {
        AppError::BadRequest("Invalid target database URL; credentials hidden".into())
    })?;
    eprintln!(
        "Settings target: {} / database {}",
        path.display(),
        parsed.path().trim_start_matches('/')
    );
    let pool = sqlx::mysql::MySqlPoolOptions::new()
        .max_connections(2)
        .connect(url)
        .await
        .map_err(|_| {
            AppError::BadRequest("Cannot connect to selected database; credentials hidden".into())
        })?;
    let result = match args.command {
        Command::List { group, .. } => service::values(&pool, group.as_deref(), false).await?,
        Command::Schema => service::schema(&pool).await?,
        Command::Get { key } => {
            let all = service::values(&pool, None, false).await?;
            json!({"key":key,"data":all.get(&key).ok_or(AppError::NotFound)?})
        }
        Command::Set {
            key,
            value,
            json,
            check,
        } => {
            let data = match (value, json) {
                (Some(value), None) => Value::String(value),
                (None, Some(text)) => dto::parse::<Value>(text.as_bytes())?,
                _ => {
                    return Err(AppError::BadRequest(
                        "Select exactly one of --value and --json".into(),
                    )
                    .into());
                }
            };
            let mut values = serde_json::Map::new();
            values.insert(key, data);
            let mut result = service::apply(&pool, values, check, false).await?;
            result["check_only"] = json!(check);
            result
        }
        Command::Apply { file, check } => {
            use std::io::Read;
            let file = std::fs::File::open(file)
                .map_err(|_| AppError::BadRequest("Cannot read settings file".into()))?;
            let mut bytes = Vec::new();
            file.take(32769)
                .read_to_end(&mut bytes)
                .map_err(|_| AppError::BadRequest("Cannot read settings file".into()))?;
            let batch: Batch = dto::parse(&bytes)?;
            let mut result = service::apply(&pool, batch.settings, check, false).await?;
            result["check_only"] = json!(check);
            result
        }
        Command::Init { check } => {
            let mut result = service::init(&pool, check).await?;
            result["check_only"] = json!(check);
            result
        }
    };
    println!(
        "{}",
        serde_json::to_string_pretty(&result).expect("settings JSON serializes")
    );
    pool.close().await;
    Ok(())
}
