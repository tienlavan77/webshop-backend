//! Embedded CMS contracts covering every destination column and safe source projections.
//! Contract CMS nhúng trong binary, kiểm tra từng binding và đủ cột trước khi ghi.
use serde::Deserialize;
use std::collections::{BTreeMap, BTreeSet};
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Field {
    target: String,
    source: String,
    transform: String,
    nullable: bool,
    default: String,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Table {
    version: u32,
    table: String,
    on_record_error: String,
    fields: Vec<Field>,
}
pub struct Contract {
    pub language: String,
    pub types: BTreeMap<String, String>,
    pub projection: String,
}
const POSTS: &[(&str, &str, &str, bool, &str)] = &[
    ("id", "generated", "auto_id", false, "generated"),
    (
        "content_type",
        "posts.post_type",
        "content_type",
        false,
        "allowlist",
    ),
    (
        "author_id",
        "posts.post_author",
        "user_reference",
        true,
        "null",
    ),
    (
        "parent_id",
        "posts.post_parent",
        "post_reference",
        true,
        "null",
    ),
    (
        "title",
        "posts.post_title",
        "title",
        false,
        "WordPress <post_type> <ID>",
    ),
    (
        "slug",
        "posts.post_name",
        "slug",
        false,
        "wp-<post_type>-<ID>",
    ),
    (
        "featured_image_id",
        "postmeta._thumbnail_id",
        "media_reference",
        true,
        "null",
    ),
    ("status", "posts.post_status", "status", false, "draft"),
    (
        "visibility",
        "posts.post_password",
        "visibility",
        false,
        "private",
    ),
    (
        "published_at",
        "posts.post_date_gmt",
        "published_at",
        true,
        "null",
    ),
    (
        "created_at",
        "posts.post_date_gmt",
        "created_at",
        false,
        "2000-01-01 00:00:00",
    ),
    (
        "updated_at",
        "posts.post_modified_gmt",
        "updated_at",
        false,
        "created_at",
    ),
    (
        "deleted_at",
        "posts.post_status",
        "deleted_at",
        true,
        "null",
    ),
    (
        "source_system",
        "runtime.source_identity",
        "identity",
        true,
        "required",
    ),
    ("source_id", "posts.ID", "source_id", true, "required"),
];
const CONTENTS: &[(&str, &str, &str, bool, &str)] = &[
    ("id", "generated", "auto_id", false, "generated"),
    ("entity_type", "generated", "post", false, "post"),
    (
        "relation_id",
        "mapping.posts",
        "post_reference",
        false,
        "required",
    ),
    (
        "language_code",
        "runtime.WP_CMS_LANGUAGE",
        "language",
        false,
        "vi",
    ),
    (
        "excerpt",
        "posts.post_excerpt",
        "nullable_text",
        true,
        "null",
    ),
    ("body", "posts.post_content", "nullable_text", true, "null"),
    ("body_format", "generated", "html", false, "html"),
    (
        "content_hash",
        "derived.excerpt_body",
        "hash",
        true,
        "computed",
    ),
    ("word_count", "derived.body", "words", true, "0"),
    (
        "reading_time_seconds",
        "derived.word_count",
        "reading_time",
        true,
        "0",
    ),
    (
        "created_at",
        "posts.post_date_gmt",
        "created_at",
        false,
        "2000-01-01 00:00:00",
    ),
    (
        "updated_at",
        "posts.post_modified_gmt",
        "updated_at",
        false,
        "created_at",
    ),
    ("version", "generated", "version", false, "1"),
    ("is_current", "generated", "is_current", false, "true"),
    (
        "current_marker",
        "generated",
        "generated_column",
        true,
        "database_generated",
    ),
    (
        "created_by",
        "mapping.users",
        "user_reference",
        true,
        "null",
    ),
    ("change_note", "generated", "nullable_text", true, "null"),
];
const TERM_ASSIGNMENTS: &[(&str, &str, &str, bool, &str)] = &[
    ("id", "generated", "auto_id", false, "generated"),
    (
        "term_id",
        "term_relationships.term_taxonomy_id",
        "term_reference",
        false,
        "required",
    ),
    ("entity_type", "generated", "post", false, "post"),
    (
        "entity_id",
        "term_relationships.object_id",
        "post_reference",
        false,
        "required",
    ),
    (
        "sort_order",
        "term_relationships.term_order",
        "sort_order",
        false,
        "0",
    ),
    (
        "source_system",
        "runtime.source_identity",
        "identity",
        true,
        "required",
    ),
    (
        "source_object_id",
        "term_relationships.object_id",
        "source_id",
        true,
        "required",
    ),
    (
        "source_taxonomy_id",
        "term_relationships.term_taxonomy_id",
        "source_id",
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
];

/// Validate complete field contracts and construct only code-owned SQL aliases.
/// Kiểm tra đủ cột/binding, ngôn ngữ và allowlist landing; không nhận SQL tùy ý.
pub fn load(runtime: &BTreeMap<String, String>) -> Result<Contract, String> {
    let registry = super::super::registry::load()?;
    let mut projection = BTreeSet::new();
    for (name, text, expected) in [
        (
            "posts",
            include_str!("../../../../mapping-wp/tables/posts.toml"),
            POSTS,
        ),
        (
            "contents",
            include_str!("../../../../mapping-wp/tables/contents.toml"),
            CONTENTS,
        ),
        (
            "term_assignments",
            include_str!("../../../../mapping-wp/tables/term_assignments.toml"),
            TERM_ASSIGNMENTS,
        ),
    ] {
        let t: Table = toml::from_str(text).map_err(|_| "invalid CMS contract")?;
        let cols: BTreeSet<_> = t.fields.iter().map(|f| f.target.as_str()).collect();
        let schema = registry
            .tables
            .iter()
            .find(|t| t.name == name)
            .ok_or("CMS table unregistered")?;
        if t.version != 1
            || t.table != name
            || t.on_record_error != "report_and_continue"
            || cols.len() != t.fields.len()
            || cols != schema.columns.iter().map(String::as_str).collect()
            || t.fields.len() != expected.len()
            || t.fields.iter().any(|f| {
                !expected.contains(&(
                    f.target.as_str(),
                    f.source.as_str(),
                    f.transform.as_str(),
                    f.nullable,
                    f.default.as_str(),
                ))
            })
        {
            return Err(format!("unsupported CMS field contract: {name}"));
        }
        for f in &t.fields {
            if let Some(column) = f.source.strip_prefix("posts.") {
                if ![
                    "ID",
                    "post_type",
                    "post_author",
                    "post_parent",
                    "post_title",
                    "post_name",
                    "post_status",
                    "post_password",
                    "post_date_gmt",
                    "post_modified_gmt",
                    "post_excerpt",
                    "post_content",
                ]
                .contains(&column)
                {
                    return Err("unregistered CMS projection".into());
                }
                let expr = if column.ends_with("_gmt") {
                    format!("CAST(p.{column} AS CHAR)")
                } else {
                    format!("p.{column}")
                };
                // Date columns and source status have distinct derived destinations; direct aliases serve the source verifier.
                if ["published_at", "deleted_at"].contains(&f.target.as_str()) {
                    continue;
                }
                projection.insert(format!("{expr} AS `{}`", f.target));
            }
        }
    }
    let language = runtime
        .get("WP_CMS_LANGUAGE")
        .cloned()
        .unwrap_or_else(|| "vi".into());
    if language.is_empty()
        || language.len() > 10
        || !language
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
    {
        return Err("invalid WP_CMS_LANGUAGE".into());
    }
    let mut types = BTreeMap::from([
        ("post".into(), "article".into()),
        ("page".into(), "page".into()),
    ]);
    if let Some(raw) = runtime.get("WP_CMS_LANDING_POST_TYPES") {
        for kind in raw.split(',').map(str::trim).filter(|s| !s.is_empty()) {
            if kind.len() > 20
                || !kind
                    .bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-' || b == b'_')
                || [
                    "post",
                    "page",
                    "revision",
                    "attachment",
                    "product",
                    "product_variation",
                    "shop_order",
                    "shop_order_refund",
                    "elementor_library",
                    "nav_menu_item",
                    "wp_template",
                    "wp_template_part",
                ]
                .contains(&kind)
            {
                return Err("invalid/reserved WP_CMS_LANDING_POST_TYPES".into());
            }
            types.insert(kind.into(), "page".into());
        }
    }
    projection.insert("CAST(p.post_date AS CHAR) AS local_created_at".into());
    projection.insert("CAST(p.post_modified AS CHAR) AS local_updated_at".into());
    Ok(Contract {
        language,
        types,
        projection: projection.into_iter().collect::<Vec<_>>().join(","),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    /// Cover schema columns, aliases and reserved custom post types.
    /// Kiểm tra cột, alias và loại post không được khai báo thành landing.
    #[test]
    fn contracts_and_types() {
        let c = load(&BTreeMap::new()).unwrap();
        assert_eq!(c.types.len(), 2);
        assert!(c.projection.contains("p.post_content AS `body`"));
        assert!(
            load(&BTreeMap::from([(
                "WP_CMS_LANDING_POST_TYPES".into(),
                "product".into()
            )]))
            .is_err()
        );
        assert!(
            load(&BTreeMap::from([(
                "WP_CMS_LANDING_POST_TYPES".into(),
                "e-landing-page".into()
            )]))
            .unwrap()
            .types
            .contains_key("e-landing-page")
        );
    }
}
