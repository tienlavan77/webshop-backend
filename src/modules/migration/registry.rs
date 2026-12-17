//! Embedded mapping inventory for every Webshop table, with schema coverage and adapter boundaries.
//! Existing Rust importers remain the registered transformers; field-engine coverage is reported honestly.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use sqlx::MySqlPool;

const MANIFEST: &str = include_str!("../../../mapping-wp/manifest.toml");

/// Distinguish imported records from data owned by Webshop or unsupported adapters.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum TableMode {
    Import,
    Seed,
    Runtime,
    Generated,
    Unsupported,
}

/// Table-level contract and complete column inventory; not a generic executable field mapping.
#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct TableContract {
    pub name: String,
    pub mode: TableMode,
    pub modules: Vec<String>,
    pub sources: Vec<String>,
    pub identity_namespace: String,
    pub columns: Vec<String>,
    pub rule: String,
}

/// Versioned release registry; no policy or SQL can be injected from a working-directory file.
#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct MappingRegistry {
    pub version: u32,
    pub schema_version: u64,
    pub field_engine_complete: bool,
    pub tables: Vec<TableContract>,
}

/// Parse the embedded inventory and refuse malformed identifiers or unregistered adapters.
pub fn load() -> Result<MappingRegistry, String> {
    let registry: MappingRegistry =
        toml::from_str(MANIFEST).map_err(|_| "invalid embedded mapping registry".to_string())?;
    if registry.version != 1 || registry.field_engine_complete {
        return Err("unsupported mapping registry version or field engine".into());
    }
    let mut names = BTreeSet::new();
    for table in &registry.tables {
        let mut columns = BTreeSet::new();
        if !identifier(&table.name)
            || !names.insert(&table.name)
            || table.columns.is_empty()
            || table
                .columns
                .iter()
                .any(|column| !identifier(column) || !columns.insert(column))
            || table.modules.iter().any(|module| {
                !matches!(
                    module.as_str(),
                    "users"
                        | "media"
                        | "taxonomy"
                        | "cms"
                        | "products"
                        | "variants"
                        | "attributes"
                        | "orders"
                        | "seo"
                )
            })
            || (table.mode == TableMode::Import && table.modules.is_empty())
        {
            return Err(format!("invalid mapping contract for {}", table.name));
        }
    }
    Ok(registry)
}

/// Restrict schema names to registry-owned plain identifiers.
fn identifier(value: &str) -> bool {
    !value.is_empty()
        && value
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
}

/// Expose the exact embedded mapping revision in reports without changing legacy source fingerprints.
pub fn checksum() -> String {
    format!(
        "{:x}",
        Sha256::digest(
            [
                MANIFEST.as_bytes(),
                include_bytes!("../../../mapping-wp/policies.toml"),
                include_bytes!("../../../mapping-wp/tables/media_files.toml"),
                include_bytes!("../../../mapping-wp/tables/media_metadata.toml"),
                include_bytes!("../../../mapping-wp/tables/terms.toml"),
                include_bytes!("../../../mapping-wp/tables/posts.toml"),
                include_bytes!("../../../mapping-wp/tables/contents.toml"),
                include_bytes!("../../../mapping-wp/tables/term_assignments.toml"),
                include_bytes!("../../../mapping-wp/tables/products.toml"),
                include_bytes!("../../../mapping-wp/tables/product_variants.toml"),
                include_bytes!("../../../mapping-wp/tables/product_meta.toml"),
                include_bytes!("../../../mapping-wp/tables/contents.toml"),
                include_bytes!("../../../mapping-wp/tables/product_images.toml")
            ]
            .concat()
        )
    )
}

impl MappingRegistry {
    /// Select schemas used by registered adapters, including shared table ownership.
    pub fn for_modules(&self, modules: &[&str]) -> Vec<&TableContract> {
        self.tables
            .iter()
            .filter(|table| {
                table
                    .modules
                    .iter()
                    .any(|module| modules.contains(&module.as_str()))
            })
            .collect()
    }

    /// Detect missing and uncontracted columns before any importer can commit.
    pub fn validate_columns(
        &self,
        tables: &[&TableContract],
        actual: &BTreeMap<String, BTreeSet<String>>,
    ) -> Result<(), String> {
        let mut errors = Vec::new();
        for table in tables {
            let expected: BTreeSet<_> = table.columns.iter().cloned().collect();
            let present = actual.get(&table.name).cloned().unwrap_or_default();
            for column in expected.difference(&present) {
                errors.push(format!("{}.{} missing", table.name, column));
            }
            for column in present.difference(&expected) {
                // The staged attribute cutover keeps these legacy storage columns
                // until the cleanup migration. They are compatibility-only and
                // are never part of the new mapping/import contract.
                let staged_legacy = table.name == "product_attributes"
                    && matches!(column.as_str(), "code" | "sort_by");
                if !staged_legacy {
                    errors.push(format!("{}.{} has no mapping contract", table.name, column));
                }
            }
        }
        if errors.is_empty() {
            Ok(())
        } else {
            Err(format!("[schema_mismatch] {}", errors.join("; ")))
        }
    }

    /// Read information_schema only; schema verification never alters tables or SQLx history.
    pub async fn validate_target(
        &self,
        target: &MySqlPool,
        tables: &[&TableContract],
    ) -> Result<(), String> {
        let rows: Vec<(String, String)> = sqlx::query_as("SELECT TABLE_NAME,COLUMN_NAME FROM information_schema.COLUMNS WHERE TABLE_SCHEMA=DATABASE()")
            .fetch_all(target).await.map_err(super::importer::common::db_error)?;
        let mut actual: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
        for (table, column) in rows {
            actual.entry(table).or_default().insert(column);
        }
        self.validate_columns(tables, &actual)
    }
}

#[cfg(test)]
mod tests {
    /// Accept legacy code and sort_by columns while the unified attribute cutover is staged.
    #[test]
    fn allows_staged_attribute_compatibility_columns() {
        let registry = load().unwrap();
        let attribute = registry
            .tables
            .iter()
            .find(|table| table.name == "product_attributes")
            .unwrap();
        let actual = BTreeMap::from([(
            "product_attributes".to_string(),
            attribute
                .columns
                .iter()
                .cloned()
                .chain(["code".into(), "sort_by".into()])
                .collect(),
        )]);
        assert!(registry.validate_columns(&[attribute], &actual).is_ok());
    }

    use super::*;

    /// Include all application tables while keeping SQLx history outside import ownership.
    #[test]
    fn inventory_covers_every_application_table() {
        let registry = load().unwrap();
        assert_eq!(registry.tables.len(), 43);
        assert_eq!(
            registry
                .tables
                .iter()
                .map(|table| table.columns.len())
                .sum::<usize>(),
            478
        );
        for table in ["product_brands", "comments", "comment_metadata", "settings"] {
            assert_eq!(
                registry
                    .tables
                    .iter()
                    .find(|t| t.name == table)
                    .unwrap()
                    .mode,
                TableMode::Unsupported
            );
        }
        assert!(
            !registry
                .tables
                .iter()
                .any(|table| table.name == "_sqlx_migrations")
        );
        assert!(!registry.field_engine_complete);
        assert_eq!(checksum().len(), 64);
    }

    /// A new column or incomplete destination cannot silently bypass the mapping inventory.
    #[test]
    fn schema_drift_fails_closed() {
        let registry = load().unwrap();
        let user = registry
            .tables
            .iter()
            .find(|table| table.name == "users")
            .unwrap();
        let mut actual = BTreeMap::from([(
            "users".into(),
            user.columns.iter().cloned().collect::<BTreeSet<_>>(),
        )]);
        registry.validate_columns(&[user], &actual).unwrap();
        actual.get_mut("users").unwrap().remove("email");
        assert!(
            registry
                .validate_columns(&[user], &actual)
                .unwrap_err()
                .contains("users.email missing")
        );
        actual.get_mut("users").unwrap().insert("unplanned".into());
        assert!(
            registry
                .validate_columns(&[user], &actual)
                .unwrap_err()
                .contains("users.unplanned has no mapping contract")
        );
    }
}
