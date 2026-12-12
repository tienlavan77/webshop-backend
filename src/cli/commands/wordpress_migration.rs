//! Single-module WordPress migration CLI and shared source/target configuration loading.
//! CLI preflight cho pipeline migration WordPress dạng module.

use super::migration_config::{self, ConfigLocation};
use crate::{
    config::Settings,
    infrastructure::database::pool::create_pool,
    modules::migration::{
        MigrationModule, MigrationOrchestrator,
        source::{WordPressSource, WordPressSourceConfig},
    },
};

/// Load WP configuration, preflight a module and commit only on explicit confirmation.
/// Đọc cấu hình WP, preflight module và chỉ commit khi người dùng xác nhận.
pub async fn execute(
    location: ConfigLocation,
    host: Option<String>,
    port: Option<u16>,
    database: Option<String>,
    user: Option<String>,
    prefix: Option<String>,
    module: String,
    confirm: bool,
) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    let module = MigrationModule::parse(&module).map_err(std::io::Error::other)?;
    let (source, target) = connect(location, host, port, database, user, prefix).await?;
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

/// Open the selected environment's read-only source and Webshop target without exporting secrets.
pub(super) async fn connect(
    location: ConfigLocation,
    host: Option<String>,
    port: Option<u16>,
    database: Option<String>,
    user: Option<String>,
    prefix: Option<String>,
) -> Result<(WordPressSource, sqlx::MySqlPool), Box<dyn std::error::Error + Send + Sync>> {
    let path = location
        .resolve()
        .map_err(|error| std::io::Error::other(format!("{error:?}")))?;
    let values = migration_config::read(&path)
        .map_err(|error| std::io::Error::other(format!("{error:?}")))?;
    let settings = if path.exists() {
        Settings::from_values(&values)?
    } else if location.env_file.is_some()
        || location.site.is_some()
        || std::env::var_os("WEBSHOP_ENV_FILE").is_some()
    {
        return Err(std::io::Error::other("Selected environment file does not exist").into());
    } else {
        Settings::from_env()?
    };
    let value = |key: &str| values.get(key).cloned().or_else(|| std::env::var(key).ok());
    let host = host
        .or_else(|| value("WP_HOST"))
        .unwrap_or_else(|| "127.0.0.1".into());
    let port = match port {
        Some(value) => value,
        None => value("WP_PORT")
            .unwrap_or_else(|| "3306".into())
            .parse::<u16>()
            .map_err(|_| std::io::Error::other("WP_PORT must be a valid port"))?,
    };
    let database = database
        .or_else(|| value("WP_DATABASE"))
        .filter(|s| !s.trim().is_empty())
        .ok_or_else(|| std::io::Error::other("set WP_DATABASE or --database"))?;
    let user = user
        .or_else(|| value("WP_USER"))
        .filter(|s| !s.trim().is_empty())
        .ok_or_else(|| std::io::Error::other("set WP_USER or --user"))?;
    let prefix = prefix
        .or_else(|| value("WP_TABLE_PREFIX"))
        .or_else(|| value("WP_PREFIX"))
        .unwrap_or_else(|| "wp_".into());
    let password = match value("WP_PASSWORD") {
        Some(password) => password,
        None => rpassword::prompt_password("WordPress database password: ")?,
    };
    let source = WordPressSource::connect(WordPressSourceConfig {
        host,
        port,
        database,
        user,
        password,
        prefix,
    })
    .await
    .map_err(|_| {
        std::io::Error::other("Cannot connect to WordPress source; credentials redacted")
    })?;
    let target = create_pool(&settings.database).await?;
    Ok((source, target))
}
