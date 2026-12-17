//! Embedded terms field contracts, source aliases and taxonomy conversion rules.
//! Contracts are release-bound and reject unregistered SQL identifiers or transformers.
use serde::Deserialize;
use std::collections::{BTreeMap, BTreeSet};

/// One reviewed target field and its source/default policy.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Field {
    pub target: String,
    pub source: String,
    pub transform: String,
    pub nullable: bool,
    pub default: String,
}

/// Typed terms contract covering every current Webshop column.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Contract {
    pub version: u32,
    pub table: String,
    pub namespace: String,
    pub on_record_error: String,
    pub taxonomies: BTreeMap<String, String>,
    pub fields: Vec<Field>,
}

impl Contract {
    /// Resolve taxonomy via the contract whitelist, excluding all other plugin taxonomies.
    pub fn term_type(&self, taxonomy: &str) -> Option<&str> {
        self.taxonomies.get(taxonomy).map(String::as_str)
    }
    /// Project direct WordPress fields with destination aliases; identity and description stay separate.
    pub fn projection(&self) -> Result<String, String> {
        let mut fields = Vec::new();
        for f in &self.fields {
            let expression = match f.source.as_str() {
                "terms.name" => Some("t.name"),
                "terms.slug" => Some("t.slug"),
                "term_taxonomy.term_id" => Some("tt.term_id"),
                "term_taxonomy.taxonomy" if f.target == "source_taxonomy" => Some("tt.taxonomy"),
                "term_taxonomy.parent" => Some("tt.parent"),
                _ => None,
            };
            if let Some(expression) = expression {
                fields.push(format!("{expression} AS `{}`", f.target));
            }
        }
        fields.extend([
            "tt.term_taxonomy_id AS taxonomy_id".into(),
            "tt.description AS description".into(),
            "t.term_id AS source_present".into(),
        ]);
        Ok(fields.join(","))
    }
}

/// Validate exact compiled field bindings and inventory coverage before reading source rows.
pub fn load() -> Result<Contract, String> {
    let c: Contract = toml::from_str(include_str!("../../../../mapping-wp/tables/terms.toml"))
        .map_err(|_| "invalid terms mapping contract")?;
    let expected: &[(&str, &str, &str, bool, &str)] = &[
        ("id", "generated", "auto_id", false, "generated"),
        (
            "term_type",
            "term_taxonomy.taxonomy",
            "taxonomy",
            false,
            "exclude_unsupported",
        ),
        (
            "name",
            "terms.name",
            "name",
            false,
            "WordPress term <taxonomy_id>",
        ),
        ("slug", "terms.slug", "slug", false, "wp-term-<taxonomy_id>"),
        (
            "parent_id",
            "term_taxonomy.parent",
            "parent_reference",
            true,
            "null",
        ),
        (
            "featured_image_id",
            "termmeta.thumbnail_id",
            "media_reference",
            true,
            "null",
        ),
        ("status", "generated", "active", false, "active"),
        (
            "source_system",
            "runtime.source_identity",
            "identity",
            false,
            "required",
        ),
        (
            "source_id",
            "term_taxonomy.term_id",
            "source_id",
            true,
            "required",
        ),
        (
            "source_taxonomy",
            "term_taxonomy.taxonomy",
            "source_taxonomy",
            true,
            "required",
        ),
        (
            "created_at",
            "generated",
            "timestamp",
            false,
            "database_default",
        ),
        (
            "updated_at",
            "generated",
            "timestamp",
            false,
            "preserve_existing",
        ),
    ];
    let registry = super::super::registry::load()?;
    let table = registry
        .tables
        .iter()
        .find(|t| t.name == "terms")
        .ok_or("terms schema not registered")?;
    let columns: BTreeSet<_> = c.fields.iter().map(|f| f.target.as_str()).collect();
    let types = BTreeMap::from([
        ("category".into(), "category".into()),
        ("post_tag".into(), "tag".into()),
        ("product_cat".into(), "product_category".into()),
        ("product_tag".into(), "product_tag".into()),
    ]);
    if c.version != 1
        || c.table != "terms"
        || c.namespace != "term_taxonomy"
        || c.on_record_error != "report_and_continue"
        || c.taxonomies != types
        || columns.len() != c.fields.len()
        || columns != table.columns.iter().map(String::as_str).collect()
        || c.fields.iter().any(|f| {
            !expected.contains(&(
                f.target.as_str(),
                f.source.as_str(),
                f.transform.as_str(),
                f.nullable,
                f.default.as_str(),
            ))
        })
    {
        return Err("unsupported terms mapping contract or column coverage".into());
    }
    Ok(c)
}

#[cfg(test)]
mod tests {
    use super::*;
    /// The embedded contract must cover all twelve columns and project only reviewed aliases.
    #[test]
    fn complete_terms_contract() {
        let contract = load().unwrap();
        assert_eq!(contract.fields.len(), 12);
        assert_eq!(contract.term_type("product_cat"), Some("product_category"));
        assert_eq!(contract.term_type("pa_size"), None);
        let projection = contract.projection().unwrap();
        assert!(projection.contains("tt.term_id AS `source_id`"));
        assert!(projection.contains("tt.term_taxonomy_id AS taxonomy_id"));
    }
}
