//! Snapshot WooCommerce attributes and reconcile five destination tables atomically.
//! Đọc snapshot thuộc tính WooCommerce và đối soát năm bảng đích nguyên tử.
use super::{
    super::{
        report::MigrationReport,
        source::WordPressSource,
        transformer::php_serialized::{self, Value},
    },
    common,
};
use serde::Serialize;
use sqlx::{Acquire, MySqlPool, Row};
use std::collections::{BTreeMap, BTreeSet};

/// Per-entity reconciliation counters; pending is populated only by preflight.
/// Counter theo tập; pending chỉ có khi preflight.
#[derive(Debug, Default, Clone, Serialize)]
pub struct Counts {
    pub checked: u64,
    pub inserted: u64,
    pub existing: u64,
    pub pending: u64,
}
/// Structured report includes explicit exclusions rather than silent data loss.
/// Báo cáo có danh sách ngoại lệ rõ ràng, không bỏ dữ liệu âm thầm.
#[derive(Debug, Default, Clone, Serialize)]
pub struct AttributeReport {
    pub ready_to_confirm: bool,
    pub incomplete_sections: Vec<String>,
    pub definitions: Counts,
    pub values: Counts,
    pub product_assignments: Counts,
    pub allowed_values: Counts,
    pub variant_selections: Counts,
    pub defaults_checked: u64,
    pub any_selections: u64,
    pub local_attributes: u64,
    pub orphan_variants_excluded: Vec<(u64, u64)>,
    pub warnings: Vec<String>,
}
#[derive(Clone, Debug, Serialize)]
enum Field {
    Text(String),
    Int(i64),
    Null,
    Ref(usize),
    External(String, u64),
}
#[derive(Debug)]
struct Record {
    table: &'static str,
    kind: &'static str,
    key: String,
    fields: Vec<(&'static str, Field)>,
    unique: Vec<usize>,
    auto_id: bool,
    fingerprint: String,
}
#[derive(Default, Debug)]
struct Plan {
    records: Vec<Record>,
    report: AttributeReport,
}
impl Plan {
    /// Add a dependency-ordered record; hash logical references, not unstable destination IDs.
    /// Thêm record theo dependency; hash tham chiếu logic thay vì ID đích chưa ổn định.
    fn add(
        &mut self,
        table: &'static str,
        kind: &'static str,
        identity: &impl Serialize,
        fields: Vec<(&'static str, Field)>,
        unique: Vec<usize>,
        auto_id: bool,
    ) -> Result<usize, String> {
        let key = common::fingerprint(identity)?;
        let logical = fields.iter().map(|(name, value)| {
            let value = match value {
                Field::Ref(index) => serde_json::json!({"record": self.records[*index].key, "kind": self.records[*index].kind}),
                _ => serde_json::to_value(value).expect("field serialization is infallible"),
            };
            (*name,value)
        }).collect::<Vec<_>>();
        let fingerprint = common::fingerprint(&logical)?;
        let index = self.records.len();
        self.records.push(Record {
            table,
            kind,
            key,
            fields,
            unique,
            auto_id,
            fingerprint,
        });
        Ok(index)
    }
}
#[derive(Debug)]
struct Post {
    id: u64,
    parent: u64,
    kind: String,
    meta: BTreeMap<String, String>,
    terms: Vec<u64>,
}
#[derive(Debug)]
struct Definition {
    node: usize,
    values: BTreeMap<String, usize>,
}
#[derive(Debug)]
struct ProductAttribute {
    canonical_key: String,
    definition: usize,
    variation: bool,
    values: BTreeMap<String, usize>,
    lookup_keys: BTreeSet<String>,
}

/// Return a checked PHP array without executing objects or accepting duplicate serialized keys.
/// Đọc mảng PHP có kiểm tra, không thực thi object hoặc nhận key trùng.
fn array(raw: &str) -> Result<BTreeMap<String, Value>, String> {
    if raw.is_empty() {
        return Ok(BTreeMap::new());
    }
    match php_serialized::parse(raw)? {
        Value::Array(map) => Ok(map),
        _ => Err("expected serialized attribute array".into()),
    }
}
/// Extract scalar text; arrays and booleans are never silently converted.
/// Đọc text scalar; không âm thầm chuyển array hoặc boolean.
fn text(map: &BTreeMap<String, Value>, key: &str) -> Result<String, String> {
    match map.get(key) {
        Some(Value::Text(v)) => Ok(v.clone()),
        _ => Err(format!("missing/invalid attribute field {key}")),
    }
}
/// Strictly accept WooCommerce numeric/boolean flags.
/// Chỉ nhận flag boolean hoặc 0/1 của WooCommerce.
fn flag(map: &BTreeMap<String, Value>, key: &str) -> Result<bool, String> {
    match map.get(key) {
        Some(Value::Bool(v)) => Ok(*v),
        Some(Value::Text(v)) if v == "0" => Ok(false),
        Some(Value::Text(v)) if v == "1" => Ok(true),
        _ => Err(format!("invalid attribute flag {key}")),
    }
}
/// Validate destination lengths in Unicode characters; no truncation.
/// Kiểm tra độ dài Unicode theo schema; không cắt mất dữ liệu.
fn bounded(value: &str, limit: usize, label: &str) -> Result<(), String> {
    if value.is_empty() || value.chars().count() > limit {
        Err(format!("invalid {label} length"))
    } else {
        Ok(())
    }
}
/// Encode non-ASCII UTF-8 bytes as WordPress-style lowercase percent escapes.
/// Mã hóa byte UTF-8 ngoài ASCII thành percent lowercase như slug WordPress.
fn key_alias(value: &str) -> String {
    let mut out = String::new();
    for b in value.to_lowercase().bytes() {
        if b.is_ascii_alphanumeric() || b == b'_' || b == b'-' {
            out.push(b as char)
        } else if b.is_ascii_whitespace() {
            out.push('-')
        } else if b >= 128 {
            out.push_str(&format!("%{b:02x}"))
        }
    }
    out.split('-')
        .filter(|v| !v.is_empty())
        .collect::<Vec<_>>()
        .join("-")
}
/// Load all approved source data from one repeatable-read snapshot with bounded metadata.
/// Đọc dữ liệu nguồn cùng snapshot repeatable-read, giới hạn metadata serialized.
async fn load(source: &WordPressSource) -> Result<(Plan, Vec<Post>), String> {
    let mut conn = source.pool().acquire().await.map_err(common::db_error)?;
    sqlx::query("SET SESSION TRANSACTION ISOLATION LEVEL REPEATABLE READ")
        .execute(&mut *conn)
        .await
        .map_err(common::db_error)?;
    let mut tx = conn.begin().await.map_err(common::db_error)?;
    let prefix = source.prefix();
    for table in [
        "woocommerce_attribute_taxonomies",
        "terms",
        "term_taxonomy",
        "termmeta",
        "posts",
        "postmeta",
        "term_relationships",
    ] {
        if !source.table_exists(table).await.map_err(common::db_error)? {
            return Err(format!("required source table missing: {table}"));
        }
    }
    let rows=sqlx::query(&format!("SELECT attribute_id,attribute_name,attribute_label,attribute_type,attribute_orderby,attribute_public FROM `{prefix}woocommerce_attribute_taxonomies` ORDER BY attribute_id"))
        .fetch_all(&mut *tx).await.map_err(common::db_error)?;
    let mut plan = Plan::default();
    let mut definitions = BTreeMap::new();
    for row in rows {
        let id: u64 = row.try_get("attribute_id").map_err(common::db_error)?;
        let code: String = row.try_get("attribute_name").map_err(common::db_error)?;
        let label: Option<String> = row.try_get("attribute_label").map_err(common::db_error)?;
        let label = label.filter(|s| !s.is_empty()).unwrap_or_else(|| {
            plan.report
                .warnings
                .push(format!("attribute {id}: empty label; using source code"));
            code.clone()
        });
        let input: String = row.try_get("attribute_type").map_err(common::db_error)?;
        let order: String = row.try_get("attribute_orderby").map_err(common::db_error)?;
        let public: i64 = row.try_get("attribute_public").map_err(common::db_error)?;
        bounded(&code, 200, "attribute code")?;
        bounded(&label, 200, "attribute label")?;
        if input != "select"
            || !["menu_order", "name", "name_num", "id"].contains(&order.as_str())
            || ![0, 1].contains(&public)
        {
            return Err(format!("attribute {id}: unsupported type/order/public"));
        }
        let node = plan.add(
            "product_attributes",
            "wc_attribute",
            &id,
            vec![
                ("name", Field::Text(label)),
                ("slug", Field::Text(code.clone())),
                ("code", Field::Text(code.clone())),
                ("input_type", Field::Text(input)),
                ("sort_by", Field::Text(order.clone())),
                ("is_public", Field::Int(public)),
                ("scope_product_id", Field::Null),
                ("status", Field::Text("active".into())),
            ],
            vec![1],
            true,
        )?;
        if definitions
            .insert(
                format!("pa_{code}"),
                Definition {
                    node,
                    values: BTreeMap::new(),
                },
            )
            .is_some()
        {
            return Err("duplicate global attribute code".into());
        }
    }
    let rows=sqlx::query(&format!("SELECT tt.term_taxonomy_id,tt.term_id,tt.taxonomy,tt.description,tt.parent,t.name,t.slug FROM `{prefix}term_taxonomy` tt LEFT JOIN `{prefix}terms` t ON t.term_id=tt.term_id WHERE LEFT(tt.taxonomy,3)='pa_' ORDER BY tt.term_taxonomy_id"))
        .fetch_all(&mut *tx).await.map_err(common::db_error)?;
    let mut taxonomy_nodes = BTreeMap::new();
    for row in rows {
        let tt: u64 = row.try_get("term_taxonomy_id").map_err(common::db_error)?;
        let term: u64 = row.try_get("term_id").map_err(common::db_error)?;
        let taxonomy: String = row.try_get("taxonomy").map_err(common::db_error)?;
        let def = definitions
            .get_mut(&taxonomy)
            .ok_or_else(|| format!("attribute taxonomy {tt}: missing definition {taxonomy}"))?;
        let parent: u64 = row.try_get("parent").map_err(common::db_error)?;
        if parent != 0 {
            return Err(format!("attribute taxonomy {tt}: unexpected hierarchy"));
        }
        let name: String = row.try_get("name").map_err(common::db_error)?;
        let slug: String = row.try_get("slug").map_err(common::db_error)?;
        bounded(&name, 200, "attribute value name")?;
        bounded(&slug, 200, "attribute value slug")?;
        let orders:Vec<(Option<String>,)>=sqlx::query_as(&format!("SELECT meta_value FROM `{prefix}termmeta` WHERE term_id=? AND meta_key='order' ORDER BY meta_id"))
            .bind(term).fetch_all(&mut *tx).await.map_err(common::db_error)?;
        let mut order = None;
        for (raw,) in orders {
            let parsed = raw
                .ok_or("NULL attribute order")?
                .parse::<i32>()
                .map_err(|_| "invalid term order")?;
            if order.is_some_and(|old| old != parsed) {
                return Err(format!(
                    "attribute taxonomy {tt}: conflicting order metadata"
                ));
            }
            order = Some(parsed);
        }
        let node = plan.add(
            "product_attributes",
            "wc_attribute_value",
            &(tt, term, &taxonomy),
            vec![
                ("parent_id", Field::Ref(def.node)),
                ("name", Field::Text(name)),
                ("slug", Field::Text(slug.clone())),
                ("code", Field::Text(format!("child-{}", tt))),
                (
                    "description",
                    match row
                        .try_get::<Option<String>, _>("description")
                        .map_err(common::db_error)?
                    {
                        Some(value) => Field::Text(value),
                        None => Field::Null,
                    },
                ),
                ("sort_order", Field::Int(i64::from(order.unwrap_or(0)))),
                ("status", Field::Text("active".into())),
            ],
            vec![0, 2],
            true,
        )?;
        if def.values.insert(slug, node).is_some() {
            return Err(format!("attribute taxonomy {tt}: duplicate slug"));
        }
        taxonomy_nodes.insert(tt, (taxonomy, node));
    }
    tx.rollback().await.map_err(common::db_error)?;
    // Attribute phase owns only global definitions and taxonomy term children.
    // Product assignments and variation selections are a later phase after products
    // and product variants have destination mappings; never require them here.
    plan.report.incomplete_sections.extend([
        "product_assignments_pending_products".to_string(),
        "variant_selections_pending_products".to_string(),
    ]);
    let _ = (definitions, taxonomy_nodes);
    Ok((plan, Vec::new()))
}

/// Resolve legacy labels only within one product's allowed values; ambiguity always fails.
/// Resolve label cũ chỉ trong allowed values của product; từ chối khi mơ hồ.
fn selected_value(
    plan: &Plan,
    values: &BTreeMap<String, usize>,
    raw: &str,
) -> Result<usize, String> {
    if let Some(node) = values.get(raw) {
        return Ok(*node);
    }
    let alias = key_alias(raw);
    let candidates = values
        .iter()
        .filter_map(|(key, node)| {
            let name = match &plan.records[*node].fields[1].1 {
                Field::Text(name) => name.as_str(),
                _ => "",
            };
            (name == raw || key == &alias || key_alias(name) == alias).then_some(*node)
        })
        .collect::<BTreeSet<_>>();
    if candidates.len() == 1 {
        Ok(*candidates.first().ok_or("missing selection candidate")?)
    } else if candidates.is_empty() {
        Err(format!(
            "selection '{raw}' is outside product allowed values; source relationship is missing"
        ))
    } else {
        Err(format!(
            "selection '{raw}' is ambiguous among product allowed values"
        ))
    }
}

/// Build product allowed/default values and exact/any variation selections without guessing ownership.
/// Tạo allowed/default và lựa chọn exact/any; không đoán quan hệ sở hữu.
fn build_products(
    plan: &mut Plan,
    posts: &[Post],
    definitions: &mut BTreeMap<String, Definition>,
    taxonomy_nodes: &BTreeMap<u64, (String, usize)>,
    source: &str,
) -> Result<(), String> {
    let mut products: BTreeMap<u64, Vec<ProductAttribute>> = BTreeMap::new();
    for post in posts.iter().filter(|p| p.kind == "product") {
        let raw = post
            .meta
            .get("_product_attributes")
            .map(String::as_str)
            .unwrap_or("");
        let attributes = array(raw).map_err(|e| format!("product {}: {e}", post.id))?;
        let defaults = array(
            post.meta
                .get("_default_attributes")
                .map(String::as_str)
                .unwrap_or(""),
        )?;
        let mut handled_defaults = BTreeSet::new();
        let declared_keys = attributes.keys().cloned().collect::<BTreeSet<_>>();
        let mut built = Vec::new();
        for (key, value) in attributes {
            let Value::Array(fields) = value else {
                return Err(format!("product {}: malformed attribute {key}", post.id));
            };
            let name = text(&fields, "name")?;
            let taxonomy = flag(&fields, "is_taxonomy")?;
            let visible = flag(&fields, "is_visible")?;
            let variation = flag(&fields, "is_variation")?;
            let position = text(&fields, "position")?
                .parse::<i32>()
                .map_err(|_| "invalid attribute position")?;
            if position < 0 {
                return Err("negative attribute position".into());
            }
            let mut aliases =
                BTreeSet::from([key.clone(), name.clone(), key_alias(&key), key_alias(&name)]);
            if taxonomy {
                if let Some(code) = name.strip_prefix("pa_") {
                    if !declared_keys.contains(code) {
                        aliases.insert(code.into());
                    }
                }
            }
            aliases.remove("");
            if built
                .iter()
                .any(|a: &ProductAttribute| !a.lookup_keys.is_disjoint(&aliases))
            {
                return Err(format!("product {}: ambiguous attribute keys", post.id));
            }
            let (definition, values) = if taxonomy {
                let def = definitions
                    .get(&name)
                    .ok_or_else(|| format!("product {}: undefined taxonomy {name}", post.id))?;
                if key != name {
                    return Err(format!("product {}: taxonomy key/name conflict", post.id));
                }
                let mut values = BTreeMap::new();
                for tt in &post.terms {
                    if let Some((tax, node)) = taxonomy_nodes.get(tt) {
                        if tax == &name {
                            let slug = def
                                .values
                                .iter()
                                .find(|(_, n)| *n == node)
                                .ok_or("value lookup inconsistent")?
                                .0;
                            values.insert(slug.clone(), *node);
                        }
                    }
                }
                // Allowed values come only from the product's source relationships.
                // A variation selection never creates or adds a child value here;
                // missing relationships are reported when selections are resolved.
                (def.node, values)
            } else {
                bounded(&name, 200, "local attribute name")?;
                let code = format!("local-{}", common::fingerprint(&(source, post.id, &key))?);
                let definition = plan.add(
                    "product_attributes",
                    "wc_local_attribute",
                    &(post.id, &key),
                    vec![
                        ("name", Field::Text(name.clone())),
                        ("slug", Field::Text(code.clone())),
                        ("code", Field::Text(code)),
                        ("input_type", Field::Text("select".into())),
                        ("sort_by", Field::Text("menu_order".into())),
                        ("is_public", Field::Int(0)),
                        (
                            "scope_product_id",
                            Field::External("products".into(), post.id),
                        ),
                        ("status", Field::Text("active".into())),
                    ],
                    vec![0],
                    true,
                )?;
                plan.report.local_attributes += 1;
                let raw = text(&fields, "value")?;
                let mut values = BTreeMap::new();
                for (order, value) in raw
                    .split('|')
                    .map(str::trim)
                    .filter(|v| !v.is_empty())
                    .enumerate()
                {
                    bounded(value, 200, "local value")?;
                    if values.contains_key(value) {
                        return Err(format!("product {}: duplicate local value", post.id));
                    }
                    let node = plan.add(
                        "product_attributes",
                        "wc_local_value",
                        &(post.id, &key, value),
                        vec![
                            ("parent_id", Field::Ref(definition)),
                            ("name", Field::Text(value.into())),
                            (
                                "slug",
                                Field::Text(format!("local-{}", common::fingerprint(&value)?)),
                            ),
                            ("description", Field::Null),
                            ("sort_order", Field::Int(order as i64)),
                            ("status", Field::Text("active".into())),
                        ],
                        vec![0, 2],
                        true,
                    )?;
                    values.insert(value.into(), node);
                }
                (definition, values)
            };
            if variation && values.is_empty() {
                return Err(format!(
                    "product {}: variation attribute {key} has no allowed values",
                    post.id
                ));
            }
            let assignment = plan.add(
                "product_attribute_assignments",
                "wc_product_attribute",
                &(post.id, &key),
                vec![
                    ("product_id", Field::External("products".into(), post.id)),
                    ("attribute_id", Field::Ref(definition)),
                    ("sort_order", Field::Int(i64::from(position))),
                    ("is_visible", Field::Int(i64::from(visible))),
                    ("is_variation", Field::Int(i64::from(variation))),
                ],
                vec![0, 1],
                true,
            )?;
            let default_keys = defaults
                .keys()
                .filter(|k| aliases.contains(*k))
                .collect::<Vec<_>>();
            if default_keys.len() > 1 {
                return Err(format!("product {}: ambiguous default attribute", post.id));
            }
            let default = if let Some(default_key) = default_keys.first() {
                handled_defaults.insert((*default_key).clone());
                let Value::Text(value) = &defaults[*default_key] else {
                    return Err("default must be scalar".into());
                };
                if value.is_empty() {
                    None
                } else {
                    let node = selected_value(plan, &values, value)
                        .map_err(|e| format!("product {} default {key}: {e}", post.id))?;
                    plan.report.defaults_checked += 1;
                    Some(node)
                }
            } else {
                None
            };
            // Preserve custom list order using the source order stored on the value.
            let mut ordered = values.iter().collect::<Vec<_>>();
            ordered.sort_by_key(|(_, node)| **node);
            for (order, (value, node)) in ordered.into_iter().enumerate() {
                plan.add(
                    "product_attribute_value_assignments",
                    "wc_product_allowed_value",
                    &(post.id, &key, value),
                    vec![
                        ("product_attribute_assignment_id", Field::Ref(assignment)),
                        ("attribute_value_id", Field::Ref(*node)),
                        ("sort_order", Field::Int(order as i64)),
                        ("is_default", Field::Int(i64::from(default == Some(*node)))),
                    ],
                    vec![0, 1],
                    false,
                )?;
            }
            built.push(ProductAttribute {
                canonical_key: key.clone(),
                definition,
                variation,
                values,
                lookup_keys: aliases,
            });
        }
        if defaults.keys().any(|key| !handled_defaults.contains(key)) {
            return Err(format!(
                "product {}: default attribute not declared",
                post.id
            ));
        }
        products.insert(post.id, built);
    }
    for post in posts.iter().filter(|p| p.kind == "product_variation") {
        let Some(attributes) = products.get(&post.parent) else {
            plan.report
                .orphan_variants_excluded
                .push((post.id, post.parent));
            continue;
        };
        let mut handled = BTreeSet::new();
        for attribute in attributes.iter().filter(|a| a.variation) {
            let all_keys = post
                .meta
                .keys()
                .filter(|key| {
                    key.strip_prefix("attribute_")
                        .is_some_and(|k| attribute.lookup_keys.contains(k))
                })
                .collect::<Vec<_>>();
            let canonical = format!("attribute_{}", attribute.canonical_key);
            let keys = if post.meta.contains_key(&canonical) {
                for key in &all_keys {
                    handled.insert((*key).clone());
                    if **key != canonical {
                        plan.report.warnings.push(format!(
                            "variation {}: legacy key {} retained in source; canonical key {} used",
                            post.id, key, canonical
                        ));
                    }
                }
                vec![&canonical]
            } else {
                all_keys
            };
            if keys.is_empty() {
                // WooCommerce treats an absent variation attribute row as a wildcard.
                // WooCommerce coi metadata thuộc tính thiếu là lựa chọn bất kỳ.
                plan.report.warnings.push(format!(
                    "variation {}: missing attribute selection {}; imported as any within parent product {} allowed values",
                    post.id, attribute.canonical_key, post.parent
                ));
            }
            let mut selection = None;
            for key in &keys {
                let value = &post.meta[*key];
                let node = if value.is_empty() {
                    None
                } else {
                    Some(
                        selected_value(plan, &attribute.values, value)
                            .map_err(|e| format!("variation {} {key}: {e}; do not create an allowed value from variation metadata", post.id))?,
                    )
                };
                if selection.is_some_and(|old| old != node) {
                    return Err(format!(
                        "variation {}: conflicting legacy attribute selections",
                        post.id
                    ));
                }
                selection = Some(node);
                handled.insert((*key).clone());
            }
            let (mode, selected) = match selection.flatten() {
                Some(node) => ("exact", Field::Ref(node)),
                None => {
                    plan.report.any_selections += 1;
                    ("any", Field::Null)
                }
            };
            let definition_key = plan.records[attribute.definition].key.clone();
            plan.add(
                "product_variant_attribute_values",
                "wc_variant_attribute",
                &(post.id, &definition_key),
                vec![
                    (
                        "product_variant_id",
                        Field::External("product_variations".into(), post.id),
                    ),
                    ("attribute_id", Field::Ref(attribute.definition)),
                    ("attribute_value_id", selected),
                    ("selection_mode", Field::Text(mode.into())),
                ],
                vec![0, 1],
                false,
            )?;
        }
        for (key, value) in post
            .meta
            .iter()
            .filter(|(k, _)| k.starts_with("attribute_") && !handled.contains(*k))
        {
            // WooCommerce ignores attribute metadata not declared on the current parent.
            // WooCommerce bỏ qua metadata không thuộc khai báo hiện tại của cha.
            plan.report.warnings.push(format!("variation {}: stale key {} not declared as variation attribute on parent {}; not applied; source value fingerprint={}",post.id,key,post.parent,common::fingerprint(value)?));
        }
    }
    Ok(())
}

/// Count one validated plan entity and distinguish pending from mapped existing rows.
/// Đếm entity đã kiểm tra, phân biệt pending với existing có mapping hợp lệ.
fn count_record(
    report: &mut AttributeReport,
    kind: &str,
    table: &str,
    existing: bool,
) -> Result<(), String> {
    let counter = match (kind, table) {
        ("wc_attribute" | "wc_local_attribute", "product_attributes") => &mut report.definitions,
        ("wc_attribute_value" | "wc_local_value", "product_attributes") => &mut report.values,
        (_, "product_attribute_assignments") => &mut report.product_assignments,
        (_, "product_attribute_value_assignments") => &mut report.allowed_values,
        (_, "product_variant_attribute_values") => &mut report.variant_selections,
        _ => return Err("unsupported attribute record".into()),
    };
    counter.checked += 1;
    if existing {
        counter.existing += 1;
    } else {
        counter.pending += 1;
    }
    Ok(())
}

/// Convert a logical field to a nullable SQL comparison value without inventing IDs.
/// Chuyển field logic sang giá trị SQL nullable, không tạo ID giả.
fn comparison_value(field: &Field, ids: &[Option<u64>]) -> Result<Option<String>, String> {
    match field {
        Field::Text(value) => Ok(Some(value.clone())),
        Field::Int(value) => Ok(Some(value.to_string())),
        Field::Null => Ok(None),
        Field::External(_, _) => Err("unresolved external mapping".into()),
        Field::Ref(index) => ids
            .get(*index)
            .copied()
            .flatten()
            .map(|id| Some(id.to_string()))
            .ok_or_else(|| "mapped value references a pending/missing attribute".into()),
    }
}

/// Resolve a required external identity and validate its destination entity.
/// Resolve identity ngoài và kiểm tra entity đích còn tồn tại.
async fn external(
    conn: &mut sqlx::MySqlConnection,
    source: &str,
    kind: &str,
    id: u64,
) -> Result<u64, String> {
    let table = match kind {
        "products" => "products",
        "product_variations" => "product_variants",
        _ => return Err("invalid external kind".into()),
    };
    let target = common::resolve(conn, source, kind, id, table).await?;
    let found: bool =
        sqlx::query_scalar(&format!("SELECT EXISTS(SELECT 1 FROM {table} WHERE id=?)"))
            .bind(target)
            .fetch_one(&mut *conn)
            .await
            .map_err(common::db_error)?;
    if !found {
        return Err(format!("mapped {kind} source ID {id}: target missing"));
    }
    Ok(target)
}

/// Apply the complete ordered plan; confirm and preflight share validation, only confirm writes.
/// Áp dụng toàn bộ plan; confirm/preflight cùng validation, chỉ confirm được ghi.
pub async fn import_attributes(
    source: &WordPressSource,
    target: &MySqlPool,
    confirm: bool,
) -> Result<MigrationReport, String> {
    let (mut plan, posts) = load(source).await?;
    let mut tx = target.begin().await.map_err(common::db_error)?;
    // Schema probes fail early before any data writes.
    for sql in [
        "SELECT scope_product_id FROM product_attributes WHERE 1=0",
        "SELECT id,parent_id,name,slug,description,sort_order,is_variation FROM product_attributes WHERE 1=0",
        "SELECT id,product_id,attribute_id,sort_order,is_visible,is_variation FROM product_attribute_assignments WHERE 1=0",
        "SELECT source_entity_type,source_entity_id,source_fingerprint FROM migration_entity_maps WHERE 1=0",
        "SELECT run_id,module,source_entity_id,error_code,message,retryable FROM migration_error_logs WHERE 1=0",
        "SELECT is_default,default_marker FROM product_attribute_value_assignments WHERE 1=0",
        "SELECT selection_mode FROM product_variant_attribute_values WHERE 1=0",
    ] {
        sqlx::query(sql)
            .fetch_all(&mut *tx)
            .await
            .map_err(|_| "attributes schema missing: run webshop migrate".to_string())?;
    }
    for (sid, _) in &plan.report.orphan_variants_excluded {
        let mapped:bool=sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM migration_entity_maps WHERE source_system=? AND source_entity_type='product_variations' AND source_entity_id=?)")
            .bind(source.identity()).bind(sid.to_string()).fetch_one(&mut *tx).await.map_err(common::db_error)?;
        if mapped {
            return Err(format!(
                "variation {sid}: orphan source has existing target mapping"
            ));
        }
    }
    // Verify variant ownership through both mappings, not source IDs.
    for post in posts.iter().filter(|p| {
        p.kind == "product_variation"
            && !plan
                .report
                .orphan_variants_excluded
                .iter()
                .any(|(id, _)| *id == p.id)
    }) {
        if !post.meta.keys().any(|k| k.starts_with("attribute_")) {
            continue;
        }
        let variant = external(&mut tx, source.identity(), "product_variations", post.id).await?;
        let product = external(&mut tx, source.identity(), "products", post.parent).await?;
        let owner: u64 =
            sqlx::query_scalar("SELECT product_id FROM product_variants WHERE id=? FOR UPDATE")
                .bind(variant)
                .fetch_one(&mut *tx)
                .await
                .map_err(common::db_error)?;
        if owner != product {
            return Err(format!(
                "variation {}: wrong destination product owner",
                post.id
            ));
        }
    }
    let run_id = uuid::Uuid::new_v4().to_string();
    let mut ids: Vec<Option<u64>> = Vec::new();
    let mut seen = BTreeSet::new();
    let mut report = plan.report.clone();
    report.ready_to_confirm = true;
    // Sections are complete only when their records have been validated; pending
    // is a preflight plan count and is not itself an error.
    for record in &mut plan.records {
        let mut resolved = record.fields.clone();
        for (_, field) in &mut resolved {
            if let Field::External(kind, id) = field {
                *field = Field::Text(
                    external(&mut tx, source.identity(), kind, *id)
                        .await?
                        .to_string(),
                );
            }
        }
        let mut identity = Vec::new();
        let mut available = true;
        for index in &record.unique {
            match &resolved[*index].1 {
                Field::Ref(parent) => {
                    identity.push(format!("ref:{parent}"));
                    if ids.get(*parent).copied().flatten().is_none() {
                        available = false;
                    }
                }
                Field::Text(value) => {
                    let weight:String=sqlx::query_scalar("SELECT HEX(WEIGHT_STRING(CONVERT(RTRIM(?) USING utf8mb4) COLLATE utf8mb4_unicode_ci))").bind(value).fetch_one(&mut *tx).await.map_err(common::db_error)?;
                    identity.push(weight);
                }
                _ => return Err("invalid unique field".into()),
            }
        }
        if !seen.insert((record.table, identity)) {
            return Err(format!(
                "{}: duplicate source key under target collation",
                record.kind
            ));
        }
        let mapped:Option<(u64,String,String)>=sqlx::query_as("SELECT target_entity_id,target_entity_type,source_fingerprint FROM migration_entity_maps WHERE source_system=? AND source_entity_type=? AND source_entity_id=? FOR UPDATE")
            .bind(source.identity()).bind(record.kind).bind(&record.key).fetch_optional(&mut *tx).await.map_err(common::db_error)?;
        let key_column = if record.auto_id {
            "id"
        } else {
            resolved[record.unique[0]].0
        };
        let where_sql = record
            .unique
            .iter()
            .map(|i| format!("{} <=> ?", resolved[*i].0))
            .collect::<Vec<_>>()
            .join(" AND ");
        let candidate: Option<u64> = if available {
            let sql = format!(
                "SELECT {key_column} FROM {} WHERE {where_sql} FOR UPDATE",
                record.table
            );
            let mut query = sqlx::query_scalar(&sql);
            for i in &record.unique {
                query = query.bind(comparison_value(&resolved[*i].1, &ids)?);
            }
            query
                .fetch_optional(&mut *tx)
                .await
                .map_err(common::db_error)?
        } else {
            None
        };
        let was_mapped = mapped.is_some();
        let id = if let Some((id, kind, hash)) = mapped {
            if kind != record.table {
                return Err(format!(
                    "{} {}: source/mapping/target conflict (target type differs)",
                    record.kind, record.key
                ));
            }
            if candidate.is_none() {
                report.warnings.push(format!(
                    "{} {}: legacy mapping target verified without current unique candidate",
                    record.kind, record.key
                ));
            }
            let checks = resolved
                .iter()
                .enumerate()
                .filter(|(index, (name, _))| {
                    // A legacy recovery may have assigned a deterministic copy
                    // to the unique code/slug. The mapping target remains valid;
                    // identity copy fields are therefore audited separately and
                    // must not make the recovered mapping fail on every rerun.
                    !(*name == "id")
                        && !(*name == "id"
                            || *name == "created_at"
                            || *name == "updated_at"
                            || *name == "code"
                            || *name == "sort_by")
                })
                .map(|(_, (name, field))| {
                    if matches!(field, Field::Text(_)) {
                        format!("BINARY {name} <=> BINARY ?")
                    } else {
                        format!("{name} <=> ?")
                    }
                })
                .collect::<Vec<_>>();
            let checks = if checks.is_empty() {
                "1=1".to_string()
            } else {
                checks.join(" AND ")
            };
            let sql = format!(
                "SELECT EXISTS(SELECT 1 FROM {} WHERE {checks})",
                record.table
            );
            let mut query = sqlx::query_scalar::<_, bool>(&sql);
            for (name, field) in &resolved {
                if *name == "id"
                    || *name == "code"
                    || *name == "sort_by"
                    || *name == "created_at"
                    || *name == "updated_at"
                {
                    continue;
                }
                query = query.bind(comparison_value(field, &ids)?);
            }
            if !query.fetch_one(&mut *tx).await.map_err(common::db_error)? {
                return Err(format!("{}: mapped target fields changed", record.kind));
            }
            if let Some(other) = candidate.filter(|candidate| *candidate != id) {
                if record.table != "product_attributes" {
                    return Err(format!(
                        "{} {}: source/mapping/target conflict (unique target ID {other}, mapped ID {id})",
                        record.kind, record.key
                    ));
                }
                let unique_index = record
                    .unique
                    .iter()
                    .find(|index| matches!(resolved[**index].1, Field::Text(_)))
                    .copied()
                    .ok_or("attribute collision has no text key")?;
                let field = resolved[unique_index].0;
                let original = match &resolved[unique_index].1 {
                    Field::Text(value) => value.clone(),
                    _ => return Err("attribute collision key is not text".into()),
                };
                let suffix = format!("-wp-{}", &record.key[..12]);
                let keep = 200usize.saturating_sub(suffix.chars().count());
                let mut copy = original.chars().take(keep).collect::<String>();
                copy.push_str(&suffix);
                let occupied: bool = sqlx::query_scalar(&format!(
                    "SELECT EXISTS(SELECT 1 FROM {} WHERE {}=? AND id<>? )",
                    record.table, field
                ))
                .bind(&copy)
                .bind(id)
                .fetch_one(&mut *tx)
                .await
                .map_err(common::db_error)?;
                if occupied {
                    return Err(format!(
                        "{} {}: deterministic collision copy also exists",
                        record.kind, record.key
                    ));
                }
                if confirm {
                    let mut update = format!("UPDATE {} SET {}=?", record.table, field);
                    if record.table == "product_attributes" && field == "slug" {
                        update.push_str(",code=?");
                    }
                    update.push_str(" WHERE id=?");
                    let mut update_query = sqlx::query(&update).bind(&copy);
                    if record.table == "product_attributes" && field == "slug" {
                        update_query = update_query.bind(&copy);
                    }
                    update_query
                        .bind(id)
                        .execute(&mut *tx)
                        .await
                        .map_err(common::db_error)?;
                }
                report.warnings.push(format!(
                    "{} {}: {} deterministic copy {} for mapped target key collision",
                    record.kind,
                    record.key,
                    if confirm { "applied" } else { "planned" },
                    copy
                ));
            }
            if hash != record.fingerprint {
                // A previous importer version may have used a different logical
                // fingerprint. Adopt only when every owned target field and the
                // canonical source mapping still match; never rewrite history.
                report.warnings.push(format!(
                    "{} {}: legacy source fingerprint retained; target fields/provenance verified",
                    record.kind, record.key
                ));
            }
            Some(id)
        } else {
            let mut insert_fields = resolved.clone();
            if candidate.is_some() {
                // A pre-existing target without provenance is never adopted. For
                // definition/value catalogs, preserve both records with a stable
                // source-scoped copy so the source mapping remains unambiguous.
                if record.table != "product_attributes" {
                    return Err(format!(
                        "{}: target exists without source mapping",
                        record.kind
                    ));
                }
                let suffix = format!("-wp-{}", &record.key[..12]);
                let unique_index = record
                    .unique
                    .iter()
                    .find(|index| matches!(insert_fields[**index].1, Field::Text(_)))
                    .copied()
                    .ok_or("attribute collision has no text key")?;
                let (_, value) = &mut insert_fields[unique_index];
                let Field::Text(original) = value else {
                    return Err("attribute collision key is not text".into());
                };
                let limit: usize = 200;
                let keep = limit.saturating_sub(suffix.chars().count());
                let mut copy = original.chars().take(keep).collect::<String>();
                copy.push_str(&suffix);
                *value = Field::Text(copy.clone());
                if let Some((_, code_field)) =
                    insert_fields.iter_mut().find(|(name, _)| *name == "code")
                {
                    *code_field = Field::Text(copy.clone());
                }
                report.warnings.push(format!("{}: existing target key collision without mapping; deterministic source copy selected: {}", record.kind, copy));
                let occupied: bool = if record.kind == "wc_attribute"
                    || record.kind == "wc_local_attribute"
                {
                    sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM product_attributes WHERE parent_id IS NULL AND slug=?)")
                        .bind(&copy).fetch_one(&mut *tx).await.map_err(common::db_error)?
                } else {
                    sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM product_attributes WHERE parent_id <=> ? AND slug=?)")
                        .bind(comparison_value(&insert_fields[record.unique[0]].1, &ids)?).bind(&copy).fetch_one(&mut *tx).await.map_err(common::db_error)?
                };
                if occupied {
                    return Err(format!(
                        "{}: deterministic collision copy also exists",
                        record.kind
                    ));
                }
            }
            if confirm {
                let columns = insert_fields
                    .iter()
                    .map(|(name, _)| *name)
                    .collect::<Vec<_>>()
                    .join(",");
                let placeholders = vec!["?"; insert_fields.len()].join(",");
                let sql = format!(
                    "INSERT INTO {} ({columns}) VALUES ({placeholders})",
                    record.table
                );
                let mut query = sqlx::query(&sql);
                for (_, field) in &insert_fields {
                    query = query.bind(comparison_value(field, &ids)?);
                }
                let result = query.execute(&mut *tx).await.map_err(common::db_error)?;
                let id = if record.auto_id {
                    result.last_insert_id()
                } else {
                    comparison_value(&insert_fields[record.unique[0]].1, &ids)?
                        .ok_or("missing composite key")?
                        .parse()
                        .map_err(|_| "invalid composite key")?
                };
                sqlx::query("INSERT INTO migration_entity_maps (source_system,source_entity_type,source_entity_id,target_entity_type,target_entity_id,source_fingerprint,run_id) VALUES (?,?,?,?,?,?,?)")
                    .bind(source.identity()).bind(record.kind).bind(&record.key).bind(record.table).bind(id).bind(&record.fingerprint).bind(&run_id)
                    .execute(&mut *tx).await.map_err(common::db_error)?;
                Some(id)
            } else {
                None
            }
        };
        let existing = was_mapped;
        count_record(&mut report, record.kind, record.table, existing)?;
        if confirm && !existing {
            let count = match (record.kind, record.table) {
                ("wc_attribute" | "wc_local_attribute", "product_attributes") => {
                    &mut report.definitions
                }
                ("wc_attribute_value" | "wc_local_value", "product_attributes") => {
                    &mut report.values
                }
                (_, "product_attribute_assignments") => &mut report.product_assignments,
                (_, "product_attribute_value_assignments") => &mut report.allowed_values,
                _ => &mut report.variant_selections,
            };
            count.pending -= 1;
            count.inserted += 1;
        }
        ids.push(id);
    }
    if confirm {
        for warning in &report.warnings {
            let key = common::fingerprint(warning)?;
            let previous:bool=sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM migration_entity_maps WHERE source_system=? AND source_entity_type='wc_attribute_warning' AND source_entity_id=?)")
                .bind(source.identity()).bind(&key).fetch_one(&mut *tx).await.map_err(common::db_error)?;
            if !previous {
                sqlx::query("INSERT INTO migration_error_logs (run_id,module,source_entity_id,error_code,message,retryable) VALUES (?,'attributes',?,'ATTRIBUTE_COMPATIBILITY',?,FALSE)")
                    .bind(&run_id).bind(&key).bind(warning).execute(&mut *tx).await.map_err(common::db_error)?;
                sqlx::query("INSERT INTO migration_entity_maps (source_system,source_entity_type,source_entity_id,target_entity_type,target_entity_id,source_fingerprint,run_id) VALUES (?,'wc_attribute_warning',?,'audit',0,?,?)")
                    .bind(source.identity()).bind(&key).bind(&key).bind(&run_id).execute(&mut *tx).await.map_err(common::db_error)?;
            }
        }
        for (sid, parent) in &report.orphan_variants_excluded {
            let key = common::fingerprint(&(sid, parent))?;
            let previous:bool=sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM migration_entity_maps WHERE source_system=? AND source_entity_type='wc_orphan_attribute' AND source_entity_id=?)")
                .bind(source.identity()).bind(&key).fetch_one(&mut *tx).await.map_err(common::db_error)?;
            if !previous {
                sqlx::query("INSERT INTO migration_error_logs (run_id,module,source_entity_id,error_code,message,retryable) VALUES (?,'attributes',?,'ATTRIBUTE_ORPHAN_VARIANT',?,FALSE)")
                    .bind(&run_id).bind(sid.to_string()).bind(format!("Variation excluded: parent source product {parent} absent; source_system={}",source.identity()))
                    .execute(&mut *tx).await.map_err(common::db_error)?;
                sqlx::query("INSERT INTO migration_entity_maps (source_system,source_entity_type,source_entity_id,target_entity_type,target_entity_id,source_fingerprint,run_id) VALUES (?,'wc_orphan_attribute',?,'excluded',0,?,?)")
                    .bind(source.identity()).bind(&key).bind(&key).bind(&run_id).execute(&mut *tx).await.map_err(common::db_error)?;
            }
        }
    }
    let counts = [
        &report.definitions,
        &report.values,
        &report.product_assignments,
        &report.allowed_values,
        &report.variant_selections,
    ];
    if counts
        .iter()
        .any(|c| c.checked != c.inserted + c.existing + c.pending)
    {
        return Err("attributes reconciliation failed".into());
    }
    let checked = counts.iter().map(|c| c.checked).sum();
    let inserted = counts.iter().map(|c| c.inserted).sum();
    let existing = counts.iter().map(|c| c.existing).sum();
    if confirm {
        tx.commit().await
    } else {
        tx.rollback().await
    }
    .map_err(common::db_error)?;
    Ok(MigrationReport {
        run_id,
        module: "attributes".into(),
        checked,
        inserted,
        existing,
        skipped: report.orphan_variants_excluded.len() as u64,
        attributes: Some(report),
        ..Default::default()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Validate the real dump on an explicitly configured disposable source, never application .env.
    /// Kiểm tra dump thật trong nguồn tạm chỉ định rõ, không dùng .env ứng dụng.
    #[tokio::test]
    #[ignore = "requires disposable wp_snapshot and ATTRIBUTE_DUMP_TEST_PORT"]
    async fn dump_plan_validation() {
        let port = std::env::var("ATTRIBUTE_DUMP_TEST_PORT")
            .unwrap()
            .parse()
            .unwrap();
        let source = WordPressSource::connect(super::super::super::source::WordPressSourceConfig {
            host: "127.0.0.1".into(),
            port,
            database: "wp_snapshot".into(),
            user: "cms_test".into(),
            password: "cms-test-only".into(),
            prefix: "shop_".into(),
        })
        .await
        .unwrap();
        let (plan, _) = load(&source).await.unwrap();
        assert!(
            plan.report
                .warnings
                .iter()
                .any(|w| w.contains("variation 1058 explicit selection"))
        );
        println!(
            "Validated {} attribute records from real dump",
            plan.records.len()
        );
    }

    /// Never confuse missing fields with an explicit wildcard or merge global/local ownership.
    /// Không nhầm trường thiếu với wildcard hay gộp scope global/local.
    #[test]
    fn strict_serialized_and_scoped_selection() {
        assert!(array("O:1:\"X\":0:{}").is_err());
        assert!(
            flag(
                &BTreeMap::from([("is_taxonomy".into(), Value::Text("2".into()))]),
                "is_taxonomy"
            )
            .is_err()
        );
        let mut plan = Plan::default();
        let a = plan
            .add(
                "product_attributes",
                "test",
                &1,
                vec![
                    ("attribute_id", Field::Int(1)),
                    ("name", Field::Text("Fort 120gsm".into())),
                ],
                vec![0],
                true,
            )
            .unwrap();
        let b = plan
            .add(
                "product_attributes",
                "test",
                &2,
                vec![
                    ("attribute_id", Field::Int(2)),
                    ("name", Field::Text("Fort 120gsm".into())),
                ],
                vec![0],
                true,
            )
            .unwrap();
        let allowed = BTreeMap::from([("fort-120gsm".into(), a)]);
        assert_eq!(selected_value(&plan, &allowed, "Fort 120gsm").unwrap(), a);
        assert!(
            selected_value(&plan, &allowed, "unknown")
                .unwrap_err()
                .contains("source relationship is missing")
        );
        let ambiguous = BTreeMap::from([("one".into(), a), ("two".into(), b)]);
        assert!(selected_value(&plan, &ambiguous, "Fort 120gsm").is_err());
        assert_eq!(selected_value(&plan, &ambiguous, "two").unwrap(), b);
        assert!(super::super::MigrationModule::parse("attributes").is_ok());
    }

    /// Missing variation rows use any only inside a declared attribute with allowed values.
    /// Key thiếu thành any chỉ trong thuộc tính cha đã khai báo và có allowed values.
    #[test]
    fn missing_selection_is_scoped_wildcard() {
        let raw = r#"a:1:{s:4:"size";a:6:{s:4:"name";s:4:"Size";s:5:"value";s:5:"Small";s:8:"position";i:0;s:10:"is_visible";i:1;s:12:"is_variation";i:1;s:11:"is_taxonomy";i:0;}}"#;
        let mut posts = vec![
            Post {
                id: 10,
                parent: 0,
                kind: "product".into(),
                meta: BTreeMap::from([("_product_attributes".into(), raw.into())]),
                terms: vec![],
            },
            Post {
                id: 1020,
                parent: 10,
                kind: "product_variation".into(),
                meta: BTreeMap::new(),
                terms: vec![],
            },
        ];
        let mut plan = Plan::default();
        build_products(
            &mut plan,
            &posts,
            &mut BTreeMap::new(),
            &BTreeMap::new(),
            "test-site",
        )
        .unwrap();
        assert_eq!(plan.report.any_selections, 1);
        assert!(
            plan.report.warnings[0].contains("variation 1020: missing attribute selection size")
        );
        let selection = plan
            .records
            .iter()
            .find(|r| r.kind == "wc_variant_attribute")
            .unwrap();
        assert!(
            selection
                .fields
                .iter()
                .any(|(key, value)| *key == "attribute_value_id" && matches!(value, Field::Null))
        );
        assert!(
            selection
                .fields
                .iter()
                .any(|(key, value)| *key == "selection_mode"
                    && matches!(value,Field::Text(v) if v=="any"))
        );
        posts[1]
            .meta
            .insert("attribute_size".into(), "Unknown".into());
        assert!(
            build_products(
                &mut Plan::default(),
                &posts,
                &mut BTreeMap::new(),
                &BTreeMap::new(),
                "test-site"
            )
            .is_err()
        );
        posts[0].meta.clear();
        let mut legacy_plan = Plan::default();
        build_products(
            &mut legacy_plan,
            &posts,
            &mut BTreeMap::new(),
            &BTreeMap::new(),
            "test-site",
        )
        .unwrap();
        assert!(
            legacy_plan
                .report
                .warnings
                .iter()
                .any(|w| w.contains("stale key attribute_size"))
        );
        assert!(
            !legacy_plan
                .records
                .iter()
                .any(|r| r.kind == "wc_variant_attribute")
        );
    }

    /// Reproduce 18 definitions plus 408 values; preflight must reconcile all 426 records.
    /// Tái hiện 18 cha và 408 con; preflight phải đối soát đủ 426 dòng.
    #[test]
    fn catalog_preflight_counts() {
        let mut report = AttributeReport::default();
        for _ in 0..18 {
            count_record(&mut report, "wc_attribute", "product_attributes", false).unwrap();
        }
        for _ in 0..408 {
            count_record(
                &mut report,
                "wc_attribute_value",
                "product_attributes",
                false,
            )
            .unwrap();
        }
        assert_eq!(
            (report.definitions.checked, report.definitions.pending),
            (18, 18)
        );
        assert_eq!((report.values.checked, report.values.pending), (408, 408));
        assert_eq!(report.definitions.inserted + report.values.inserted, 0);
        assert_eq!(report.definitions.checked + report.values.checked, 426);
        assert!(!report.ready_to_confirm);
    }

    /// Never use zero as a fake parent ID or treat a pending parent as a mapped value.
    /// Không dùng ID cha giả bằng 0 hoặc coi cha pending là đã có mapping.
    #[test]
    fn unresolved_reference_is_not_an_id() {
        assert!(comparison_value(&Field::Ref(0), &[None]).is_err());
        assert!(comparison_value(&Field::Ref(2), &[]).is_err());
        assert_eq!(
            comparison_value(&Field::Ref(0), &[Some(42)]).unwrap(),
            Some("42".into())
        );
        assert_eq!(comparison_value(&Field::Null, &[]).unwrap(), None);
    }
}
