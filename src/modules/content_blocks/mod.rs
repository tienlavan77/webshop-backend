//! Content block contract and registry for article, page, and landing-page documents.
//! Hợp đồng và registry block cho document article, page và landing page.

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::collections::BTreeSet;

/// Stable document envelope shared by backend, frontend, and future agent tooling.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Document {
    /// Immutable document contract version.
    pub schema_version: u16,
    /// Ordered top-level blocks.
    pub blocks: Vec<Block>,
}

/// One block node in the content document tree.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Block {
    /// Stable editor identity; cloning a block must generate a new value.
    pub id: String,
    /// Registered block type such as paragraph or section.
    #[serde(rename = "type")]
    pub block_type: String,
    /// Version of this block type's props contract.
    pub version: u16,
    /// Type-specific properties.
    #[serde(default)]
    pub props: Map<String, Value>,
    /// Nested children for container blocks only.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub children: Option<Vec<Block>>,
}

/// Content type determines template slots and the allowed block registry subset.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ContentType {
    /// Long-form editorial content.
    Article,
    /// General static page.
    Page,
    /// Campaign or conversion page.
    LandingPage,
    /// Product description and merchandising content.
    Product,
}

impl ContentType {
    /// Parse the stable content type allowlist, retaining legacy post compatibility.
    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "article" | "post" => Some(Self::Article),
            "page" => Some(Self::Page),
            "landing_page" => Some(Self::LandingPage),
            "product" => Some(Self::Product),
            _ => None,
        }
    }

    /// Return the canonical wire value used by new documents.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Article => "article",
            Self::Page => "page",
            Self::LandingPage => "landing_page",
            Self::Product => "product",
        }
    }
}

/// Registry metadata exposed to UI and agent contract consumers.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct BlockSpec {
    /// Registered block type.
    #[serde(rename = "type")]
    pub block_type: String,
    /// Current props contract version.
    pub version: u16,
    /// UI grouping.
    pub category: String,
    /// Human-readable label.
    pub label: String,
    /// Content types where this block is allowed.
    pub allowed_for: Vec<String>,
    /// Whether nested children are accepted.
    pub supports_children: bool,
    /// Default props for newly inserted blocks.
    pub defaults: Map<String, Value>,
    /// Declarative field contract consumed by UI/agent.
    pub props_schema: Value,
    /// Permission keys required beyond content editing.
    pub permissions: Vec<String>,
    /// Template regions where this block may be inserted.
    pub template_slots: Vec<String>,
    /// Design tokens and responsive controls exposed to the editor.
    pub design_tokens: Vec<String>,
    /// Fields editable by UI and agent operations.
    pub editable_fields: Vec<String>,
    /// Fields required before publish.
    pub required_fields: Vec<String>,
    /// Guidance shown to agent clients.
    pub agent_instructions: Value,
    /// Unknown block policy for forward-compatible documents.
    pub unknown_policy: String,
}

/// Document validation output keeps unknown data visible without silently deleting it.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ValidationReport {
    /// Blocking errors that prevent saving or publishing.
    pub errors: Vec<ValidationIssue>,
    /// Non-blocking warnings, including unknown legacy blocks.
    pub warnings: Vec<ValidationIssue>,
}

/// One path-addressed validation result.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ValidationIssue {
    /// Stable machine-readable code.
    pub code: String,
    /// JSON path into the document.
    pub path: String,
    /// Human-readable explanation.
    pub message: String,
}

/// Atomic content operation accepted by UI and agent clients after version checks.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(tag = "op", deny_unknown_fields)]
pub enum Operation {
    /// Insert a new block after an existing block ID, or at the root when anchor is absent.
    Insert { block: Block, after: Option<String> },
    /// Replace only allow-listed properties on one block.
    ReplaceProps {
        block_id: String,
        props: Map<String, Value>,
    },
    /// Move a block under a container or to the root.
    Move {
        block_id: String,
        parent_id: Option<String>,
        index: usize,
    },
    /// Remove one block from the document.
    Delete { block_id: String },
    /// Duplicate one block with a caller-supplied fresh ID.
    Duplicate {
        block_id: String,
        new_id: String,
        after: Option<String>,
    },
}

/// Versioned operation plan shared by UI review and future MCP tools.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct OperationPlan {
    /// Document version observed by the author.
    pub expected_version: u64,
    /// Ordered operations applied atomically after validation.
    pub operations: Vec<Operation>,
}

/// Return the B1 registry used by backend, frontend fixtures, and agent tooling.
pub fn registry() -> Vec<BlockSpec> {
    let mut specs = vec![
        spec(
            "paragraph",
            "content",
            "Paragraph",
            &["article", "page", "landing_page", "product"],
            false,
            &[("text", "string")],
            &[],
            &[],
        ),
        spec(
            "heading",
            "content",
            "Heading",
            &["article", "page", "landing_page", "product"],
            false,
            &[("text", "string"), ("level", "integer")],
            &[],
            &[],
        ),
        spec(
            "image",
            "content",
            "Image",
            &["article", "page", "landing_page", "product"],
            false,
            &[("media_id", "string"), ("alt", "string")],
            &[],
            &["media.view"],
        ),
        spec(
            "button",
            "content",
            "Button",
            &["article", "page", "landing_page", "product"],
            false,
            &[("label", "string"), ("href", "string")],
            &[],
            &[],
        ),
        spec(
            "section",
            "layout",
            "Section",
            &["article", "page", "landing_page", "product"],
            true,
            &[],
            &[],
            &[],
        ),
        spec(
            "columns",
            "layout",
            "Columns",
            &["article", "page", "landing_page", "product"],
            true,
            &[("count", "integer")],
            &[],
            &[],
        ),
        spec(
            "column",
            "layout",
            "Column",
            &["article", "page", "landing_page", "product"],
            true,
            &[],
            &[],
            &[],
        ),
        spec(
            "product_grid",
            "business",
            "Product grid",
            &["article", "page", "landing_page", "product"],
            false,
            &[("mode", "string"), ("limit", "integer")],
            &[],
            &["products.view"],
        ),
        spec(
            "post_grid",
            "business",
            "Post grid",
            &["article", "page", "landing_page", "product"],
            false,
            &[("mode", "string"), ("limit", "integer")],
            &[],
            &["cms.articles.manage"],
        ),
        spec(
            "cta",
            "business",
            "Call to action",
            &["article", "page", "landing_page", "product"],
            false,
            &[("label", "string"), ("href", "string")],
            &[],
            &[],
        ),
    ];
    if let Some(heading) = specs.iter_mut().find(|spec| spec.block_type == "heading") {
        let properties = heading
            .props_schema
            .get_mut("properties")
            .and_then(Value::as_object_mut)
            .expect("heading props schema has properties");
        properties
            .get_mut("level")
            .and_then(Value::as_object_mut)
            .expect("heading level schema is an object")
            .extend([
                ("minimum".into(), Value::from(1)),
                ("maximum".into(), Value::from(6)),
            ]);
    }
    if let Some(image) = specs.iter_mut().find(|spec| spec.block_type == "image") {
        let properties = image
            .props_schema
            .get_mut("properties")
            .and_then(Value::as_object_mut)
            .expect("image props schema has properties");
        properties.insert("media_slug".into(), serde_json::json!({"type": "string"}));
        image.editable_fields.push("media_slug".into());
    }
    specs
}

/// Validate a document against the stable B1 envelope and registry.
pub fn validate(document: &Document, content_type: ContentType) -> ValidationReport {
    let specs = registry();
    let mut report = ValidationReport {
        errors: Vec::new(),
        warnings: Vec::new(),
    };
    if document.schema_version != 1 {
        issue(
            &mut report.errors,
            "unsupported_schema",
            "$.schema_version",
            "Unsupported document schema version",
        );
    }
    if document.blocks.len() > 100 {
        issue(
            &mut report.errors,
            "too_many_blocks",
            "$.blocks",
            "Document exceeds the 100-block limit",
        );
    }
    let mut ids = BTreeSet::new();
    for (index, block) in document.blocks.iter().enumerate() {
        validate_block(
            block,
            &format!("$.blocks[{index}]"),
            content_type,
            1,
            &specs,
            &mut ids,
            &mut report,
        );
    }
    report
}

/// Render the supported static blocks into safe HTML for preview and publication.
/// Render các block tĩnh được hỗ trợ thành HTML an toàn cho preview và publish.
pub fn render(document: &Document, content_type: ContentType) -> Result<String, String> {
    let report = validate(document, content_type);
    if let Some(issue) = report.errors.first() {
        return Err(format!("{}: {}", issue.code, issue.message));
    }
    fn text(props: &Map<String, Value>, key: &str) -> String {
        props
            .get(key)
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned()
    }
    fn esc(value: &str) -> String {
        value
            .replace('&', "&amp;")
            .replace('"', "&quot;")
            .replace('<', "&lt;")
            .replace('>', "&gt;")
    }
    fn nodes(blocks: &[Block]) -> String {
        blocks
            .iter()
            .map(|block| {
                let children = block.children.as_deref().map(nodes).unwrap_or_default();
                match block.block_type.as_str() {
                    "paragraph" => format!("<p>{}</p>", esc(&text(&block.props, "text"))),
                    "heading" => {
                        let level = block
                            .props
                            .get("level")
                            .and_then(Value::as_u64)
                            .unwrap_or(2)
                            .clamp(1, 6);
                        format!("<h{level}>{}</h{level}>", esc(&text(&block.props, "text")))
                    }
                    "image" => {
                        let media_id = text(&block.props, "media_id");
                        let media_slug = text(&block.props, "media_slug");
                        let src = if media_slug.is_empty() {
                            format!("/api/media/{media_id}/file")
                        } else {
                            format!("/media/{media_slug}")
                        };
                        format!(
                            "<figure><img src=\"{}\" data-media-id=\"{}\" alt=\"{}\" loading=\"lazy\"></figure>",
                            esc(&src),
                            esc(&media_id),
                            esc(&text(&block.props, "alt"))
                        )
                    }
                    "button" | "cta" => format!(
                        "<a href=\"{}\">{}</a>",
                        esc(&text(&block.props, "href")),
                        esc(&text(&block.props, "label"))
                    ),
                    "section" | "column" | "columns" => format!("<section>{children}</section>"),
                    "divider" => "<hr>".to_owned(),
                    _ => children,
                }
            })
            .collect()
    }
    Ok(nodes(&document.blocks))
}

/// Build a block specification with an object-shaped props schema and defaults.
fn spec(
    block_type: &str,
    category: &str,
    label: &str,
    allowed_for: &[&str],
    supports_children: bool,
    fields: &[(&str, &str)],
    defaults: &[(&str, Value)],
    permissions: &[&str],
) -> BlockSpec {
    let mut properties = Map::new();
    let mut default_values = Map::new();
    let mut required = Vec::new();
    for (name, kind) in fields {
        properties.insert((*name).to_owned(), serde_json::json!({"type": kind}));
        required.push(Value::String((*name).to_owned()));
    }
    for (name, value) in defaults {
        default_values.insert((*name).to_owned(), value.clone());
    }
    BlockSpec {
        block_type: block_type.to_owned(),
        version: 1,
        category: category.to_owned(),
        label: label.to_owned(),
        allowed_for: allowed_for
            .iter()
            .map(|value| (*value).to_owned())
            .collect(),
        supports_children,
        defaults: default_values,
        props_schema: serde_json::json!({
            "type": "object",
            "properties": properties,
            "required": required,
            "additionalProperties": false
        }),
        permissions: permissions
            .iter()
            .map(|value| (*value).to_owned())
            .collect(),
        template_slots: vec!["content".into()],
        design_tokens: vec!["color".into(), "spacing".into(), "typography".into()],
        editable_fields: fields.iter().map(|(name, _)| (*name).to_owned()).collect(),
        required_fields: fields.iter().map(|(name, _)| (*name).to_owned()).collect(),
        agent_instructions: serde_json::json!({"purpose": label, "avoid": ["raw_script", "arbitrary_css"]}),
        unknown_policy: "preserve_warning".into(),
    }
}

/// Validate one block recursively while preserving unknown legacy nodes as warnings.
fn validate_block(
    block: &Block,
    path: &str,
    content_type: ContentType,
    depth: usize,
    specs: &[BlockSpec],
    ids: &mut BTreeSet<String>,
    report: &mut ValidationReport,
) {
    if depth > 6 {
        issue(
            &mut report.errors,
            "max_depth",
            path,
            "Block nesting exceeds the depth limit",
        );
        return;
    }
    if block.id.trim().is_empty() {
        issue(
            &mut report.errors,
            "missing_block_id",
            path,
            "Block id is required",
        );
    } else if !ids.insert(block.id.clone()) {
        issue(
            &mut report.errors,
            "duplicate_block_id",
            path,
            "Block id must be unique",
        );
    }
    let Some(spec) = specs
        .iter()
        .find(|candidate| candidate.block_type == block.block_type)
    else {
        issue(
            &mut report.warnings,
            "unknown_block",
            path,
            "Unknown block is preserved as legacy data",
        );
        return;
    };
    if block.version != spec.version {
        issue(
            &mut report.errors,
            "unsupported_block_version",
            path,
            "Block version is not supported",
        );
    }
    validate_props(&block.props, spec, path, report);
    if !spec
        .allowed_for
        .iter()
        .any(|kind| kind == content_type.as_str())
    {
        issue(
            &mut report.errors,
            "block_not_allowed",
            path,
            "Block is not allowed for this content type",
        );
    }
    if block.children.is_some() && !spec.supports_children {
        issue(
            &mut report.errors,
            "children_not_allowed",
            path,
            "Block does not support children",
        );
    }
    if let Some(children) = &block.children {
        for (index, child) in children.iter().enumerate() {
            validate_block(
                child,
                &format!("{path}.children[{index}]"),
                content_type,
                depth + 1,
                specs,
                ids,
                report,
            );
        }
    }
}

/// Validate required fields, primitive types, and safe reference/link shapes from the registry schema.
fn validate_props(
    props: &Map<String, Value>,
    spec: &BlockSpec,
    path: &str,
    report: &mut ValidationReport,
) {
    let Some(schema) = spec.props_schema.as_object() else {
        return;
    };
    let Some(properties) = schema.get("properties").and_then(Value::as_object) else {
        return;
    };
    if schema.get("additionalProperties") == Some(&Value::Bool(false)) {
        for key in props.keys() {
            if !properties.contains_key(key) {
                issue(
                    &mut report.errors,
                    "unknown_prop",
                    &format!("{path}.props.{key}"),
                    "Property is not allowed",
                );
            }
        }
    }
    for required in schema
        .get("required")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        if let Some(key) = required.as_str() {
            if !props.contains_key(key) {
                issue(
                    &mut report.errors,
                    "missing_prop",
                    &format!("{path}.props.{key}"),
                    "Required property is missing",
                );
            }
        }
    }
    for (key, value) in props {
        let Some(kind) = properties
            .get(key)
            .and_then(|v| v.get("type"))
            .and_then(Value::as_str)
        else {
            continue;
        };
        let valid = match kind {
            "string" => value.is_string(),
            "integer" => value.as_i64().is_some() || value.as_u64().is_some(),
            "boolean" => value.is_boolean(),
            "object" => value.is_object(),
            "array" => value.is_array(),
            _ => true,
        };
        if !valid {
            issue(
                &mut report.errors,
                "invalid_prop_type",
                &format!("{path}.props.{key}"),
                "Property type does not match the registry",
            );
        }
        if kind == "integer" {
            let number = value
                .as_i64()
                .or_else(|| value.as_u64().and_then(|value| i64::try_from(value).ok()));
            if let Some(number) = number {
                if schema_value(properties, key, "minimum").is_some_and(|minimum| number < minimum)
                    || schema_value(properties, key, "maximum")
                        .is_some_and(|maximum| number > maximum)
                {
                    issue(
                        &mut report.errors,
                        "invalid_prop_range",
                        &format!("{path}.props.{key}"),
                        "Property is outside the allowed range",
                    );
                }
            }
        }
        if matches!(key.as_str(), "href" | "canonical_url")
            && value
                .as_str()
                .is_some_and(|url| url.starts_with("javascript:") || url.starts_with("data:"))
        {
            issue(
                &mut report.errors,
                "unsafe_url",
                &format!("{path}.props.{key}"),
                "Unsafe URL scheme",
            );
        }
    }
}

/// Read an integer constraint from one property schema.
fn schema_value(properties: &Map<String, Value>, key: &str, constraint: &str) -> Option<i64> {
    properties
        .get(key)
        .and_then(|value| value.get(constraint))
        .and_then(Value::as_i64)
}

/// Append a validation issue without exposing source content or secrets.
fn issue(target: &mut Vec<ValidationIssue>, code: &str, path: &str, message: &str) {
    target.push(ValidationIssue {
        code: code.to_owned(),
        path: path.to_owned(),
        message: message.to_owned(),
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Validate a supported document and reject duplicate identifiers.
    #[test]
    fn validates_contract_and_duplicate_ids() {
        let document = Document {
            schema_version: 1,
            blocks: vec![
                Block {
                    id: "hero".into(),
                    block_type: "section".into(),
                    version: 1,
                    props: Map::new(),
                    children: None,
                },
                Block {
                    id: "hero".into(),
                    block_type: "paragraph".into(),
                    version: 1,
                    props: Map::new(),
                    children: None,
                },
            ],
        };
        let report = validate(&document, ContentType::Page);
        assert!(
            report
                .errors
                .iter()
                .any(|issue| issue.code == "duplicate_block_id")
        );
    }

    /// Article registry exposes every registered block type.
    #[test]
    fn article_allows_every_registered_block() {
        let specs = registry();
        assert_eq!(specs.len(), 10);
        assert!(
            specs
                .iter()
                .all(|spec| spec.allowed_for.iter().any(|value| value == "article"))
        );
    }

    /// Preserve unknown blocks as warnings instead of deleting forward-compatible data.
    #[test]
    fn preserves_unknown_blocks() {
        let document = Document {
            schema_version: 1,
            blocks: vec![Block {
                id: "legacy-1".into(),
                block_type: "legacy_widget".into(),
                version: 9,
                props: Map::new(),
                children: None,
            }],
        };
        let report = validate(&document, ContentType::LandingPage);
        assert!(report.errors.is_empty());
        assert_eq!(report.warnings[0].code, "unknown_block");
    }

    /// Reject missing required props and unsafe links before any persistence layer is called.
    #[test]
    fn validates_props_and_unsafe_links() {
        let mut props = Map::new();
        props.insert("href".into(), Value::String("javascript:alert(1)".into()));
        let document = Document {
            schema_version: 1,
            blocks: vec![Block {
                id: "button-1".into(),
                block_type: "button".into(),
                version: 1,
                props,
                children: None,
            }],
        };
        let report = validate(&document, ContentType::LandingPage);
        assert!(
            report
                .errors
                .iter()
                .any(|issue| issue.code == "missing_prop")
        );
        assert!(report.errors.iter().any(|issue| issue.code == "unsafe_url"));
    }

    /// Require heading text and reject heading levels outside the HTML range.
    #[test]
    fn validates_heading_text_and_level_range() {
        let mut props = Map::new();
        props.insert("level".into(), Value::from(7));
        let document = Document {
            schema_version: 1,
            blocks: vec![Block {
                id: "heading-1".into(),
                block_type: "heading".into(),
                version: 1,
                props,
                children: None,
            }],
        };
        let report = validate(&document, ContentType::Article);
        assert!(
            report
                .errors
                .iter()
                .any(|issue| issue.code == "missing_prop")
        );
        assert!(
            report
                .errors
                .iter()
                .any(|issue| issue.code == "invalid_prop_range")
        );
    }

    /// Render text with escaping and preserve container order for preview output.
    #[test]
    fn renders_safe_static_html() {
        let mut props = Map::new();
        props.insert(
            "text".into(),
            Value::String("<script>alert(1)</script>Hi".into()),
        );
        let document = Document {
            schema_version: 1,
            blocks: vec![Block {
                id: "p-1".into(),
                block_type: "paragraph".into(),
                version: 1,
                props,
                children: None,
            }],
        };
        let html = render(&document, ContentType::Article).unwrap();
        assert!(!html.contains("<script>"));
        assert!(html.contains("Hi"));
    }

    /// Render image blocks with the public figure/lazy-loading contract used by preview and publication.
    #[test]
    fn renders_image_figure_with_lazy_loading() {
        let mut props = Map::new();
        props.insert("media_id".into(), Value::String("42".into()));
        props.insert("media_slug".into(), Value::String("cover.webp".into()));
        props.insert("alt".into(), Value::String("Cover".into()));
        let document = Document {
            schema_version: 1,
            blocks: vec![Block {
                id: "image-1".into(),
                block_type: "image".into(),
                version: 1,
                props,
                children: None,
            }],
        };
        let html = render(&document, ContentType::Article).unwrap();
        assert_eq!(
            html,
            "<figure><img src=\"/media/cover.webp\" data-media-id=\"42\" alt=\"Cover\" loading=\"lazy\"></figure>"
        );
    }
}
