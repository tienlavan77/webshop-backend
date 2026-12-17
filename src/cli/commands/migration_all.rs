//! Discover WordPress source tables and coordinate supported importers without hiding partial runs.
//! Source discovery is read-only; each confirmed module retains its existing transaction boundary.

use super::{migration_config::ConfigLocation, wordpress_migration};
use crate::modules::migration::{
    MigrationModule, MigrationOrchestrator,
    policy::{self, ValidationState},
    registry,
    report::MigrationReport,
    source::SourceLocation,
    source::WordPressSource,
};
use clap::Args;
use serde::Serialize;
use sqlx::{Connection, MySqlPool};
use std::collections::{BTreeMap, BTreeSet};

type Error = Box<dyn std::error::Error + Send + Sync>;

/// Select an environment and explicitly authorize data writes separately from discovery.
#[derive(Debug, Args)]
pub struct AllArgs {
    #[command(flatten)]
    pub location: ConfigLocation,
    /// Commit supported modules; without this flag only read-only checks run.
    #[arg(long)]
    pub confirm: bool,
}

/// A discovered module and the exact source tables its importer reads.
#[derive(Debug, Serialize)]
struct Step {
    module: MigrationModule,
    required_tables: Vec<&'static str>,
}

/// The batch report distinguishes completed checks, failures and modules never attempted.
#[derive(Debug, Serialize)]
struct BatchReport {
    confirm: bool,
    source_system: String,
    source_connection: Option<SourceLocation>,
    mapping_policy_version: u32,
    mapping_registry_checksum: String,
    field_engine_complete: bool,
    mapping_sources: Vec<MappingSource>,
    source_tables: Vec<String>,
    post_types: BTreeMap<String, i64>,
    tables_without_importer: Vec<String>,
    plan: Vec<Step>,
    notes: Vec<String>,
    results: Vec<MigrationReport>,
    failures: BTreeMap<String, String>,
    pending_prerequisites: BTreeMap<String, String>,
    validation: BTreeMap<String, ValidationState>,
    not_attempted: Vec<String>,
    complete: bool,
}

/// Existing mapping namespaces are reported without guessing whether a database copy is the same site.
#[derive(Debug, Serialize)]
struct MappingSource {
    source_system: String,
    mappings: i64,
    selected: bool,
}

/// Inspect provenance read-only before import, keeping renamed databases separate from previous sources.
async fn inspect_mapping_sources(
    target: &MySqlPool,
    report: &mut BatchReport,
) -> Result<(), Error> {
    let sources: Vec<(String, i64)> = sqlx::query_as(
        "SELECT source_system,COUNT(*) FROM migration_entity_maps GROUP BY source_system ORDER BY source_system",
    ).fetch_all(target).await?;
    report.mapping_sources = sources
        .into_iter()
        .map(|(identity, mappings)| MappingSource {
            selected: identity == report.source_system,
            source_system: identity,
            mappings,
        })
        .collect();
    if !report.mapping_sources.is_empty() && !report.mapping_sources.iter().any(|s| s.selected) {
        eprintln!(
            "[source_identity_changed] No mappings for selected source {}; other source identities exist. Database copies are not automatically merged.",
            report.source_system
        );
        report.notes.push("[source_identity_changed] Target contains mappings for other source identities but none for this connection. Host, port, database and prefix define identity. Existing mappings were not reused or rewritten. A copied database is a separate source until continuity is explicitly verified; username/slug collisions remain errors.".into());
    }
    Ok(())
}

/// Choose importers by source content, avoiding duplicate customer and order aggregate imports.
fn plan(tables: &BTreeSet<String>, kinds: &BTreeMap<String, i64>) -> Vec<Step> {
    let mut steps = Vec::new();
    let has = |kind: &str| kinds.get(kind).copied().unwrap_or(0) > 0;
    let candidates: &[(bool, MigrationModule, &[&str])] = &[
        (
            tables.contains("users"),
            MigrationModule::Users,
            &["users", "usermeta"],
        ),
        (
            has("attachment"),
            MigrationModule::Media,
            &["posts", "postmeta", "users", "options"],
        ),
        (
            tables.contains("terms"),
            MigrationModule::Taxonomy,
            &["terms", "term_taxonomy"],
        ),
        (
            has("post")
                || has("page")
                || kinds.keys().any(|k| {
                    ![
                        "revision",
                        "attachment",
                        "product",
                        "product_variation",
                        "shop_order",
                        "shop_order_refund",
                        "nav_menu_item",
                    ]
                    .contains(&k.as_str())
                }),
            MigrationModule::Cms,
            &[
                "posts",
                "postmeta",
                "term_relationships",
                "term_taxonomy",
                "users",
                "terms",
                "options",
            ],
        ),
        (
            has("product"),
            MigrationModule::Products,
            &[
                "posts",
                "postmeta",
                "wc_product_meta_lookup",
                "options",
                "term_relationships",
                "term_taxonomy",
            ],
        ),
        (
            has("product_variation"),
            MigrationModule::Variants,
            &["posts", "postmeta"],
        ),
        (
            has("product")
                || has("product_variation")
                || tables.contains("woocommerce_attribute_taxonomies"),
            MigrationModule::Attributes,
            &[
                "woocommerce_attribute_taxonomies",
                "terms",
                "term_taxonomy",
                "termmeta",
                "posts",
                "postmeta",
                "term_relationships",
            ],
        ),
        (
            has("shop_order") || has("shop_order_refund"),
            MigrationModule::Orders,
            &[
                "posts",
                "postmeta",
                "users",
                "woocommerce_order_items",
                "woocommerce_order_itemmeta",
                "comments",
                "commentmeta",
            ],
        ),
        (
            tables.contains("postmeta"),
            MigrationModule::Seo,
            &["postmeta", "options"],
        ),
    ];
    for (selected, module, required) in candidates {
        if *selected {
            steps.push(Step {
                module: *module,
                required_tables: required.to_vec(),
            });
        }
    }
    steps
}

/// Reject incomplete source schemas before any target module can commit.
fn validate_plan(steps: &[Step], tables: &BTreeSet<String>) -> Result<(), String> {
    if steps.is_empty() {
        return Err(
            "No supported WordPress data found; check WP_DATABASE and WP_TABLE_PREFIX".into(),
        );
    }
    let missing: Vec<_> = steps
        .iter()
        .flat_map(|step| {
            step.required_tables
                .iter()
                .filter(|table| !tables.contains(**table))
                .map(|table| format!("{} requires {table}", step.module.as_str()))
        })
        .collect();
    if missing.is_empty() {
        Ok(())
    } else {
        Err(format!("Incomplete source schema: {}", missing.join("; ")))
    }
}

/// Discover source capabilities without changing source data or the configured target schema.
async fn discover(source: &WordPressSource, confirm: bool) -> Result<BatchReport, Error> {
    let names: Vec<String> = sqlx::query_scalar(
        "SELECT TABLE_NAME FROM information_schema.TABLES WHERE TABLE_SCHEMA=DATABASE() ORDER BY TABLE_NAME"
    ).fetch_all(source.pool()).await?;
    let tables: BTreeSet<String> = names
        .into_iter()
        .filter_map(|name| name.strip_prefix(source.prefix()).map(str::to_owned))
        .collect();
    let post_types = if tables.contains("posts") {
        sqlx::query_as::<_, (String, i64)>(&format!(
            "SELECT post_type,COUNT(*) FROM `{}posts` GROUP BY post_type ORDER BY post_type",
            source.prefix()
        ))
        .fetch_all(source.pool())
        .await?
        .into_iter()
        .collect()
    } else {
        BTreeMap::new()
    };
    // The existing order importer reads legacy posts only. Never silently drop HPOS orders.
    if tables.contains("wc_orders") {
        let count: i64 = sqlx::query_scalar(&format!(
            "SELECT COUNT(*) FROM `{}wc_orders`",
            source.prefix()
        ))
        .fetch_one(source.pool())
        .await?;
        if count > 0 {
            return Err(std::io::Error::other("HPOS contains orders; migrate all cannot verify legacy/HPOS parity. HPOS import is not supported; no modules were run").into());
        }
    }
    let steps = plan(&tables, &post_types);
    validate_plan(&steps, &tables).map_err(std::io::Error::other)?;
    let mut notes = vec![
        "users includes profiles, addresses and customer roles; customers is not run twice".into(),
        "orders includes items, addresses, payments, shipping, refunds, order notes and order coupon history".into(),
        "Inventory is excluded: its confirmed importer is incomplete".into(),
        "Standalone coupons, general comments/reviews, site options and plugin-specific data are not imported by this command".into(),
        "Media importer imports file records/metadata; this command does not promise file copy/checksum verification".into(),
        "Each confirmed module commits separately. On failure earlier commits remain; rerun uses existing source mappings".into(),
        "Preflight validates against current target mappings; a fresh target can fail dependent checks until prerequisites are imported".into(),
        "Products preflight validates metadata/content and mappings without inserting new core rows; in-batch product references are reported as pending".into(),
        "Products includes parent product_meta, body/excerpt, media/category/tag links; specialized pricing and variation-specific metadata are separate coverage".into(),
        "Keep source writes stopped and back up the target before confirmed migration".into(),
    ];
    let supported = [
        "post",
        "page",
        "attachment",
        "product",
        "product_variation",
        "shop_order",
        "shop_order_refund",
    ];
    for (kind, count) in &post_types {
        if !supported.contains(&kind.as_str()) {
            notes.push(format!(
                "Excluded post_type {kind}: {count} rows (including revisions/coupons if present)"
            ));
        }
    }
    let used: BTreeSet<&str> = steps
        .iter()
        .flat_map(|step| step.required_tables.iter().copied())
        .collect();
    let tables_without_importer = tables
        .iter()
        .filter(|table| !used.contains(table.as_str()))
        .cloned()
        .collect();
    Ok(BatchReport {
        confirm,
        source_system: source.identity().into(),
        source_connection: Some(source.location().clone()),
        mapping_policy_version: policy::policies().map_err(std::io::Error::other)?.version,
        mapping_registry_checksum: registry::checksum(),
        field_engine_complete: false,
        mapping_sources: vec![],
        source_tables: tables.into_iter().collect(),
        post_types,
        tables_without_importer,
        plan: steps,
        notes,
        results: vec![],
        failures: BTreeMap::new(),
        pending_prerequisites: BTreeMap::new(),
        validation: BTreeMap::new(),
        not_attempted: vec![],
        complete: false,
    })
}

/// Verify required target tables and clean SQLx history before starting any confirmed module.
async fn validate_target(target: &MySqlPool, steps: &[Step]) -> Result<(), Error> {
    let names: Vec<String> = sqlx::query_scalar(
        "SELECT TABLE_NAME FROM information_schema.TABLES WHERE TABLE_SCHEMA=DATABASE()",
    )
    .fetch_all(target)
    .await?;
    let names: BTreeSet<_> = names.into_iter().collect();
    let mut required: BTreeSet<&str> = ["_sqlx_migrations", "migration_entity_maps"]
        .into_iter()
        .collect();
    for step in steps {
        let tables: &[&str] = match step.module {
            MigrationModule::Users => &[
                "users",
                "user_profiles",
                "user_addresses",
                "roles",
                "user_roles",
                "migration_meta_audits",
            ],
            MigrationModule::Media => &["media_files", "media_metadata"],
            MigrationModule::Taxonomy => &["terms"],
            MigrationModule::Cms => &[
                "posts",
                "contents",
                "term_assignments",
                "terms",
                "media_files",
                "users",
            ],
            MigrationModule::Products => &[
                "products",
                "product_variants",
                "product_meta",
                "contents",
                "product_images",
                "media_files",
            ],
            MigrationModule::Variants => &["products", "product_variants"],
            MigrationModule::Attributes => &[
                "products",
                "product_variants",
                "product_attributes",
                "product_attribute_assignments",
                "product_attribute_value_assignments",
                "product_variant_attribute_values",
                "migration_error_logs",
            ],
            MigrationModule::Orders => &[
                "users",
                "products",
                "product_variants",
                "orders",
                "order_items",
                "order_addresses",
                "order_adjustments",
                "order_coupons",
                "order_notes",
                "payments",
                "shipments",
                "refunds",
                "refund_items",
                "migration_error_logs",
            ],
            MigrationModule::Seo => &[
                "content_seo",
                "migration_meta_audits",
                "migration_error_logs",
            ],
            _ => &[],
        };
        required.extend(tables);
    }
    let missing: Vec<_> = required
        .into_iter()
        .filter(|name| !names.contains(*name))
        .collect();
    if !missing.is_empty() {
        return Err(std::io::Error::other(format!("Target schema is incomplete: {}. Run webshop migrate for this environment first; no modules were run", missing.join(", "))).into());
    }
    let dirty: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM _sqlx_migrations WHERE success=FALSE")
            .fetch_one(target)
            .await?;
    if dirty > 0 {
        return Err(std::io::Error::other(
            "Target has failed SQLx migrations; repair schema before import. No modules were run",
        )
        .into());
    }
    let registry = registry::load().map_err(std::io::Error::other)?;
    let modules: Vec<_> = steps.iter().map(|step| step.module.as_str()).collect();
    registry
        .validate_target(target, &registry.for_modules(&modules))
        .await
        .map_err(std::io::Error::other)?;
    Ok(())
}

/// Run each module with explicit partial-commit reporting; preflight never writes target rows.
async fn run(source: &WordPressSource, target: MySqlPool, report: &mut BatchReport) {
    let orchestrator = MigrationOrchestrator::new(target);
    run_steps(report, |module, confirm| {
        orchestrator.run(source, module, confirm)
    })
    .await;
}

/// Preserve ordered execution and fail-fast confirmation independently of importer implementation.
async fn run_steps<F, Fut>(report: &mut BatchReport, mut import: F)
where
    F: FnMut(MigrationModule, bool) -> Fut,
    Fut: std::future::Future<Output = Result<MigrationReport, String>>,
{
    for (index, step) in report.plan.iter().enumerate() {
        eprintln!(
            "{}: {}",
            if report.confirm {
                "Import"
            } else {
                "Preflight"
            },
            step.module.as_str()
        );
        match import(step.module, report.confirm).await {
            Ok(result) => {
                let partial = result.media.as_ref().is_some_and(|m| !m.complete)
                    || result.terms.as_ref().is_some_and(|t| !t.complete)
                    || result.cms.as_ref().is_some_and(|c| !c.complete)
                    || result.product.as_ref().is_some_and(|p| !p.complete);
                report.validation.insert(
                    step.module.as_str().into(),
                    if partial {
                        ValidationState::Invalid
                    } else {
                        ValidationState::Ready
                    },
                );
                if partial {
                    report.failures.insert(step.module.as_str().into(), "Partial module; independent records continued; inspect the module issues in results (media/terms/cms/product)".into());
                }
                report.results.push(result);
            }
            Err(error) => {
                eprintln!("{} failed: {error}", step.module.as_str());
                let state = policy::validation_state(&error);
                report.validation.insert(step.module.as_str().into(), state);
                if state == ValidationState::PendingPrerequisite {
                    report
                        .pending_prerequisites
                        .insert(step.module.as_str().into(), error);
                } else {
                    report.failures.insert(step.module.as_str().into(), error);
                }
                if report.confirm {
                    report.not_attempted = report.plan[index + 1..]
                        .iter()
                        .map(|s| s.module.as_str().into())
                        .collect();
                    break;
                }
            }
        }
    }
    report.complete = report.failures.is_empty()
        && report.pending_prerequisites.is_empty()
        && report.not_attempted.is_empty();
}

/// Include failed module names and write boundaries even when only stderr is captured.
fn failure_summary(report: &BatchReport) -> String {
    let modules = report
        .failures
        .keys()
        .cloned()
        .collect::<Vec<_>>()
        .join(", ");
    let pending = report
        .pending_prerequisites
        .keys()
        .cloned()
        .collect::<Vec<_>>()
        .join(", ");
    let modules = if modules.is_empty() { "none" } else { &modules };
    let pending = if pending.is_empty() { "none" } else { &pending };
    if report.confirm {
        format!(
            "Batch stopped; failed modules: {modules}; pending prerequisites: {pending}. Successful modules remain committed. Inspect failures, pending_prerequisites and not_attempted before rerunning"
        )
    } else {
        format!(
            "Preflight incomplete; failed modules: {modules}; pending prerequisites: {pending}. No target rows were changed. Missing mappings require prerequisite imports with the same source configuration; preflight itself never creates mappings. Inspect failures, pending_prerequisites and mapping_sources; a missing mapping is not a passed validation"
        )
    }
}

/// Connect once, discover before writes, serialize the complete batch outcome and return failure status.
pub async fn execute(args: AllArgs) -> Result<(), Error> {
    let (source, target) =
        wordpress_migration::connect(args.location, None, None, None, None, None).await?;
    let mut report = discover(&source, args.confirm).await?;
    validate_target(&target, &report.plan).await?;
    inspect_mapping_sources(&target, &mut report).await?;
    // Pin the advisory lock connection; do not return a held lock to the pool.
    let mut lock = target.acquire().await?.detach();
    let acquired: Option<i64> = sqlx::query_scalar("SELECT GET_LOCK('webshop_migrate_all',0)")
        .fetch_one(&mut lock)
        .await?;
    if acquired != Some(1) {
        return Err(std::io::Error::other(
            "Another migrate all batch is running on this MariaDB server",
        )
        .into());
    }
    run(&source, target, &mut report).await;
    println!("{}", serde_json::to_string_pretty(&report)?);
    lock.close().await?;
    if !report.complete {
        return Err(std::io::Error::other(failure_summary(&report)).into());
    }
    println!(
        "{}",
        if report.confirm {
            "Selected supported modules completed. See notes for excluded data."
        } else {
            "Preflight only: no target rows were changed. See notes for coverage limits."
        }
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cli::command::{Cli, CliCommand, MigrateCommand};
    use clap::Parser;

    /// Keep schema migration syntax intact and make data mutation opt-in.
    #[test]
    fn parses_all_safely() {
        for (flags, confirm) in [
            (vec!["webshop", "migrate", "all"], false),
            (
                vec!["webshop", "migrate", "all", "--site", "print", "--confirm"],
                true,
            ),
        ] {
            let cli = Cli::try_parse_from(flags).unwrap();
            assert!(
                matches!(cli.command, Some(CliCommand::Migrate { command: Some(MigrateCommand::All(args)) }) if args.confirm == confirm)
            );
        }
        assert!(
            Cli::try_parse_from(["webshop", "migrate", "all", "--password", "secret"]).is_err()
        );
    }

    /// Order dependencies once and exclude incomplete or duplicate aggregate adapters.
    #[test]
    fn plans_dependencies_without_duplicates() {
        let tables = [
            "users",
            "terms",
            "postmeta",
            "woocommerce_attribute_taxonomies",
        ]
        .into_iter()
        .map(str::to_owned)
        .collect();
        let kinds = [
            "attachment",
            "post",
            "product",
            "product_variation",
            "shop_order",
        ]
        .into_iter()
        .map(|s| (s.into(), 1))
        .collect();
        let names: Vec<_> = plan(&tables, &kinds)
            .iter()
            .map(|s| s.module.as_str())
            .collect();
        assert_eq!(
            names,
            [
                "users",
                "media",
                "taxonomy",
                "cms",
                "products",
                "variants",
                "attributes",
                "orders",
                "seo"
            ]
        );
    }

    /// Reject incomplete schemas rather than silently skipping selected source data.
    #[test]
    fn rejects_missing_tables() {
        let tables = ["users"].into_iter().map(str::to_owned).collect();
        let steps = plan(&tables, &BTreeMap::new());
        assert!(
            validate_plan(&steps, &tables)
                .unwrap_err()
                .contains("usermeta")
        );
        assert!(validate_plan(&[], &BTreeSet::new()).is_err());
    }

    /// A blog without WooCommerce must not require commerce lookup tables.
    #[test]
    fn blog_has_no_commerce_steps() {
        let tables = [
            "users",
            "usermeta",
            "posts",
            "postmeta",
            "terms",
            "term_taxonomy",
            "term_relationships",
            "options",
        ]
        .into_iter()
        .map(str::to_owned)
        .collect();
        let kinds = [("post".into(), 2), ("page".into(), 1)]
            .into_iter()
            .collect();
        let steps = plan(&tables, &kinds);
        validate_plan(&steps, &tables).unwrap();
        assert!(!steps.iter().any(|s| s.module == MigrationModule::Products));
    }
    /// Build a three-stage batch to verify the boundary after a simulated importer failure.
    fn sample_report(confirm: bool) -> BatchReport {
        BatchReport {
            confirm,
            source_system: "test".into(),
            source_connection: None,
            mapping_policy_version: 1,
            mapping_registry_checksum: registry::checksum(),
            field_engine_complete: false,
            mapping_sources: vec![],
            source_tables: vec![],
            post_types: BTreeMap::new(),
            tables_without_importer: vec![],
            plan: [
                MigrationModule::Users,
                MigrationModule::Media,
                MigrationModule::Cms,
            ]
            .into_iter()
            .map(|module| Step {
                module,
                required_tables: vec![],
            })
            .collect(),
            notes: vec![],
            results: vec![],
            failures: BTreeMap::new(),
            pending_prerequisites: BTreeMap::new(),
            validation: BTreeMap::new(),
            not_attempted: vec![],
            complete: false,
        }
    }

    /// A failed confirmed module stops further imports and retains previous reports and run IDs.
    #[tokio::test]
    async fn confirm_stops_after_failure() {
        let mut report = sample_report(true);
        let mut calls = vec![];
        run_steps(&mut report, |module, confirm| {
            assert!(confirm);
            calls.push(module);
            std::future::ready(if module == MigrationModule::Media {
                Err("fixture error".into())
            } else {
                Ok(MigrationReport {
                    module: module.as_str().into(),
                    run_id: "completed-run".into(),
                    inserted: 1,
                    ..Default::default()
                })
            })
        })
        .await;
        assert_eq!(calls, [MigrationModule::Users, MigrationModule::Media]);
        assert_eq!(report.results[0].run_id, "completed-run");
        assert_eq!(report.not_attempted, ["cms"]);
        assert!(!report.complete);
    }

    /// Read-only checks continue collecting independent failures without ever authorizing writes.
    #[tokio::test]
    async fn preflight_checks_all_without_confirming() {
        let mut report = sample_report(false);
        let mut calls = vec![];
        run_steps(&mut report, |module, confirm| {
            assert!(!confirm);
            calls.push(module);
            std::future::ready(Err("prerequisite missing".into()))
        })
        .await;
        assert_eq!(calls.len(), 3);
        assert_eq!(report.failures.len(), 3);
        assert!(report.not_attempted.is_empty());
        assert!(!report.complete);
    }

    /// Mark a batch complete only when every selected importer reports success.
    #[tokio::test]
    async fn complete_requires_all_modules() {
        let mut report = sample_report(true);
        run_steps(&mut report, |module, _| {
            std::future::ready(Ok(MigrationReport {
                module: module.as_str().into(),
                existing: 1,
                ..Default::default()
            }))
        })
        .await;
        assert!(report.complete);
        assert_eq!(report.results.len(), 3);
    }

    /// A media record failure remains visible while independent batch modules continue running.
    #[tokio::test]
    async fn media_partial_keeps_processing_independent_modules() {
        let mut report = sample_report(true);
        let mut calls = Vec::new();
        run_steps(&mut report, |module, _| {
            calls.push(module);
            std::future::ready(Ok(MigrationReport {
                module: module.as_str().into(),
                media: if module == MigrationModule::Media {
                    Some(crate::modules::migration::importer::media::MediaReport {
                        deferred: 1,
                        complete: false,
                        ..Default::default()
                    })
                } else {
                    None
                },
                ..Default::default()
            }))
        })
        .await;
        assert_eq!(calls.len(), 3);
        assert!(report.failures.contains_key("media"));
        assert!(!report.complete);
        assert!(report.not_attempted.is_empty());
    }

    /// A partial terms module must not hide errors or prevent independent modules from running.
    #[tokio::test]
    async fn terms_partial_keeps_processing_independent_modules() {
        let mut report = sample_report(true);
        let mut calls = Vec::new();
        run_steps(&mut report, |module, _| {
            calls.push(module);
            std::future::ready(Ok(MigrationReport {
                module: module.as_str().into(),
                terms: Some(crate::modules::migration::importer::taxonomy::TermsReport {
                    deferred: 1,
                    complete: false,
                    ..Default::default()
                }),
                ..Default::default()
            }))
        })
        .await;
        assert_eq!(calls.len(), 3);
        assert_eq!(report.failures.len(), 3);
        assert!(!report.complete);
        assert!(report.not_attempted.is_empty());
    }

    /// Missing mappings remain incomplete without being mislabeled as invalid source data.
    #[tokio::test]
    async fn pending_prerequisites_never_pass_preflight() {
        let mut report = sample_report(false);
        run_steps(&mut report, |module, _| {
            std::future::ready(if module == MigrationModule::Cms {
                Err(policy::blocked_dependency("users", 1))
            } else {
                Ok(MigrationReport {
                    module: module.as_str().into(),
                    ..Default::default()
                })
            })
        })
        .await;
        assert!(report.failures.is_empty());
        assert!(report.pending_prerequisites.contains_key("cms"));
        assert_eq!(
            report.validation["cms"],
            ValidationState::PendingPrerequisite
        );
        assert!(!report.complete);
        assert!(failure_summary(&report).contains("pending prerequisites: cms"));
    }

    /// Confirm stops at a blocked prerequisite rather than running dependent writes.
    #[tokio::test]
    async fn confirm_stops_at_pending_prerequisite() {
        let mut report = sample_report(true);
        run_steps(&mut report, |_, _| {
            std::future::ready(Err(policy::blocked_dependency("users", 1)))
        })
        .await;
        assert_eq!(report.not_attempted, ["media", "cms"]);
        assert!(!report.complete);
        assert_eq!(report.pending_prerequisites.len(), 1);
    }

    /// Keep missing prerequisites visible as failed checks without claiming a successful dry run.
    #[test]
    fn failure_summary_reports_modules_and_write_boundary() {
        let mut report = sample_report(false);
        report
            .failures
            .insert("cms".into(), "missing users mapping for source ID 1".into());
        let message = failure_summary(&report);
        assert!(message.contains("failed modules: cms"));
        assert!(message.contains("No target rows were changed"));
        assert!(message.contains("preflight itself never creates mappings"));
        report.confirm = true;
        assert!(failure_summary(&report).contains("Successful modules remain committed"));
    }
}
