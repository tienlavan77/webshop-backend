//! Product attribute definitions, values and parent/variant assignment APIs with relational validation.
use crate::shared::http::Payload;
use crate::{
    app_state::AppState,
    modules::{
        accounts::{
            dto::{Page, PageInfo, Pagination},
            repository::decode,
            service::permission,
        },
        auth::middleware::{AuthenticatedUser, authenticate_with_app_state},
    },
    shared::error::AppError,
};
use axum::{
    Extension, Json, Router,
    extract::{Path, Query, State},
    http::StatusCode,
    middleware,
    routing::get,
};
use serde::Deserialize;
use serde_json::{Value, json};
use sqlx::{MySqlConnection, MySqlPool, Row};

/// An attribute may be global or scoped to exactly one product.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Attribute {
    pub code: String,
    pub name: String,
    pub slug: Option<String>,
    pub description: Option<String>,
    pub input_type: Option<String>,
    pub sort_by: Option<String>,
    pub is_public: Option<bool>,
    pub status: Option<String>,
    pub scope_product_id: Option<String>,
}
/// Unified CRUD payload for either a parent attribute or a child value.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NodeInput {
    pub parent_id: Option<String>,
    pub code: Option<String>,
    pub name: String,
    pub slug: String,
    pub description: String,
    pub input_type: Option<String>,
    pub sort_by: Option<String>,
    pub sort_order: Option<i32>,
    pub is_public: Option<bool>,
    pub is_variation: Option<bool>,
    pub status: Option<String>,
    pub scope_product_id: Option<String>,
}
/// Child values belong to one immutable parent attribute.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Child {
    pub name: String,
    pub slug: String,
    pub description: String,
    pub sort_order: Option<i32>,
    pub status: Option<String>,
}
/// One product assignment declares its allowed children and optional default.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Assignment {
    pub attribute_id: String,
    pub sort_order: Option<i32>,
    pub is_visible: Option<bool>,
    pub is_variation: Option<bool>,
    pub value_ids: Vec<String>,
    pub default_value_id: Option<String>,
}
/// Product assignment replacement is atomic across the complete relation set.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Assignments {
    pub attributes: Vec<Assignment>,
}
/// A variation selects an exact child or explicitly allows any configured parent value.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Selection {
    pub attribute_id: String,
    pub selection_mode: String,
    pub value_id: Option<String>,
}
/// Variant selections must cover every parent variation attribute.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Selections {
    pub attributes: Vec<Selection>,
}
/// Attribute collection filters support paging plus an optional parent node.
#[derive(Deserialize, Default)]
#[serde(deny_unknown_fields)]
pub struct AttributeListQuery {
    pub page: Option<u64>,
    pub per_page: Option<u64>,
    pub parent_id: Option<String>,
}
/// Fixed safe definition projection excludes obsolete generic metadata fields.
const ATTRIBUTE: &str = "JSON_OBJECT('id',CAST(a.id AS CHAR),'parent_id',CAST(a.parent_id AS CHAR),'code',a.code,'name',a.name,'slug',a.slug,'description',a.description,'input_type',a.input_type,'is_public',a.is_public=1,'is_variation',a.is_variation=1,'status',a.status,'scope_product_id',CAST(a.scope_product_id AS CHAR),'children_count',(SELECT COUNT(*) FROM product_attributes child WHERE child.parent_id=a.id))";
/// Child projection retains its parent identity and ordering.
const CHILD: &str = "JSON_OBJECT('id',CAST(id AS CHAR),'parent_id',CAST(parent_id AS CHAR),'name',name,'slug',slug,'description',COALESCE(description,''),'sort_order',sort_order,'status',status)";

/// Mount product attribute administration only for shop profiles.
pub fn routes(state: AppState) -> Router<AppState> {
    Router::new()
        .route("/api/admin/attributes", get(list).post(create))
        .route(
            "/api/admin/attributes/{id}",
            get(detail).put(replace).delete(delete),
        )
        .route(
            "/api/admin/products/{id}/attributes",
            get(product_attributes).put(assign_product),
        )
        .route(
            "/api/admin/products/{id}/variants/{variant}/attributes",
            get(variant_attributes).put(assign_variant),
        )
        .route_layer(middleware::from_fn_with_state(
            state,
            authenticate_with_app_state,
        ))
}
/// Parse positive string identifiers used in all assignment payloads.
fn id(value: &str) -> Result<u64, AppError> {
    value
        .parse::<u64>()
        .ok()
        .filter(|id| *id > 0)
        .ok_or_else(|| AppError::BadRequest("Expected positive ID string".into()))
}
/// Serialize definition and relation writers, then lock product rows in a consistent order.
async fn guard(connection: &mut MySqlConnection) -> Result<(), AppError> {
    sqlx::query("SELECT id FROM roles WHERE role_key='admin' FOR UPDATE")
        .fetch_one(connection)
        .await?;
    Ok(())
}
/// Lock an existing product for nested attribute changes.
async fn product(connection: &mut MySqlConnection, id: u64) -> Result<(), AppError> {
    let found: Option<u64> =
        sqlx::query_scalar("SELECT id FROM products WHERE id=? AND deleted_at IS NULL FOR UPDATE")
            .bind(id)
            .fetch_optional(connection)
            .await?;
    found.ok_or(AppError::NotFound).map(|_| ())
}
/// Validate user-facing names/slugs and active/inactive state.
fn validate(name: &str, slug: &str, status: Option<&str>) -> Result<(), AppError> {
    if name.trim().is_empty()
        || name.chars().count() > 200
        || slug.is_empty()
        || slug.chars().count() > 200
        || slug
            .chars()
            .any(|c| c.is_control() || c.is_whitespace() || matches!(c, '/' | '?' | '#'))
        || status.is_some_and(|s| !matches!(s, "active" | "inactive"))
    {
        return Err(AppError::BadRequest(
            "Invalid attribute/value metadata".into(),
        ));
    }
    Ok(())
}
/// Read one attribute definition through the fixed projection.
async fn read(pool: &MySqlPool, id: u64) -> Result<Value, AppError> {
    let text: Option<String> = sqlx::query_scalar(&format!(
        "SELECT {ATTRIBUTE} FROM product_attributes a WHERE a.id=? AND a.parent_id IS NULL"
    ))
    .bind(id)
    .fetch_optional(pool)
    .await?;
    decode(text.ok_or(AppError::NotFound)?)
}
/// Read one child only under its declared attribute parent.
async fn read_value(pool: &MySqlPool, attribute: u64, id: u64) -> Result<Value, AppError> {
    let text: Option<String> = sqlx::query_scalar(&format!(
        "SELECT {CHILD} FROM product_attributes WHERE id=? AND parent_id=?"
    ))
    .bind(id)
    .bind(attribute)
    .fetch_optional(pool)
    .await?;
    decode(text.ok_or(AppError::NotFound)?)
}
/// Create/replace a definition while retaining immutable scope and code once it has assignments.
async fn write(
    pool: &MySqlPool,
    existing: Option<u64>,
    input: Attribute,
) -> Result<Value, AppError> {
    validate(&input.name, &input.code, input.status.as_deref())?;
    if input.description.as_ref().is_some_and(|s| s.len() > 65535) {
        return Err(AppError::BadRequest("Description too long".into()));
    }
    if let Some(slug) = input.slug.as_deref() {
        validate(&input.name, slug, input.status.as_deref())?;
    }
    let slug = input.slug.as_deref().unwrap_or(&input.code);
    let kind = input.input_type.as_deref().unwrap_or("select");
    if !matches!(kind, "select" | "text" | "color") {
        return Err(AppError::BadRequest("Invalid input_type".into()));
    }
    let sort = input.sort_by.as_deref().unwrap_or("menu_order");
    if !matches!(sort, "menu_order" | "name" | "name_num" | "id") {
        return Err(AppError::BadRequest("Invalid sort_by".into()));
    }
    let scope = input.scope_product_id.as_deref().map(id).transpose()?;
    let mut tx = pool.begin().await?;
    guard(&mut tx).await?;
    if let Some(scope) = scope {
        product(&mut tx, scope).await?
    }
    let result = if let Some(existing) = existing {
        let row = sqlx::query(
            "SELECT slug,scope_product_id,parent_id FROM product_attributes WHERE id=? FOR UPDATE",
        )
        .bind(existing)
        .fetch_optional(&mut *tx)
        .await?
        .ok_or(AppError::NotFound)?;
        if row.try_get::<Option<String>, _>("slug")?.as_deref() != Some(slug)
            || row.try_get::<Option<u64>, _>("parent_id")? != None
            || row.try_get::<Option<u64>, _>("scope_product_id")? != scope
        {
            return Err(AppError::Conflict(
                "Attribute code and scope are immutable".into(),
            ));
        }
        sqlx::query(
            "UPDATE product_attributes SET name=?,slug=?,description=?,input_type=?,sort_by=?,is_public=?,status=? WHERE id=?",
        )
        .bind(input.name)
        .bind(slug)
        .bind(input.description)
        .bind(kind)
        .bind(sort)
        .bind(input.is_public.unwrap_or(false))
        .bind(input.status.as_deref().unwrap_or("active"))
        .bind(existing)
        .execute(&mut *tx)
        .await?;
        existing
    } else {
        sqlx::query("INSERT INTO product_attributes(parent_id,code,name,slug,description,input_type,sort_by,is_public,is_variation,status,scope_product_id) VALUES(NULL,?,?,?,?, ?,?, ?,FALSE,?,?)").bind(input.code.clone()).bind(input.code.clone()).bind(input.name).bind(slug).bind(input.description).bind(kind).bind(sort).bind(input.is_public.unwrap_or(false)).bind(input.status.as_deref().unwrap_or("active")).bind(scope).execute(&mut *tx).await?.last_insert_id()
    };
    tx.commit().await?;
    read(pool, result).await
}
/// Create/replace one child value without changing its parent attribute.
async fn write_value(
    pool: &MySqlPool,
    attribute: u64,
    existing: Option<u64>,
    input: Child,
) -> Result<Value, AppError> {
    validate(&input.name, &input.slug, input.status.as_deref())?;
    if input.description.len() > 65535 {
        return Err(AppError::BadRequest("Description too long".into()));
    }
    let mut tx = pool.begin().await?;
    guard(&mut tx).await?;
    let found: Option<u64> =
        sqlx::query_scalar("SELECT id FROM product_attributes WHERE id=? FOR UPDATE")
            .bind(attribute)
            .fetch_optional(&mut *tx)
            .await?;
    if found.is_none() {
        return Err(AppError::NotFound);
    }
    let result = if let Some(existing) = existing {
        let found: Option<u64> = sqlx::query_scalar(
            "SELECT id FROM product_attributes WHERE id=? AND parent_id=? FOR UPDATE",
        )
        .bind(existing)
        .bind(attribute)
        .fetch_optional(&mut *tx)
        .await?;
        if found.is_none() {
            return Err(AppError::NotFound);
        }
        sqlx::query("UPDATE product_attributes SET name=?,slug=?,description=?,sort_order=?,status=? WHERE id=? AND parent_id=?").bind(input.name).bind(input.slug).bind(input.description).bind(input.sort_order.unwrap_or(0)).bind(input.status.as_deref().unwrap_or("active")).bind(existing).bind(attribute).execute(&mut *tx).await?;
        existing
    } else {
        sqlx::query("INSERT INTO product_attributes(parent_id,code,name,slug,description,sort_order,is_variation,status,scope_product_id, input_type, sort_by) VALUES(?,?,?, ?,?, ?,FALSE,?,NULL,'select','menu_order')").bind(attribute).bind(format!("child-{}", input.slug)).bind(input.name).bind(input.slug).bind(input.description).bind(input.sort_order.unwrap_or(0)).bind(input.status.as_deref().unwrap_or("active")).execute(&mut *tx).await?.last_insert_id()
    };
    tx.commit().await?;
    read_value(pool, attribute, result).await
}
/// Create or replace one unified attribute-table row, validating its parent shape.
async fn write_node(
    pool: &MySqlPool,
    existing: Option<u64>,
    input: NodeInput,
) -> Result<Value, AppError> {
    if input.name.trim().is_empty() || input.slug.trim().is_empty() {
        return Err(AppError::BadRequest(
            "Attribute name and slug are required".into(),
        ));
    }
    if input.description.len() > 65535 {
        return Err(AppError::BadRequest("Description too long".into()));
    }
    if let Some(parent) = input.parent_id.as_deref() {
        let parent = id(parent)?;
        if existing == Some(parent) {
            return Err(AppError::BadRequest(
                "An attribute cannot parent itself".into(),
            ));
        }
        return write_value(
            pool,
            parent,
            existing,
            Child {
                name: input.name,
                slug: input.slug,
                description: input.description,
                sort_order: input.sort_order,
                status: input.status,
            },
        )
        .await;
    }
    let code = input.code.unwrap_or_else(|| input.slug.clone());
    write(
        pool,
        existing,
        Attribute {
            code,
            name: input.name,
            slug: Some(input.slug),
            description: Some(input.description),
            input_type: input.input_type,
            sort_by: input.sort_by,
            is_public: input.is_public,
            status: input.status,
            scope_product_id: input.scope_product_id,
        },
    )
    .await
}
/// Read parent assignments including allowed values and defaults from their normalized relation tables.
async fn assignments(pool: &MySqlPool, product: u64) -> Result<Value, AppError> {
    let found: Option<u64> = sqlx::query_scalar("SELECT id FROM products WHERE id=?")
        .bind(product)
        .fetch_optional(pool)
        .await?;
    if found.is_none() {
        return Err(AppError::NotFound);
    }
    let rows=sqlx::query("SELECT id,attribute_id,sort_order,is_visible,is_variation FROM product_attribute_assignments WHERE product_id=? ORDER BY sort_order,id").bind(product).fetch_all(pool).await?;
    let mut items = Vec::new();
    for row in rows {
        let assignment: u64 = row.try_get("id")?;
        let values=sqlx::query("SELECT attribute_value_id,is_default FROM product_attribute_value_assignments WHERE product_attribute_assignment_id=? ORDER BY attribute_value_id").bind(assignment).fetch_all(pool).await?;
        let ids = values
            .iter()
            .map(|v| {
                v.try_get::<u64, _>("attribute_value_id")
                    .map(|id| id.to_string())
            })
            .collect::<Result<Vec<_>, _>>()?;
        let default = values
            .iter()
            .find(|v| v.get::<bool, _>("is_default"))
            .map(|v| v.get::<u64, _>("attribute_value_id").to_string());
        items.push(json!({"attribute_id":row.try_get::<u64,_>("attribute_id")?.to_string(),"sort_order":row.try_get::<i32,_>("sort_order")?,"is_visible":row.try_get::<bool,_>("is_visible")?,"is_variation":row.try_get::<bool,_>("is_variation")?,"value_ids":ids,"default_value_id":default}));
    }
    Ok(json!({"attributes":items}))
}
/// Replace parent assignments only if existing variant selections remain valid.
async fn replace_assignments(
    pool: &MySqlPool,
    product_id: u64,
    input: Assignments,
) -> Result<Value, AppError> {
    if input.attributes.len() > 100 {
        return Err(AppError::BadRequest("Too many attributes".into()));
    }
    let mut tx = pool.begin().await?;
    guard(&mut tx).await?;
    product(&mut tx, product_id).await?;
    let mut seen = std::collections::BTreeSet::new();
    let mut allowed = std::collections::BTreeMap::new();
    for assignment in &input.attributes {
        let attribute = id(&assignment.attribute_id)?;
        if !seen.insert(attribute) {
            return Err(AppError::BadRequest("Duplicate attribute".into()));
        }
        let row = sqlx::query(
            "SELECT scope_product_id,status FROM product_attributes WHERE id=? FOR UPDATE",
        )
        .bind(attribute)
        .fetch_optional(&mut *tx)
        .await?
        .ok_or_else(|| AppError::BadRequest("Unknown attribute".into()))?;
        if row
            .try_get::<Option<u64>, _>("scope_product_id")?
            .is_some_and(|scope| scope != product_id)
            || row.try_get::<String, _>("status")? != "active"
        {
            return Err(AppError::BadRequest(
                "Attribute outside product scope or inactive".into(),
            ));
        }
        if assignment.value_ids.len() > 500 {
            return Err(AppError::BadRequest("Too many values".into()));
        }
        let mut values = std::collections::BTreeSet::new();
        for value in &assignment.value_ids {
            let value = id(value)?;
            if !values.insert(value) {
                return Err(AppError::BadRequest("Duplicate value".into()));
            }
            let found:Option<u64>=sqlx::query_scalar("SELECT id FROM product_attributes WHERE id=? AND parent_id=? AND status='active' FOR UPDATE").bind(value).bind(attribute).fetch_optional(&mut *tx).await?;
            if found.is_none() {
                return Err(AppError::BadRequest(
                    "Value does not belong to attribute".into(),
                ));
            }
        }
        if assignment
            .default_value_id
            .as_deref()
            .map(id)
            .transpose()?
            .is_some_and(|default| !values.contains(&default))
        {
            return Err(AppError::BadRequest(
                "Default must belong to allowed values".into(),
            ));
        }
        if assignment.is_variation.unwrap_or(false) && values.is_empty() {
            return Err(AppError::BadRequest(
                "Variation attribute needs allowed values".into(),
            ));
        }
        allowed.insert(
            attribute,
            (assignment.is_variation.unwrap_or(false), values),
        );
    }
    let current=sqlx::query("SELECT s.attribute_id,s.attribute_value_id,s.selection_mode FROM product_variant_attribute_values s JOIN product_variants v ON v.id=s.product_variant_id WHERE v.product_id=? FOR UPDATE").bind(product_id).fetch_all(&mut *tx).await?;
    for row in current {
        let attribute: u64 = row.try_get("attribute_id")?;
        let value: Option<u64> = row.try_get("attribute_value_id")?;
        let Some((variation, values)) = allowed.get(&attribute) else {
            return Err(AppError::Conflict("Attribute is used by variants".into()));
        };
        if !variation || value.is_some_and(|id| !values.contains(&id)) {
            return Err(AppError::Conflict(
                "Existing variant selection would become invalid".into(),
            ));
        }
    }
    let published: bool = sqlx::query_scalar("SELECT status='published' FROM products WHERE id=?")
        .bind(product_id)
        .fetch_one(&mut *tx)
        .await?;
    if published {
        let required = allowed.values().filter(|(variation, _)| *variation).count();
        let variants:Vec<u64>=sqlx::query_scalar("SELECT id FROM product_variants WHERE product_id=? AND status='active' ORDER BY id FOR UPDATE").bind(product_id).fetch_all(&mut *tx).await?;
        for variant in variants {
            let ids:Vec<u64>=sqlx::query_scalar("SELECT attribute_id FROM product_variant_attribute_values WHERE product_variant_id=?").bind(variant).fetch_all(&mut *tx).await?;
            if ids.len() != required {
                return Err(AppError::Conflict("Changing variation assignments would invalidate a published variant; unpublish first".into()));
            }
        }
    }
    sqlx::query("DELETE FROM product_attribute_assignments WHERE product_id=?")
        .bind(product_id)
        .execute(&mut *tx)
        .await?;
    for assignment in input.attributes {
        let attribute = id(&assignment.attribute_id)?;
        let assignment_id=sqlx::query("INSERT INTO product_attribute_assignments(product_id,attribute_id,sort_order,is_visible,is_variation) VALUES(?,?,?,?,?)").bind(product_id).bind(attribute).bind(assignment.sort_order.unwrap_or(0)).bind(assignment.is_visible.unwrap_or(true)).bind(assignment.is_variation.unwrap_or(false)).execute(&mut *tx).await?.last_insert_id();
        for value in assignment.value_ids {
            let value_id = id(&value)?;
            sqlx::query("INSERT INTO product_attribute_value_assignments(product_attribute_assignment_id,attribute_value_id,is_default) VALUES(?,?,?)").bind(assignment_id).bind(value_id).bind(assignment.default_value_id.as_deref()==Some(value.as_str())).execute(&mut *tx).await?;
        }
    }
    tx.commit().await?;
    assignments(pool, product_id).await
}
/// Read exact/any variant selections scoped to the specified parent product.
async fn selections(pool: &MySqlPool, product: u64, variant: u64) -> Result<Value, AppError> {
    let found: Option<u64> =
        sqlx::query_scalar("SELECT id FROM product_variants WHERE id=? AND product_id=?")
            .bind(variant)
            .bind(product)
            .fetch_optional(pool)
            .await?;
    if found.is_none() {
        return Err(AppError::NotFound);
    }
    let rows:Vec<String>=sqlx::query_scalar("SELECT JSON_OBJECT('attribute_id',CAST(attribute_id AS CHAR),'value_id',CAST(attribute_value_id AS CHAR),'selection_mode',selection_mode) FROM product_variant_attribute_values WHERE product_variant_id=? ORDER BY attribute_id").bind(variant).fetch_all(pool).await?;
    Ok(json!({"attributes":rows.into_iter().map(decode).collect::<Result<Vec<_>,_>>()?}))
}
/// Replace all selections after verifying every declared variation attribute and allowed child ownership.
async fn replace_selections(
    pool: &MySqlPool,
    product_id: u64,
    variant: u64,
    input: Selections,
) -> Result<Value, AppError> {
    if input.attributes.len() > 100 {
        return Err(AppError::BadRequest("Too many selections".into()));
    }
    let mut tx = pool.begin().await?;
    guard(&mut tx).await?;
    product(&mut tx, product_id).await?;
    let found: Option<u64> = sqlx::query_scalar(
        "SELECT id FROM product_variants WHERE id=? AND product_id=? FOR UPDATE",
    )
    .bind(variant)
    .bind(product_id)
    .fetch_optional(&mut *tx)
    .await?;
    if found.is_none() {
        return Err(AppError::NotFound);
    }
    let expected:Vec<u64>=sqlx::query_scalar("SELECT attribute_id FROM product_attribute_assignments WHERE product_id=? AND is_variation=TRUE ORDER BY attribute_id").bind(product_id).fetch_all(&mut *tx).await?;
    let mut seen = std::collections::BTreeSet::new();
    for selection in &input.attributes {
        let attribute = id(&selection.attribute_id)?;
        if !seen.insert(attribute) || !expected.contains(&attribute) {
            return Err(AppError::BadRequest(
                "Duplicate/undeclared variant attribute".into(),
            ));
        }
        match selection.selection_mode.as_str() {
            "any" if selection.value_id.is_none() => (),
            "exact" => {
                let value = id(selection.value_id.as_deref().ok_or_else(|| {
                    AppError::BadRequest("Exact selection needs value_id".into())
                })?)?;
                let found:Option<u64>=sqlx::query_scalar("SELECT v.attribute_value_id FROM product_attribute_value_assignments v JOIN product_attribute_assignments a ON a.id=v.product_attribute_assignment_id JOIN product_attributes av ON av.id=v.attribute_value_id AND av.parent_id=a.attribute_id WHERE a.product_id=? AND a.attribute_id=? AND v.attribute_value_id=? AND av.status='active' FOR UPDATE").bind(product_id).bind(attribute).bind(value).fetch_optional(&mut *tx).await?;
                if found.is_none() {
                    return Err(AppError::BadRequest(
                        "Selection is outside parent allowed values".into(),
                    ));
                }
            }
            _ => {
                return Err(AppError::BadRequest(
                    "Selection must be exact with value_id or any without value_id".into(),
                ));
            }
        }
    }
    if seen.len() != expected.len() {
        return Err(AppError::BadRequest(
            "Every parent variation attribute requires a selection".into(),
        ));
    }
    sqlx::query("DELETE FROM product_variant_attribute_values WHERE product_variant_id=?")
        .bind(variant)
        .execute(&mut *tx)
        .await?;
    for selection in input.attributes {
        sqlx::query("INSERT INTO product_variant_attribute_values(product_variant_id,attribute_id,attribute_value_id,selection_mode) VALUES(?,?,?,?)").bind(variant).bind(id(&selection.attribute_id)?).bind(selection.value_id.as_deref().map(id).transpose()?).bind(selection.selection_mode).execute(&mut *tx).await?;
    }
    tx.commit().await?;
    selections(pool, product_id, variant).await
}

/// List all attribute definitions using stable, bounded pages.
async fn list(
    State(state): State<AppState>,
    Extension(actor): Extension<AuthenticatedUser>,
    Query(query): Query<AttributeListQuery>,
) -> Result<Json<Page>, AppError> {
    permission(&state.db, &actor, "products.view").await?;
    let page = Pagination {
        page: query.page,
        per_page: query.per_page,
    };
    let (page, size, offset) = page.bounds()?;
    let parent = query.parent_id.as_deref().map(id).transpose()?;
    let (total, rows) = if let Some(parent) = parent {
        let parent_exists: Option<u64> = sqlx::query_scalar(
            "SELECT id FROM product_attributes WHERE id=? AND parent_id IS NULL",
        )
        .bind(parent)
        .fetch_optional(&state.db)
        .await?;
        if parent_exists.is_none() {
            return Err(AppError::NotFound);
        }
        let total: i64 =
            sqlx::query_scalar("SELECT COUNT(*) FROM product_attributes WHERE parent_id=?")
                .bind(parent)
                .fetch_one(&state.db)
                .await?;
        let rows: Vec<String> = sqlx::query_scalar(&format!(
            "SELECT {CHILD} FROM product_attributes WHERE parent_id=? ORDER BY sort_order,id LIMIT ? OFFSET ?"
        ))
        .bind(parent)
        .bind(size)
        .bind(offset)
        .fetch_all(&state.db)
        .await?;
        (total, rows)
    } else {
        let total: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM product_attributes a WHERE a.parent_id IS NULL AND NOT EXISTS (SELECT 1 FROM migration_entity_maps m WHERE m.target_entity_type='product_attributes' AND m.target_entity_id=a.id AND m.source_entity_type='wc_local_attribute')",
        )
        .fetch_one(&state.db)
        .await?;
        let rows: Vec<String> = sqlx::query_scalar(&format!(
            "SELECT {ATTRIBUTE} FROM product_attributes a WHERE a.parent_id IS NULL AND NOT EXISTS (SELECT 1 FROM migration_entity_maps m WHERE m.target_entity_type='product_attributes' AND m.target_entity_id=a.id AND m.source_entity_type='wc_local_attribute') ORDER BY a.id LIMIT ? OFFSET ?"
        ))
        .bind(size)
        .bind(offset)
        .fetch_all(&state.db)
        .await?;
        (total, rows)
    };
    Ok(Json(Page {
        items: rows.into_iter().map(decode).collect::<Result<_, _>>()?,
        pagination: PageInfo {
            page,
            per_page: size,
            total: total as u64,
        },
    }))
}
/// List child values for one attribute definition.
async fn values(
    State(state): State<AppState>,
    Extension(actor): Extension<AuthenticatedUser>,
    Path(id): Path<u64>,
    Query(page): Query<Pagination>,
) -> Result<Json<Page>, AppError> {
    permission(&state.db, &actor, "products.view").await?;
    read(&state.db, id).await?;
    let (page, size, offset) = page.bounds()?;
    let total: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM product_attributes WHERE parent_id=?")
            .bind(id)
            .fetch_one(&state.db)
            .await?;
    let rows:Vec<String>=sqlx::query_scalar(&format!("SELECT {CHILD} FROM product_attributes WHERE parent_id=? ORDER BY sort_order,id LIMIT ? OFFSET ?")).bind(id).bind(size).bind(offset).fetch_all(&state.db).await?;
    Ok(Json(Page {
        items: rows.into_iter().map(decode).collect::<Result<_, _>>()?,
        pagination: PageInfo {
            page,
            per_page: size,
            total: total as u64,
        },
    }))
}
/// Delete only unreferenced definitions/values; FK relations must never disappear implicitly.
async fn remove(pool: &MySqlPool, attribute: u64, value: Option<u64>) -> Result<(), AppError> {
    let mut tx = pool.begin().await?;
    guard(&mut tx).await?;
    let exists: Option<u64> =
        sqlx::query_scalar("SELECT id FROM product_attributes WHERE id=? FOR UPDATE")
            .bind(attribute)
            .fetch_optional(&mut *tx)
            .await?;
    if exists.is_none() {
        return Err(AppError::NotFound);
    }
    if let Some(value) = value {
        let exists: Option<u64> = sqlx::query_scalar(
            "SELECT id FROM product_attributes WHERE id=? AND parent_id=? FOR UPDATE",
        )
        .bind(value)
        .bind(attribute)
        .fetch_optional(&mut *tx)
        .await?;
        if exists.is_none() {
            return Err(AppError::NotFound);
        }
        let used:i64=sqlx::query_scalar("SELECT (SELECT COUNT(*) FROM product_attribute_value_assignments WHERE attribute_value_id=?)+(SELECT COUNT(*) FROM product_variant_attribute_values WHERE attribute_value_id=?)").bind(value).bind(value).fetch_one(&mut *tx).await?;
        if used != 0 {
            return Err(AppError::Conflict(
                "Attribute value is assigned; detach it first".into(),
            ));
        }
        sqlx::query("DELETE FROM product_attributes WHERE id=? AND parent_id=?")
            .bind(value)
            .bind(attribute)
            .execute(&mut *tx)
            .await?;
    } else {
        let used:i64=sqlx::query_scalar("SELECT (SELECT COUNT(*) FROM product_attributes WHERE parent_id=?)+(SELECT COUNT(*) FROM product_attribute_assignments WHERE attribute_id=?)+(SELECT COUNT(*) FROM product_variant_attribute_values WHERE attribute_id=?)").bind(attribute).bind(attribute).bind(attribute).fetch_one(&mut *tx).await?;
        if used != 0 {
            return Err(AppError::Conflict(
                "Attribute has values or assignments; detach them first".into(),
            ));
        }
        sqlx::query("DELETE FROM product_attributes WHERE id=?")
            .bind(attribute)
            .execute(&mut *tx)
            .await?;
    }
    tx.commit().await?;
    Ok(())
}

/// Read one attribute definition.
async fn detail(
    State(state): State<AppState>,
    Extension(actor): Extension<AuthenticatedUser>,
    Path(id): Path<u64>,
) -> Result<Json<Value>, AppError> {
    permission(&state.db, &actor, "products.view").await?;
    Ok(Json(read(&state.db, id).await?))
}

/// Create an attribute definition.
async fn create(
    State(state): State<AppState>,
    Extension(actor): Extension<AuthenticatedUser>,
    Payload(input): Payload<NodeInput>,
) -> Result<Json<Value>, AppError> {
    permission(&state.db, &actor, "products.update").await?;
    Ok(Json(write_node(&state.db, None, input).await?))
}

/// Replace mutable attribute definition fields.
async fn replace(
    State(state): State<AppState>,
    Extension(actor): Extension<AuthenticatedUser>,
    Path(id): Path<u64>,
    Payload(input): Payload<NodeInput>,
) -> Result<Json<Value>, AppError> {
    permission(&state.db, &actor, "products.update").await?;
    Ok(Json(write_node(&state.db, Some(id), input).await?))
}

/// Delete an unassigned attribute without cascading business relations.
async fn delete(
    State(state): State<AppState>,
    Extension(actor): Extension<AuthenticatedUser>,
    Path(id): Path<u64>,
) -> Result<StatusCode, AppError> {
    permission(&state.db, &actor, "products.update").await?;
    remove(&state.db, id, None).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// Read a child only under its parent attribute.
async fn value(
    State(state): State<AppState>,
    Extension(actor): Extension<AuthenticatedUser>,
    Path((attribute, id)): Path<(u64, u64)>,
) -> Result<Json<Value>, AppError> {
    permission(&state.db, &actor, "products.view").await?;
    Ok(Json(read_value(&state.db, attribute, id).await?))
}

/// Create a child of the given attribute.
async fn create_value(
    State(state): State<AppState>,
    Extension(actor): Extension<AuthenticatedUser>,
    Path(id): Path<u64>,
    Payload(input): Payload<Child>,
) -> Result<Json<Value>, AppError> {
    permission(&state.db, &actor, "products.update").await?;
    Ok(Json(write_value(&state.db, id, None, input).await?))
}

/// Replace a child under its immutable parent.
async fn replace_value(
    State(state): State<AppState>,
    Extension(actor): Extension<AuthenticatedUser>,
    Path((attribute, id)): Path<(u64, u64)>,
    Payload(input): Payload<Child>,
) -> Result<Json<Value>, AppError> {
    permission(&state.db, &actor, "products.update").await?;
    Ok(Json(
        write_value(&state.db, attribute, Some(id), input).await?,
    ))
}

/// Delete only an unassigned child value.
async fn delete_value(
    State(state): State<AppState>,
    Extension(actor): Extension<AuthenticatedUser>,
    Path((attribute, id)): Path<(u64, u64)>,
) -> Result<StatusCode, AppError> {
    permission(&state.db, &actor, "products.update").await?;
    remove(&state.db, attribute, Some(id)).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// Read parent attribute assignments.
async fn product_attributes(
    State(state): State<AppState>,
    Extension(actor): Extension<AuthenticatedUser>,
    Path(id): Path<u64>,
) -> Result<Json<Value>, AppError> {
    permission(&state.db, &actor, "products.view").await?;
    Ok(Json(assignments(&state.db, id).await?))
}

/// Replace parent assignments with validated child/default ownership.
async fn assign_product(
    State(state): State<AppState>,
    Extension(actor): Extension<AuthenticatedUser>,
    Path(id): Path<u64>,
    Payload(input): Payload<Assignments>,
) -> Result<Json<Value>, AppError> {
    permission(&state.db, &actor, "products.update").await?;
    Ok(Json(replace_assignments(&state.db, id, input).await?))
}

/// Read variant exact/any selections under parent ownership.
async fn variant_attributes(
    State(state): State<AppState>,
    Extension(actor): Extension<AuthenticatedUser>,
    Path((id, variant)): Path<(u64, u64)>,
) -> Result<Json<Value>, AppError> {
    permission(&state.db, &actor, "products.view").await?;
    Ok(Json(selections(&state.db, id, variant).await?))
}

/// Replace variant selections atomically.
async fn assign_variant(
    State(state): State<AppState>,
    Extension(actor): Extension<AuthenticatedUser>,
    Path((id, variant)): Path<(u64, u64)>,
    Payload(input): Payload<Selections>,
) -> Result<Json<Value>, AppError> {
    permission(&state.db, &actor, "products.update").await?;
    Ok(Json(
        replace_selections(&state.db, id, variant, input).await?,
    ))
}
