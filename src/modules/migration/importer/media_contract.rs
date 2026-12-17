//! Embedded, typed field contracts for media extraction and schema coverage.
//! Only compiled transformers may run; configuration cannot inject SQL identifiers or code.

use super::common;
use serde::Deserialize;
use sqlx::{Row, mysql::MySqlRow};
use std::collections::{BTreeMap, BTreeSet};

/// A media target column and its registered source/transform rule.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Field {
    pub target: String,
    pub nullable: bool,
    pub default: String,
    pub source: String,
    pub transform: String,
}

/// Versioned field coverage, embedded alongside the executable.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Contract {
    pub version: u32,
    pub table: String,
    pub namespace: String,
    pub on_record_error: String,
    pub fields: Vec<Field>,
}

impl Contract {
    /// Resolve a registered target field or reject incomplete mapping before importing rows.
    pub fn field(&self, target: &str) -> Result<&Field, String> {
        self.fields
            .iter()
            .find(|f| f.target == target)
            .ok_or_else(|| format!("media contract missing {}.{target}", self.table))
    }

    /// Decode a direct posts column selected using its destination alias.
    pub fn text(&self, row: &MySqlRow, target: &str) -> Result<String, String> {
        self.field(target)?;
        Ok(row
            .try_get::<Option<String>, _>(target)
            .map_err(common::db_error)?
            .unwrap_or_default())
    }

    /// Extract a postmeta scalar through the column's declared source key.
    pub fn meta<'a>(
        &self,
        meta: &'a BTreeMap<String, String>,
        target: &str,
    ) -> Result<Option<&'a str>, String> {
        let key = self
            .field(target)?
            .source
            .strip_prefix("postmeta.")
            .ok_or("not a scalar postmeta field")?;
        Ok(meta.get(key).map(String::as_str))
    }

    /// Generate a bounded direct projection with target aliases from allowlisted source columns.
    pub fn projection(&self) -> Result<String, String> {
        let allowed = [
            "ID",
            "guid",
            "post_title",
            "post_mime_type",
            "post_status",
            "post_author",
            "post_date_gmt",
            "post_modified_gmt",
        ];
        let mut projection = Vec::new();
        for field in &self.fields {
            if let Some(column) = field.source.strip_prefix("posts.") {
                if !allowed.contains(&column) {
                    return Err("unregistered media source column".into());
                }
                projection.push(format!("CAST(`{column}` AS CHAR) AS `{}`", field.target));
            }
        }
        projection.extend([
            "CAST(post_date AS CHAR) AS source_local_date".into(),
            "CAST(post_modified AS CHAR) AS source_local_modified".into(),
        ]);
        Ok(projection.join(","))
    }
}

/// Load exact reviewed transformer bindings and compare coverage with the Webshop table inventory.
pub fn load() -> Result<(Contract, Contract), String> {
    let mut result = Vec::new();
    for raw in [
        include_str!("../../../../mapping-wp/tables/media_files.toml"),
        include_str!("../../../../mapping-wp/tables/media_metadata.toml"),
    ] {
        let contract: Contract =
            toml::from_str(raw).map_err(|_| "invalid embedded media contract")?;
        let registry = super::super::registry::load()?;
        let expected = registry
            .tables
            .iter()
            .find(|t| t.name == contract.table)
            .ok_or("unregistered media table")?;
        let columns: BTreeSet<_> = contract.fields.iter().map(|f| f.target.as_str()).collect();
        if contract.version != 1
            || contract.on_record_error != "report_and_continue"
            || columns.len() != contract.fields.len()
            || columns != expected.columns.iter().map(String::as_str).collect()
        {
            return Err("invalid media contract coverage or error policy".into());
        }
        // Each source/transform pair must have a reviewed compiled implementation.
        let supported: &[(&str, &str, &str, &str)] = &[
            ("media_files", "id", "generated", "auto_id"),
            (
                "media_files",
                "file_name",
                "postmeta._wp_attached_file",
                "filename",
            ),
            ("media_files", "source_url", "posts.guid", "url"),
            (
                "media_files",
                "mime_type",
                "posts.post_mime_type",
                "optional_150",
            ),
            ("media_files", "title", "posts.post_title", "optional_255"),
            (
                "media_files",
                "alt",
                "postmeta._wp_attachment_image_alt",
                "optional_text",
            ),
            ("media_files", "status", "posts.post_status", "status"),
            (
                "media_files",
                "uploaded_by",
                "posts.post_author",
                "user_reference",
            ),
            (
                "media_files",
                "created_at",
                "posts.post_date_gmt",
                "created_utc",
            ),
            (
                "media_files",
                "updated_at",
                "posts.post_modified_gmt",
                "modified_utc",
            ),
            (
                "media_files",
                "deleted_at",
                "posts.post_status",
                "deleted_utc",
            ),
            (
                "media_files",
                "source_system",
                "runtime.source_identity",
                "identity",
            ),
            ("media_files", "source_id", "posts.ID", "source_id"),
            ("media_metadata", "id", "generated", "auto_id"),
            (
                "media_metadata",
                "media_file_id",
                "mapping.attachments",
                "media_reference",
            ),
            (
                "media_metadata",
                "original_name",
                "postmeta._wp_attachment_metadata.original_image",
                "original_name",
            ),
            (
                "media_metadata",
                "storage_disk",
                "runtime.WP_MEDIA_MODE",
                "storage_disk",
            ),
            (
                "media_metadata",
                "storage_path",
                "postmeta._wp_attached_file",
                "safe_path",
            ),
            (
                "media_metadata",
                "file_extension",
                "postmeta._wp_attached_file",
                "extension",
            ),
            (
                "media_metadata",
                "file_size",
                "postmeta._wp_attachment_metadata.filesize",
                "optional_u64",
            ),
            (
                "media_metadata",
                "width",
                "postmeta._wp_attachment_metadata.width",
                "optional_u32",
            ),
            (
                "media_metadata",
                "height",
                "postmeta._wp_attachment_metadata.height",
                "optional_u32",
            ),
            ("media_metadata", "checksum_sha256", "file.bytes", "sha256"),
            (
                "media_metadata",
                "created_at",
                "media_files.created_at",
                "created_utc",
            ),
            (
                "media_metadata",
                "updated_at",
                "media_files.updated_at",
                "modified_utc",
            ),
        ];
        for f in &contract.fields {
            if f.default.is_empty() || (f.default == "null" && !f.nullable) {
                return Err("invalid media default/nullability policy".into());
            }
            if !supported.contains(&(
                contract.table.as_str(),
                f.target.as_str(),
                f.source.as_str(),
                f.transform.as_str(),
            )) {
                return Err("unregistered media field transformer/source binding".into());
            }
        }
        result.push(contract);
    }
    let metadata = result.pop().ok_or("metadata contract missing")?;
    let files = result.pop().ok_or("file contract missing")?;
    if files.table != "media_files"
        || files.namespace != "attachments"
        || metadata.table != "media_metadata"
        || metadata.namespace != "attachment_metadata"
    {
        return Err("invalid media identity namespace".into());
    }
    Ok((files, metadata))
}
