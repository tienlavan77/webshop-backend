//! CLI preflight for the modular WordPress migration pipeline.
//! CLI preflight cho pipeline migration WordPress dạng module.

use crate::{
    config::Settings,
    infrastructure::database::pool::create_pool,
    modules::migration::{
        MigrationModule, MigrationOrchestrator,
        source::{WordPressSource, WordPressSourceConfig},
    },
};
use std::env;

/// Load WP configuration, preflight a module and commit only on explicit confirmation.
/// Đọc cấu hình WP, preflight module và chỉ commit khi người dùng xác nhận.
pub async fn execute(
    host: Option<String>,
    port: Option<u16>,
    database: Option<String>,
    user: Option<String>,
    prefix: Option<String>,
    module: String,
    confirm: bool,
) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    // Override with the repository .env first so WP_* is available even when the installed CLI already has target settings.
    let _ = dotenvy::dotenv_override();
    let settings = Settings::from_env()?;
    let module = MigrationModule::parse(&module).map_err(std::io::Error::other)?;
    let host = host
        .or_else(|| env::var("WP_HOST").ok())
        .unwrap_or_else(|| "127.0.0.1".into());
    let port = match port {
        Some(value) => value,
        None => env::var("WP_PORT")
            .unwrap_or_else(|_| "3306".into())
            .parse::<u16>()
            .map_err(|_| std::io::Error::other("WP_PORT must be a valid port"))?,
    };
    let database = database
        .or_else(|| env::var("WP_DATABASE").ok())
        .filter(|s| !s.trim().is_empty())
        .ok_or_else(|| std::io::Error::other("set WP_DATABASE or --database"))?;
    let user = user
        .or_else(|| env::var("WP_USER").ok())
        .filter(|s| !s.trim().is_empty())
        .ok_or_else(|| std::io::Error::other("set WP_USER or --user"))?;
    let prefix = prefix
        .or_else(|| env::var("WP_TABLE_PREFIX").ok())
        .or_else(|| env::var("WP_PREFIX").ok())
        .unwrap_or_else(|| "wp_".into());
    let password = env::var("WP_PASSWORD")
        .or_else(|_| rpassword::prompt_password("WordPress database password: "))?;
    let source = WordPressSource::connect(WordPressSourceConfig {
        host,
        port,
        database,
        user,
        password,
        prefix,
    })
    .await?;
    let target = create_pool(&settings.database).await?;
    let report = MigrationOrchestrator::new(target)
        .run(&source, module, confirm)
        .await
        .map_err(std::io::Error::other)?;
    println!("{}", serde_json::to_string_pretty(&report)?);
    if confirm {
        println!("Migration committed atomically.");
    } else {
        println!("Preflight only: no target rows were changed.");
    }
    Ok(())
}
