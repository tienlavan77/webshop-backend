//! Inspect embedded WordPress mapping policies and table coverage without importing records.

use super::migration_config::{self, ConfigLocation};
use crate::{
    config::Settings,
    infrastructure::database::pool::create_pool,
    modules::migration::{policy, registry},
};
use clap::Args;

/// Display all table contracts or check their column inventory against a selected destination.
#[derive(Debug, Args)]
pub struct MappingArgs {
    #[command(flatten)]
    pub location: ConfigLocation,
    #[arg(long)]
    pub table: Option<String>,
    /// Read information_schema and verify column coverage; never import or repair rows.
    #[arg(long)]
    pub check: bool,
}

/// Print release-bound mapping provenance and honest adapter coverage; optional checks are read-only.
pub async fn execute(args: MappingArgs) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    let registry = registry::load().map_err(std::io::Error::other)?;
    let policies = policy::policies().map_err(std::io::Error::other)?;
    let tables: Vec<_> = registry
        .tables
        .iter()
        .filter(|table| args.table.as_ref().is_none_or(|name| name == &table.name))
        .collect();
    if tables.is_empty() {
        return Err(std::io::Error::other("Unknown mapping table").into());
    }
    if args.check {
        let path = args
            .location
            .resolve()
            .map_err(|e| std::io::Error::other(format!("{e:?}")))?;
        if !path.is_file() {
            return Err(std::io::Error::other("Selected environment file does not exist").into());
        }
        let values =
            migration_config::read(&path).map_err(|e| std::io::Error::other(format!("{e:?}")))?;
        let settings = Settings::from_values(&values)?;
        let pool = create_pool(&settings.database).await?;
        let result = registry.validate_target(&pool, &tables).await;
        pool.close().await;
        result.map_err(std::io::Error::other)?;
    }
    println!(
        "{}",
        serde_json::to_string_pretty(&serde_json::json!({
            "version": registry.version,
            "schema_version": registry.schema_version,
            "checksum": registry::checksum(),
            "field_engine_complete": registry.field_engine_complete,
            "policies": {
                "duplicate_username": policies.duplicate_username,
                "duplicate_email": policies.duplicate_email,
                "missing_mapping": policies.missing_mapping,
                "changed_source": policies.changed_source,
                "changed_fingerprint": policies.changed_fingerprint,
                "dangling_target": policies.dangling_target
            },
        "column_inventory_checked": args.check,
            "table_count": tables.len(),
            "tables": tables
        }))?
    );
    Ok(())
}
