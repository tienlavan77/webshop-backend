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

/// Inspect a WordPress source and produce a module report without writes.
/// Kiểm tra nguồn WordPress và tạo report module mà không ghi dữ liệu.
pub async fn execute(
    host: String,
    port: u16,
    database: String,
    user: String,
    prefix: String,
    _source_system: String,
    _batch_size: u32,
    module: String,
) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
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
    let settings = Settings::from_env()?;
    let target = create_pool(&settings.database).await?;
    let module = MigrationModule::parse(&module)?;
    let report = MigrationOrchestrator::new(target)
        .preflight(&source, module)
        .await
        .map_err(std::io::Error::other)?;
    println!("{}", serde_json::to_string_pretty(&report)?);
    println!("Preflight only: no target rows were changed.");
    Ok(())
}
