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
    if module == "users" {
        eprintln!(
            "User pipeline: roles definition audit → users → user_profiles → user_addresses → user_roles"
        );
    }
    let module = MigrationModule::parse(&module).map_err(std::io::Error::other)?;
    let (source, target) = connect(location, host, port, database, user, prefix).await?;
    let report = MigrationOrchestrator::new(target)
        .run(&source, module, confirm)
        .await
        .map_err(std::io::Error::other)?;
    println!("{}", serde_json::to_string_pretty(&report)?);
    if let Some(media) = &report.media {
        if confirm {
            println!(
                "Media records committed individually: inserted={}, existing={}, deferred={}; complete={}",
                report.inserted, report.existing, media.deferred, media.complete
            );
        } else {
            println!(
                "Preflight only: no target rows or destination files changed; planned={}, deferred={}, complete={}",
                media.planned, media.deferred, media.complete
            );
        }
        if !media.complete {
            return Err(std::io::Error::other("Media partial: independent attachments were processed; inspect media.issues and rerun deferred IDs after resolving their causes").into());
        }
        return Ok(());
    }
    if let Some(terms) = &report.terms {
        if confirm {
            println!(
                "Terms committed individually: inserted={}, existing={}, deferred={}; parent_linked={}, image_linked={}; complete={}",
                report.inserted,
                report.existing,
                terms.deferred,
                terms.parent_linked,
                terms.image_linked,
                terms.complete
            );
        } else {
            println!(
                "Preflight only: no target rows were changed; planned={}, deferred={}, complete={}",
                terms.planned, terms.deferred, terms.complete
            );
        }
        if !terms.complete {
            return Err(std::io::Error::other("Terms partial: independent terms were processed; inspect terms.issues and rerun after resolving pending records or relations").into());
        }
        return Ok(());
    }
    if let Some(attributes) = &report.attributes {
        if confirm {
            println!(
                "Attributes committed: definitions={}, values={}, product_assignments={}, allowed_values={}, variant_selections={}, warnings={}",
                attributes.definitions.inserted,
                attributes.values.inserted,
                attributes.product_assignments.inserted,
                attributes.allowed_values.inserted,
                attributes.variant_selections.inserted,
                attributes.warnings.len()
            );
        } else {
            println!(
                "Preflight only: no target rows changed; attributes_checked={}, pending={}, warnings={}",
                report.checked,
                attributes.definitions.pending
                    + attributes.values.pending
                    + attributes.product_assignments.pending
                    + attributes.allowed_values.pending
                    + attributes.variant_selections.pending,
                attributes.warnings.len()
            );
        }
        if !attributes.incomplete_sections.is_empty()
            || !attributes.orphan_variants_excluded.is_empty()
        {
            return Err(std::io::Error::other("Attributes partial: inspect attributes warnings/incomplete_sections and rerun pending records").into());
        }
        return Ok(());
    }
    if let Some(rel) = &report.product_relations {
        println!(
            "{}: inserted={}, existing={}, pending={}, invalid={}, complete={}",
            report.module, rel.inserted, rel.existing, rel.pending, rel.invalid, rel.complete
        );
        if !rel.complete {
            return Err(std::io::Error::other("Product relation module partial; inspect product_relations.issues and rerun pending records").into());
        }
        return Ok(());
    }
    if let Some(product) = &report.product {
        if confirm {
            println!(
                "Products committed individually: products_inserted={}, variants_inserted={}, default_variants={}, meta_inserted={}, contents_inserted={}, images_inserted={}, deferred={}, complete={}",
                product.products_inserted,
                product.variants_inserted,
                product.default_variants,
                product.meta_inserted,
                product.contents_inserted,
                product.images_inserted,
                product.deferred,
                product.complete
            );
        } else {
            println!(
                "Preflight only: no target rows changed; products_planned={}, deferred={}, complete={}",
                product.checked, product.deferred, product.complete
            );
        }
        if !product.complete {
            return Err(std::io::Error::other(
                "Products partial: inspect product.issues and rerun pending records",
            )
            .into());
        }
        return Ok(());
    }
    if report.module == "orders" {
        if let Some(failures) = &report.order_failures {
            if !failures.is_empty() {
                println!(
                    "Orders partial: checked={}, inserted={}, existing={}, deferred={}",
                    report.checked,
                    report.inserted,
                    report.existing,
                    failures.len()
                );
                return Err(std::io::Error::other(
                    "Orders partial: inspect order_failures and rerun deferred orders",
                )
                .into());
            }
        }
        if confirm {
            println!(
                "Orders committed individually: inserted={}, existing={}, complete=true",
                report.inserted, report.existing
            );
        } else {
            println!(
                "Preflight only: no target rows changed; orders_checked={}, existing={}, deferred=0",
                report.checked, report.existing
            );
        }
        return Ok(());
    }
    if let Some(cms) = &report.cms {
        if confirm {
            println!(
                "CMS records committed individually: inserted={}, existing={}, deferred={}; term_links_inserted={}; complete={}",
                report.inserted,
                report.existing,
                cms.deferred,
                cms.term_links_inserted,
                cms.complete
            );
        } else {
            println!(
                "Preflight only: no target rows changed; planned={}, deferred={}, complete={}",
                cms.planned, cms.deferred, cms.complete
            );
        }
        if !cms.complete {
            return Err(std::io::Error::other("CMS partial: independent records continued; inspect cms.issues and rerun after resolving pending records/relations").into());
        }
        return Ok(());
    }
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
    // Keep source coordinates and credentials inside the same selected environment boundary.
    // Missing keys in a site file must not be filled from another shell/site's WP_* variables.
    let source_values = if path.is_file() {
        values
    } else {
        std::env::vars().collect()
    };
    let value = |key: &str| source_values.get(key).cloned();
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
    let mut source = WordPressSource::connect(WordPressSourceConfig {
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
    source.set_runtime(
        source_values,
        path.parent()
            .ok_or("missing configuration directory")?
            .to_path_buf(),
    );
    let target = create_pool(&settings.database).await?;
    Ok((source, target))
}
