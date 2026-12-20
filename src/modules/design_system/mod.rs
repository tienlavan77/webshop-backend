//! Site-scoped B4 design-system resources: themes, templates, global blocks and patterns.
//! Tài nguyên design system theo site của B4: theme, template, global block và pattern.

use crate::{
    app_state::AppState,
    modules::{
        accounts::service::permission,
        auth::middleware::{AuthenticatedUser, authenticate_with_app_state},
    },
    shared::error::AppError,
};
use axum::{
    Extension, Json, Router,
    extract::{Path, State},
    http::HeaderMap,
    middleware,
    routing::{get, post},
};
use serde::Deserialize;
use serde_json::{Value, json};
use sha2::Digest;
use uuid::Uuid;

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ResourceInput {
    pub site_key: String,
    pub name: String,
    pub content_type: Option<String>,
    #[serde(default)]
    pub document: Value,
    pub expected_version: Option<u64>,
    pub tokens: Option<Value>,
    /// Optional published theme binding for templates.
    pub theme_id: Option<u64>,
}

/// Version observed before a publication transition.
/// Phiên bản đã đọc trước khi chuyển trạng thái xuất bản.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PublishInput {
    pub expected_version: u64,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ApplyInput {
    pub site_key: String,
    pub entity_id: u64,
    pub expected_version: u64,
}

/// Record a design mutation and mark dependent public renders stale atomically.
/// Ghi audit mutation và đánh dấu render phụ thuộc stale trong cùng transaction.
async fn audit(
    tx: &mut sqlx::Transaction<'_, sqlx::MySql>,
    actor: u64,
    action: &str,
    resource_type: &str,
    resource_id: Option<u64>,
    version: Option<u64>,
    idempotency_key: Option<&str>,
) -> Result<(), AppError> {
    sqlx::query("INSERT INTO content_design_audits(site_key,actor_id,action,resource_type,resource_id,resource_version,idempotency_key) VALUES(DATABASE(),?,?,?,?,?,?)")
        .bind(actor).bind(action).bind(resource_type).bind(resource_id).bind(version).bind(idempotency_key)
        .execute(&mut **tx).await?;
    if let Some(id) = resource_id {
        let fingerprint = format!(
            "{:x}",
            sha2::Sha256::digest(
                format!("{}:{}:{}", resource_type, id, version.unwrap_or_default()).as_bytes()
            )
        );
        sqlx::query("INSERT INTO content_render_invalidations(site_key,source_type,source_id,source_version,fingerprint) VALUES(DATABASE(),?,?,?,?) ON DUPLICATE KEY UPDATE status='stale',fingerprint=VALUES(fingerprint),processed_at=NULL")
            .bind(resource_type).bind(id).bind(version).bind(fingerprint).execute(&mut **tx).await?;
    }
    Ok(())
}

/// Mount authenticated B4 design-system CRUD routes.
/// Gắn các route CRUD B4 có xác thực.
pub fn routes(state: AppState) -> Router<AppState> {
    let admin = Router::new()
        .route(
            "/api/admin/content/themes",
            get(list_themes).post(create_theme),
        )
        .route(
            "/api/admin/content/themes/{id}",
            get(detail_theme).put(update_theme).delete(delete_theme),
        )
        .route(
            "/api/admin/content/templates",
            get(list_templates).post(create_template),
        )
        .route(
            "/api/admin/content/templates/{id}",
            get(detail_template)
                .put(update_template)
                .delete(delete_template),
        )
        .route(
            "/api/admin/global/blocks",
            get(list_global).post(create_global),
        )
        .route(
            "/api/admin/global/blocks/{id}",
            get(detail_global).put(update_global).delete(delete_global),
        )
        .route(
            "/api/admin/content/patterns",
            get(list_patterns).post(create_pattern),
        )
        .route(
            "/api/admin/content/patterns/{id}",
            get(detail_pattern)
                .put(update_pattern)
                .delete(delete_pattern),
        )
        .route(
            "/api/admin/content/themes/{id}/publish",
            post(publish_theme),
        )
        .route("/api/admin/content/themes/{id}/preview", get(preview_theme))
        .route(
            "/api/admin/content/themes/{id}/restore",
            post(restore_theme),
        )
        .route(
            "/api/admin/content/themes/{id}/unpublish",
            post(unpublish_theme),
        )
        .route(
            "/api/admin/content/templates/{id}/publish",
            post(publish_template),
        )
        .route(
            "/api/admin/content/templates/{id}/preview",
            get(preview_template),
        )
        .route(
            "/api/admin/content/templates/{id}/restore",
            post(restore_template),
        )
        .route(
            "/api/admin/content/templates/{id}/unpublish",
            post(unpublish_template),
        )
        .route(
            "/api/admin/global/blocks/{id}/publish",
            post(publish_global),
        )
        .route("/api/admin/global/blocks/{id}/preview", get(preview_global))
        .route(
            "/api/admin/global/blocks/{id}/restore",
            post(restore_global),
        )
        .route(
            "/api/admin/global/blocks/{id}/unpublish",
            post(unpublish_global),
        )
        .route(
            "/api/admin/content/patterns/{id}/apply",
            post(apply_pattern),
        )
        .route(
            "/api/admin/content/patterns/{id}/publish",
            post(publish_pattern),
        )
        .route(
            "/api/admin/content/patterns/{id}/preview",
            get(preview_pattern),
        )
        .route(
            "/api/admin/content/patterns/{id}/restore",
            post(restore_pattern),
        )
        .route(
            "/api/admin/content/patterns/{id}/unpublish",
            post(unpublish_pattern),
        )
        .route(
            "/api/admin/global/blocks/{id}/dependencies",
            get(global_dependencies),
        )
        .route_layer(middleware::from_fn_with_state(
            state,
            authenticate_with_app_state,
        ));
    let public = Router::new().route("/api/content/render/{entity_type}/{id}", get(public_render));
    Router::new().merge(public).merge(admin)
}

/// Render only the published content revision selected by the publication pointer.
/// Chỉ render revision public được publication pointer chọn, không làm lộ draft.
async fn public_render(
    State(state): State<AppState>,
    Path((entity_type, id)): Path<(String, u64)>,
) -> Result<Json<Value>, AppError> {
    let published: Option<(u64, u64, Option<String>, Option<String>, Option<String>)> = sqlx::query_as(
        "SELECT c.id,c.version,c.body,c.blocks,c.body_format FROM contents c JOIN content_publications p ON p.content_id=c.id AND p.language_code=c.language_code WHERE p.entity_type=? AND p.relation_id=? AND p.language_code='vi' AND p.published_version=c.version AND c.entity_type=p.entity_type",
    ).bind(&entity_type).bind(id).fetch_optional(&state.db).await?;
    let (content_id, version, body, blocks, format) = published.ok_or(AppError::NotFound)?;
    let html = if format.as_deref() == Some("blocks") {
        let raw = blocks.ok_or_else(|| {
            AppError::InternalServerError("Published block document missing".into())
        })?;
        let document: crate::modules::content_blocks::Document = serde_json::from_str(&raw)
            .map_err(|_| {
                AppError::InternalServerError("Published block document invalid".into())
            })?;
        let kind = crate::modules::content_blocks::ContentType::parse(&entity_type)
            .unwrap_or(crate::modules::content_blocks::ContentType::Article);
        crate::modules::content_blocks::render(&document, kind)
            .map_err(AppError::InternalServerError)?
    } else {
        body.unwrap_or_default()
    };
    let content_type = if entity_type == "page" {
        "page"
    } else {
        "article"
    };
    let template: Option<(u64, u64, String, Option<u64>)> = sqlx::query_as("SELECT id,version,CAST(document AS CHAR),theme_id FROM content_templates WHERE site_key=DATABASE() AND content_type=? AND status='published' ORDER BY version DESC LIMIT 1")
        .bind(content_type).fetch_optional(&state.db).await?;
    let theme = if let Some((_, _, _, Some(theme_id))) = template {
        sqlx::query_as::<_, (u64, u64, String)>("SELECT id,version,CAST(tokens AS CHAR) FROM content_themes WHERE id=? AND site_key=DATABASE() AND status='published'")
            .bind(theme_id).fetch_optional(&state.db).await?
    } else {
        None
    };
    let mut global_blocks = Vec::<Value>::new();
    let dependency_rows: Vec<(u64, u64, String)> = sqlx::query_as("SELECT target_id,target_version,relation_type FROM content_block_dependencies WHERE site_key=DATABASE() AND source_type='content' AND source_id=? AND source_version=? AND target_type='global_block'")
        .bind(id).bind(version).fetch_all(&state.db).await.unwrap_or_default();
    for (global_id, global_version, relation) in dependency_rows {
        let global: Option<(String, String)> = sqlx::query_as("SELECT CAST(document AS CHAR),status FROM content_global_blocks WHERE id=? AND site_key=DATABASE() AND version=?")
            .bind(global_id).bind(global_version).fetch_optional(&state.db).await?;
        if let Some((document, status)) = global {
            global_blocks.push(json!({"id":global_id,"version":global_version,"status":status,"relation":relation,"document":serde_json::from_str::<Value>(&document).unwrap_or(Value::Null)}));
        }
    }
    Ok(Json(
        json!({"entity_type":entity_type,"entity_id":id,"content_id":content_id,"version":version,"html":html,"template":template.map(|(id,v,doc,theme)| json!({"id":id,"version":v,"document":serde_json::from_str::<Value>(&doc).unwrap_or(Value::Null),"theme_id":theme})),"theme":theme.map(|(id,v,tokens)| json!({"id":id,"version":v,"tokens":serde_json::from_str::<Value>(&tokens).unwrap_or(Value::Null)})),"global_blocks":global_blocks}),
    ))
}

/// Apply a published pattern as a new content revision with fresh block IDs.
/// Áp dụng pattern đã publish thành revision mới với block ID mới.
async fn apply_pattern(
    State(state): State<AppState>,
    Extension(actor): Extension<AuthenticatedUser>,
    Path(id): Path<u64>,
    Json(input): Json<ApplyInput>,
) -> Result<Json<Value>, AppError> {
    allowed(&state, &actor).await?;
    check_site(&state, &input.site_key).await?;
    let pattern: (String, u64, String) = sqlx::query_as("SELECT document,version,content_type FROM content_patterns WHERE id=? AND site_key=DATABASE() AND status='published'").bind(id).fetch_optional(&state.db).await?.ok_or(AppError::NotFound)?;
    let mut document: crate::modules::content_blocks::Document =
        serde_json::from_str(&pattern.0)
            .map_err(|_| AppError::BadRequest("Invalid pattern document".into()))?;
    fn fresh(blocks: &mut [crate::modules::content_blocks::Block]) {
        for block in blocks {
            block.id = Uuid::new_v4().to_string();
            if let Some(children) = block.children.as_mut() {
                fresh(children);
            }
        }
    }
    fresh(&mut document.blocks);
    let kind = crate::modules::content_blocks::ContentType::parse(&pattern.2)
        .ok_or_else(|| AppError::BadRequest("Unsupported pattern content_type".into()))?;
    let report = crate::modules::content_blocks::validate(&document, kind);
    if let Some(issue) = report.errors.first() {
        return Err(AppError::BadRequest(format!(
            "{}: {}",
            issue.code, issue.message
        )));
    }
    let body =
        crate::modules::content_blocks::render(&document, kind).map_err(AppError::BadRequest)?;
    let mut tx = state.db.begin().await?;
    let current:Option<u64>=sqlx::query_scalar("SELECT version FROM contents WHERE entity_type='post' AND relation_id=? AND language_code='vi' AND is_current=1 FOR UPDATE").bind(input.entity_id).fetch_optional(&mut *tx).await?;
    let current = current.unwrap_or(0);
    if current != input.expected_version {
        return Err(AppError::Conflict(format!(
            "Version changed; current_version={current}"
        )));
    }
    sqlx::query("UPDATE contents SET is_current=0 WHERE entity_type='post' AND relation_id=? AND language_code='vi' AND is_current=1").bind(input.entity_id).execute(&mut *tx).await?;
    let next = current + 1;
    let body_hash = format!("{:x}", sha2::Sha256::digest(body.as_bytes()));
    sqlx::query("INSERT INTO contents(entity_type,relation_id,language_code,body,body_format,content_hash,version,is_current,created_by,blocks,blocks_schema_version,rendered_at) VALUES('post',?,'vi',?,'blocks',?,?,1,?,?,?,UTC_TIMESTAMP(3))").bind(input.entity_id).bind(body).bind(body_hash).bind(next).bind(actor.id).bind(serde_json::to_value(&document).map_err(|e|AppError::InternalServerError(e.to_string()))?).bind(document.schema_version).execute(&mut *tx).await?;
    sqlx::query("INSERT INTO content_block_dependencies(site_key,source_type,source_id,source_version,target_type,target_id,target_version,relation_type) VALUES(DATABASE(),'content',?,?, 'pattern',?,?, 'pattern_apply')").bind(input.entity_id).bind(next).bind(id).bind(pattern.1).execute(&mut *tx).await?;
    audit(
        &mut tx,
        actor.id,
        "pattern_apply",
        "content_patterns",
        Some(id),
        Some(pattern.1),
        None,
    )
    .await?;
    tx.commit().await?;
    Ok(Json(
        json!({"entity_id":input.entity_id,"version":next,"pattern_id":id,"status":"draft"}),
    ))
}

/// Return dependency records for a global block without exposing another site.
/// Trả các dependency của global block trong đúng site hiện tại.
async fn global_dependencies(
    State(state): State<AppState>,
    Extension(actor): Extension<AuthenticatedUser>,
    Path(id): Path<u64>,
) -> Result<Json<Vec<Value>>, AppError> {
    allowed(&state, &actor).await?;
    let rows:Vec<Vec<u8>>=sqlx::query_scalar("SELECT JSON_OBJECT('source_type',source_type,'source_id',source_id,'source_version',source_version,'target_type',target_type,'target_id',target_id,'target_version',target_version,'relation_type',relation_type) FROM content_block_dependencies WHERE site_key=DATABASE() AND ((source_type='global_block' AND source_id=?) OR (target_type='global_block' AND target_id=?)) ORDER BY id").bind(id).bind(id).fetch_all(&state.db).await?;
    Ok(Json(
        rows.into_iter()
            .map(|v| serde_json::from_slice(&v))
            .collect::<Result<_, _>>()
            .map_err(|e| AppError::InternalServerError(e.to_string()))?,
    ))
}

/// Authorize design resource access using current database permissions.
/// Kiểm tra quyền truy cập resource từ database hiện tại.
async fn allowed(state: &AppState, actor: &AuthenticatedUser) -> Result<(), AppError> {
    permission(&state.db, actor, "cms.articles.manage").await
}
/// Validate bounded resource identity and JSON envelope.
/// Kiểm tra định danh giới hạn và JSON resource.
fn valid(input: &ResourceInput) -> Result<(), AppError> {
    if input.site_key.trim().is_empty()
        || input.site_key.len() > 100
        || input.name.trim().is_empty()
        || input.name.len() > 120
    {
        return Err(AppError::BadRequest("Invalid site_key or name".into()));
    }
    if !input.document.is_object() && input.tokens.as_ref().is_none_or(|v| !v.is_object()) {
        return Err(AppError::BadRequest(
            "Resource JSON must be an object".into(),
        ));
    }
    Ok(())
}
/// Bind resource scope to the selected site database, never a client-selected tenant.
/// Ràng buộc resource với database site đã chọn, không tin scope do client gửi.
async fn check_site(state: &AppState, site: &str) -> Result<(), AppError> {
    let database: String = sqlx::query_scalar("SELECT DATABASE()")
        .fetch_one(&state.db)
        .await?;
    if site != database {
        return Err(AppError::BadRequest(
            "site_key must match the selected database".into(),
        ));
    }
    Ok(())
}

/// Reject recursive global-block references encoded in a document graph.
/// Từ chối tham chiếu global block tạo vòng lặp trong đồ thị document.
fn reject_reference_cycles(
    document: &crate::modules::content_blocks::Document,
) -> Result<(), AppError> {
    fn walk(
        blocks: &[crate::modules::content_blocks::Block],
        stack: &mut Vec<String>,
    ) -> Result<(), AppError> {
        for block in blocks {
            if let Some(value) = block.props.get("global_block_id") {
                let key = value
                    .as_str()
                    .map(str::to_owned)
                    .unwrap_or_else(|| value.to_string());
                if stack.iter().any(|item| item == &key) {
                    return Err(AppError::Conflict(format!(
                        "Global block reference cycle at {key}"
                    )));
                }
                stack.push(key);
                if let Some(children) = &block.children {
                    walk(children, stack)?;
                }
                stack.pop();
            } else if let Some(children) = &block.children {
                walk(children, stack)?;
            }
        }
        Ok(())
    }
    walk(&document.blocks, &mut Vec::new())
}

/// Validate each resource by kind without allowing tokens to bypass document validation.
/// Kiểm tra đúng loại resource, không cho tokens bỏ qua kiểm tra document.
fn valid_resource(input: &ResourceInput, table: &str) -> Result<(), AppError> {
    valid(input)?;
    if table != "content_templates" && input.theme_id.is_some() {
        return Err(AppError::BadRequest(
            "theme_id only allowed for templates".into(),
        ));
    }
    if table == "content_themes" {
        let tokens = input
            .tokens
            .as_ref()
            .and_then(Value::as_object)
            .ok_or_else(|| AppError::BadRequest("tokens object required".into()))?;
        for (group, entries) in tokens {
            if !matches!(
                group.as_str(),
                "colors" | "spacing" | "radius" | "font_sizes" | "container_width" | "breakpoints"
            ) {
                return Err(AppError::BadRequest(format!(
                    "Unsupported token group: {group}"
                )));
            }
            let entries = entries
                .as_object()
                .ok_or_else(|| AppError::BadRequest("Token group must be an object".into()))?;
            for (name, value) in entries {
                if name.is_empty()
                    || name.len() > 64
                    || !name
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
                {
                    return Err(AppError::BadRequest("Invalid token name".into()));
                }
                if group == "colors" {
                    let color = value.as_str().unwrap_or("");
                    if !matches!(color.len(), 4 | 7 | 9)
                        || !color.starts_with('#')
                        || !color[1..].bytes().all(|b| b.is_ascii_hexdigit())
                    {
                        return Err(AppError::BadRequest("Color must be a hex value".into()));
                    }
                } else if !value.as_u64().is_some_and(|number| number <= 4096) {
                    return Err(AppError::BadRequest(
                        "Dimension tokens must be integers from 0 to 4096 pixels".into(),
                    ));
                }
            }
        }
    } else {
        if input.tokens.is_some() {
            return Err(AppError::BadRequest(
                "tokens only allowed for themes".into(),
            ));
        }
        let document: crate::modules::content_blocks::Document =
            serde_json::from_value(input.document.clone()).map_err(|_| {
                AppError::BadRequest("Document does not match content block contract".into())
            })?;
        reject_reference_cycles(&document)?;
        if serde_json::to_vec(&document)
            .map_err(|error| AppError::BadRequest(error.to_string()))?
            .len()
            > 2_000_000
        {
            return Err(AppError::BadRequest("Document exceeds size limit".into()));
        }
        let kind = crate::modules::content_blocks::ContentType::parse(
            input.content_type.as_deref().unwrap_or("article"),
        )
        .ok_or_else(|| AppError::BadRequest("Unsupported content_type".into()))?;
        let report = crate::modules::content_blocks::validate(&document, kind);
        if let Some(issue) = report.errors.first() {
            return Err(AppError::BadRequest(format!(
                "{}: {}",
                issue.code, issue.message
            )));
        }
    }
    Ok(())
}

/// Authorize design resource access using current database permissions.
/// Kiểm tra quyền truy cập resource từ database hiện tại.
async fn list(state: &AppState, table: &str) -> Result<Json<Vec<Value>>, AppError> {
    let sql = format!(
        "SELECT JSON_OBJECT('id',CAST(id AS CHAR),'site_key',site_key,'name',name,'version',version,'status',status) FROM {table} WHERE site_key=DATABASE() ORDER BY id DESC LIMIT 100"
    );
    let rows: Vec<Vec<u8>> = sqlx::query_scalar(&sql).fetch_all(&state.db).await?;
    Ok(Json(
        rows.into_iter()
            .map(|v| serde_json::from_slice(&v))
            .collect::<Result<_, _>>()
            .map_err(|e| AppError::InternalServerError(e.to_string()))?,
    ))
}
/// List authorized resources from the selected site database.
/// Liệt kê resource có quyền trong database site đã chọn.
async fn list_themes(
    State(state): State<AppState>,
    Extension(actor): Extension<AuthenticatedUser>,
) -> Result<Json<Vec<Value>>, AppError> {
    allowed(&state, &actor).await?;
    list(&state, "content_themes").await
}
/// List authorized resources from the selected site database.
/// Liệt kê resource có quyền trong database site đã chọn.
async fn list_templates(
    State(state): State<AppState>,
    Extension(actor): Extension<AuthenticatedUser>,
) -> Result<Json<Vec<Value>>, AppError> {
    allowed(&state, &actor).await?;
    list(&state, "content_templates").await
}
/// List authorized resources from the selected site database.
/// Liệt kê resource có quyền trong database site đã chọn.
async fn list_global(
    State(state): State<AppState>,
    Extension(actor): Extension<AuthenticatedUser>,
) -> Result<Json<Vec<Value>>, AppError> {
    allowed(&state, &actor).await?;
    list(&state, "content_global_blocks").await
}
/// List authorized resources from the selected site database.
/// Liệt kê resource có quyền trong database site đã chọn.
async fn list_patterns(
    State(state): State<AppState>,
    Extension(actor): Extension<AuthenticatedUser>,
) -> Result<Json<Vec<Value>>, AppError> {
    allowed(&state, &actor).await?;
    list(&state, "content_patterns").await
}
/// Read one authorized design resource revision.
/// Đọc một revision resource đã kiểm tra quyền.
async fn detail_theme(
    State(state): State<AppState>,
    Extension(actor): Extension<AuthenticatedUser>,
    Path(id): Path<u64>,
) -> Result<Json<Value>, AppError> {
    detail(&state, &actor, "content_themes", id).await
}
/// Read one authorized design resource revision.
/// Đọc một revision resource đã kiểm tra quyền.
async fn detail_template(
    State(state): State<AppState>,
    Extension(actor): Extension<AuthenticatedUser>,
    Path(id): Path<u64>,
) -> Result<Json<Value>, AppError> {
    detail(&state, &actor, "content_templates", id).await
}
/// Read one authorized design resource revision.
/// Đọc một revision resource đã kiểm tra quyền.
async fn detail_global(
    State(state): State<AppState>,
    Extension(actor): Extension<AuthenticatedUser>,
    Path(id): Path<u64>,
) -> Result<Json<Value>, AppError> {
    detail(&state, &actor, "content_global_blocks", id).await
}
/// Read one authorized design resource revision.
/// Đọc một revision resource đã kiểm tra quyền.
async fn detail_pattern(
    State(state): State<AppState>,
    Extension(actor): Extension<AuthenticatedUser>,
    Path(id): Path<u64>,
) -> Result<Json<Value>, AppError> {
    detail(&state, &actor, "content_patterns", id).await
}
/// Read a resource using only columns present in its table.
/// Đọc resource với các cột đúng schema của bảng.
async fn detail(
    state: &AppState,
    actor: &AuthenticatedUser,
    table: &str,
    id: u64,
) -> Result<Json<Value>, AppError> {
    allowed(state, actor).await?;
    let fields = match table {
        "content_themes" => "'tokens',JSON_EXTRACT(tokens,'$')",
        "content_global_blocks" => "'document',JSON_EXTRACT(document,'$')",
        "content_templates" | "content_patterns" => {
            "'document',JSON_EXTRACT(document,'$'),'content_type',content_type"
        }
        _ => return Err(AppError::BadRequest("Invalid design resource".into())),
    };
    let sql = format!(
        "SELECT JSON_OBJECT('id',CAST(id AS CHAR),'site_key',site_key,'name',name,'version',version,'status',status,{fields}) FROM {table} WHERE id=? AND site_key=DATABASE()"
    );
    let row: Option<Vec<u8>> = sqlx::query_scalar(&sql)
        .bind(id)
        .fetch_optional(&state.db)
        .await?;
    row.map(|value| {
        serde_json::from_slice(&value)
            .map(Json)
            .map_err(|e| AppError::InternalServerError(e.to_string()))
    })
    .transpose()?
    .ok_or(AppError::NotFound)
}
/// Append a design revision through the shared version guard.
/// Tạo revision qua kiểm tra phiên bản dùng chung.
async fn update_theme(
    State(state): State<AppState>,
    Extension(actor): Extension<AuthenticatedUser>,
    Path(id): Path<u64>,
    Json(input): Json<ResourceInput>,
) -> Result<Json<Value>, AppError> {
    update(&state, &actor, "content_themes", id, &input).await
}
/// Append a design revision through the shared version guard.
/// Tạo revision qua kiểm tra phiên bản dùng chung.
async fn update_template(
    State(state): State<AppState>,
    Extension(actor): Extension<AuthenticatedUser>,
    Path(id): Path<u64>,
    Json(input): Json<ResourceInput>,
) -> Result<Json<Value>, AppError> {
    update(&state, &actor, "content_templates", id, &input).await
}
/// Append a design revision through the shared version guard.
/// Tạo revision qua kiểm tra phiên bản dùng chung.
async fn update_global(
    State(state): State<AppState>,
    Extension(actor): Extension<AuthenticatedUser>,
    Path(id): Path<u64>,
    Json(input): Json<ResourceInput>,
) -> Result<Json<Value>, AppError> {
    update(&state, &actor, "content_global_blocks", id, &input).await
}
/// Append a design revision through the shared version guard.
/// Tạo revision qua kiểm tra phiên bản dùng chung.
async fn update_pattern(
    State(state): State<AppState>,
    Extension(actor): Extension<AuthenticatedUser>,
    Path(id): Path<u64>,
    Json(input): Json<ResourceInput>,
) -> Result<Json<Value>, AppError> {
    update(&state, &actor, "content_patterns", id, &input).await
}
/// Append an immutable revision under a database lock and expected version guard.
/// Tạo revision bất biến với khóa database và kiểm tra expected version.
async fn update(
    state: &AppState,
    actor: &AuthenticatedUser,
    table: &str,
    id: u64,
    input: &ResourceInput,
) -> Result<Json<Value>, AppError> {
    allowed(state, actor).await?;
    valid_resource(input, table)?;
    check_site(state, &input.site_key).await?;
    let expected = input
        .expected_version
        .ok_or_else(|| AppError::BadRequest("expected_version required".into()))?;
    let data = if table == "content_themes" {
        input
            .tokens
            .as_ref()
            .ok_or_else(|| AppError::BadRequest("tokens required".into()))?
    } else {
        &input.document
    };
    let mut tx = state.db.begin().await?;
    let original: Option<(String, String, u64)> = sqlx::query_as(&format!(
        "SELECT site_key,name,version FROM {table} WHERE id=? AND site_key=? FOR UPDATE"
    ))
    .bind(id)
    .bind(&input.site_key)
    .fetch_optional(&mut *tx)
    .await?;
    let (_, name, version) = original.ok_or(AppError::NotFound)?;
    if name != input.name {
        return Err(AppError::BadRequest("Revision name is immutable".into()));
    }
    let latest: u64 = sqlx::query_scalar(&format!(
        "SELECT MAX(version) FROM {table} WHERE site_key=? AND name=?"
    ))
    .bind(&input.site_key)
    .bind(&name)
    .fetch_one(&mut *tx)
    .await?;
    if expected != version || latest != expected {
        return Err(AppError::Conflict(format!(
            "Version changed; current_version={latest}"
        )));
    }
    let next = latest
        .checked_add(1)
        .ok_or_else(|| AppError::Conflict("Version exhausted".into()))?;
    let sql = match table {
        "content_themes" => {
            "INSERT INTO content_themes(site_key,name,version,tokens,created_by) VALUES(?,?,?,?,?)"
        }
        "content_templates" => {
            "INSERT INTO content_templates(site_key,name,version,document,created_by,content_type) VALUES(?,?,?,?,?,?)"
        }
        "content_global_blocks" => {
            "INSERT INTO content_global_blocks(site_key,name,version,document,created_by) VALUES(?,?,?,?,?)"
        }
        "content_patterns" => {
            "INSERT INTO content_patterns(site_key,name,version,document,created_by,content_type) VALUES(?,?,?,?,?,?)"
        }
        _ => return Err(AppError::BadRequest("Invalid design resource".into())),
    };
    let mut query = sqlx::query(sql)
        .bind(&input.site_key)
        .bind(&name)
        .bind(next)
        .bind(data)
        .bind(actor.id);
    if matches!(table, "content_templates" | "content_patterns") {
        let stored_type: String = sqlx::query_scalar(&format!(
            "SELECT content_type FROM {table} WHERE id=? AND site_key=DATABASE()"
        ))
        .bind(id)
        .fetch_one(&mut *tx)
        .await?;
        if input
            .content_type
            .as_ref()
            .is_some_and(|value| value != &stored_type)
        {
            return Err(AppError::BadRequest(
                "Revision content_type is immutable".into(),
            ));
        }
        query = query.bind(stored_type);
    }
    let result = query.execute(&mut *tx).await?;
    audit(
        &mut tx,
        actor.id,
        "update",
        table,
        Some(id),
        Some(next),
        None,
    )
    .await?;
    tx.commit().await?;
    Ok(Json(
        serde_json::json!({"id":result.last_insert_id().to_string(),"version":next,"status":"draft"}),
    ))
}

/// Create a validated draft design resource.
/// Tạo resource design nháp sau kiểm tra.
async fn create_theme(
    State(state): State<AppState>,
    Extension(actor): Extension<AuthenticatedUser>,
    Json(input): Json<ResourceInput>,
) -> Result<Json<Value>, AppError> {
    allowed(&state, &actor).await?;
    valid_resource(&input, "content_themes")?;
    check_site(&state, &input.site_key).await?;
    let tokens = input
        .tokens
        .ok_or_else(|| AppError::BadRequest("tokens required".into()))?;
    let r = sqlx::query(
        "INSERT INTO content_themes(site_key,name,version,tokens,created_by) VALUES(?,?,1,?,?)",
    )
    .bind(&input.site_key)
    .bind(&input.name)
    .bind(tokens)
    .bind(actor.id)
    .execute(&state.db)
    .await?;
    Ok(Json(
        serde_json::json!({"id":r.last_insert_id(),"version":1,"status":"draft"}),
    ))
}
/// Create a validated draft design resource.
/// Tạo resource design nháp sau kiểm tra.
async fn create_template(
    State(state): State<AppState>,
    Extension(actor): Extension<AuthenticatedUser>,
    Json(input): Json<ResourceInput>,
) -> Result<Json<Value>, AppError> {
    create_doc(&state, &actor, &input, "content_templates", true).await
}
/// Create a validated draft design resource.
/// Tạo resource design nháp sau kiểm tra.
async fn create_global(
    State(state): State<AppState>,
    Extension(actor): Extension<AuthenticatedUser>,
    Json(input): Json<ResourceInput>,
) -> Result<Json<Value>, AppError> {
    create_doc(&state, &actor, &input, "content_global_blocks", false).await
}
/// Create a validated draft design resource.
/// Tạo resource design nháp sau kiểm tra.
async fn create_pattern(
    State(state): State<AppState>,
    Extension(actor): Extension<AuthenticatedUser>,
    Json(input): Json<ResourceInput>,
) -> Result<Json<Value>, AppError> {
    create_doc(&state, &actor, &input, "content_patterns", false).await
}
/// Create a validated draft design resource.
/// Tạo resource design nháp sau kiểm tra.
async fn create_doc(
    state: &AppState,
    actor: &AuthenticatedUser,
    input: &ResourceInput,
    table: &str,
    template: bool,
) -> Result<Json<Value>, AppError> {
    allowed(state, actor).await?;
    valid_resource(input, table)?;
    check_site(state, &input.site_key).await?;
    let ct = input
        .content_type
        .clone()
        .unwrap_or_else(|| "article".into());
    let sql = if template {
        "INSERT INTO content_templates(site_key,content_type,name,version,document,theme_id,created_by) VALUES(?,?,?,1,?,?,?)"
    } else if table == "content_patterns" {
        "INSERT INTO content_patterns(site_key,name,content_type,document,created_by) VALUES(?,?,?, ?,?)"
    } else {
        "INSERT INTO content_global_blocks(site_key,name,document,created_by) VALUES(?,?,?,?)"
    };
    let mut q = sqlx::query(sql).bind(&input.site_key);
    if template {
        q = q
            .bind(ct)
            .bind(&input.name)
            .bind(&input.document)
            .bind(input.theme_id)
            .bind(actor.id);
    } else if table == "content_patterns" {
        q = q
            .bind(&input.name)
            .bind(ct)
            .bind(&input.document)
            .bind(actor.id);
    } else {
        q = q.bind(&input.name).bind(&input.document).bind(actor.id);
    }
    let r = q.execute(&state.db).await?;
    Ok(Json(
        serde_json::json!({"id":r.last_insert_id(),"version":1,"status":"draft"}),
    ))
}
/// Preview a theme revision without changing publication state.
/// Xem trước theme mà không thay đổi trạng thái xuất bản.
async fn preview_theme(
    State(state): State<AppState>,
    Extension(actor): Extension<AuthenticatedUser>,
    Path(id): Path<u64>,
) -> Result<Json<Value>, AppError> {
    preview(&state, &actor, "content_themes", id).await
}
/// Preview a template revision through the shared block renderer.
/// Xem trước template qua renderer block dùng chung.
async fn preview_template(
    State(state): State<AppState>,
    Extension(actor): Extension<AuthenticatedUser>,
    Path(id): Path<u64>,
) -> Result<Json<Value>, AppError> {
    preview(&state, &actor, "content_templates", id).await
}
/// Preview a global block revision through the shared block renderer.
/// Xem trước global block qua renderer block dùng chung.
async fn preview_global(
    State(state): State<AppState>,
    Extension(actor): Extension<AuthenticatedUser>,
    Path(id): Path<u64>,
) -> Result<Json<Value>, AppError> {
    preview(&state, &actor, "content_global_blocks", id).await
}
/// Preview a pattern revision through the shared block renderer.
/// Xem trước pattern qua renderer block dùng chung.
async fn preview_pattern(
    State(state): State<AppState>,
    Extension(actor): Extension<AuthenticatedUser>,
    Path(id): Path<u64>,
) -> Result<Json<Value>, AppError> {
    preview(&state, &actor, "content_patterns", id).await
}

/// Render a design revision without exposing drafts through a public endpoint.
/// Render revision design mà không đưa draft ra endpoint public.
async fn preview(
    state: &AppState,
    actor: &AuthenticatedUser,
    table: &str,
    id: u64,
) -> Result<Json<Value>, AppError> {
    allowed(state, actor).await?;
    if table == "content_themes" {
        let row: Option<(String, String, u64, String)> = sqlx::query_as("SELECT name,status,version,CAST(tokens AS CHAR) FROM content_themes WHERE id=? AND site_key=DATABASE()")
            .bind(id).fetch_optional(&state.db).await?;
        let (name, status, version, tokens) = row.ok_or(AppError::NotFound)?;
        return Ok(Json(
            json!({"id":id,"name":name,"version":version,"status":status,"tokens":serde_json::from_str::<Value>(&tokens).unwrap_or(Value::Null)}),
        ));
    }
    let row: Option<(String, String, u64, String, String)> = sqlx::query_as(&format!("SELECT name,status,version,content_type,CAST(document AS CHAR) FROM {table} WHERE id=? AND site_key=DATABASE()"))
        .bind(id).fetch_optional(&state.db).await?;
    let (name, status, version, content_type, document) = row.ok_or(AppError::NotFound)?;
    let doc: crate::modules::content_blocks::Document = serde_json::from_str(&document)
        .map_err(|_| AppError::BadRequest("Invalid design document".into()))?;
    let kind = crate::modules::content_blocks::ContentType::parse(&content_type)
        .ok_or_else(|| AppError::BadRequest("Unsupported content_type".into()))?;
    let report = crate::modules::content_blocks::validate(&doc, kind);
    if let Some(issue) = report.errors.first() {
        return Err(AppError::BadRequest(format!(
            "{}: {}",
            issue.code, issue.message
        )));
    }
    let html = crate::modules::content_blocks::render(&doc, kind).map_err(AppError::BadRequest)?;
    Ok(Json(
        json!({"id":id,"name":name,"version":version,"status":status,"content_type":content_type,"html":html,"warnings":report.warnings}),
    ))
}

/// Archive a design revision without deleting its history.
/// Archive revision design mà không xóa lịch sử.
async fn delete_theme(
    State(state): State<AppState>,
    Extension(actor): Extension<AuthenticatedUser>,
    Path(id): Path<u64>,
) -> Result<Json<Value>, AppError> {
    archive(&state, &actor, "content_themes", id).await
}
/// Archive a template revision.
/// Archive revision template.
async fn delete_template(
    State(state): State<AppState>,
    Extension(actor): Extension<AuthenticatedUser>,
    Path(id): Path<u64>,
) -> Result<Json<Value>, AppError> {
    archive(&state, &actor, "content_templates", id).await
}
/// Archive a global block revision.
/// Archive revision global block.
async fn delete_global(
    State(state): State<AppState>,
    Extension(actor): Extension<AuthenticatedUser>,
    Path(id): Path<u64>,
) -> Result<Json<Value>, AppError> {
    archive(&state, &actor, "content_global_blocks", id).await
}
/// Archive a pattern revision.
/// Archive revision pattern.
async fn delete_pattern(
    State(state): State<AppState>,
    Extension(actor): Extension<AuthenticatedUser>,
    Path(id): Path<u64>,
) -> Result<Json<Value>, AppError> {
    archive(&state, &actor, "content_patterns", id).await
}

/// Archive a revision atomically and record its invalidation.
/// Archive revision nguyên tử và ghi invalidation.
async fn archive(
    state: &AppState,
    actor: &AuthenticatedUser,
    table: &str,
    id: u64,
) -> Result<Json<Value>, AppError> {
    allowed(state, actor).await?;
    let mut tx = state.db.begin().await?;
    let version: Option<u64> = sqlx::query_scalar(&format!(
        "SELECT version FROM {table} WHERE id=? AND site_key=DATABASE() FOR UPDATE"
    ))
    .bind(id)
    .fetch_optional(&mut *tx)
    .await?;
    let version = version.ok_or(AppError::NotFound)?;
    sqlx::query(&format!(
        "UPDATE {table} SET status='archived' WHERE id=? AND site_key=DATABASE()"
    ))
    .bind(id)
    .execute(&mut *tx)
    .await?;
    audit(
        &mut tx,
        actor.id,
        "archive",
        table,
        Some(id),
        Some(version),
        None,
    )
    .await?;
    tx.commit().await?;
    Ok(Json(json!({"id":id,"version":version,"status":"archived"})))
}

/// Publish an archived revision as a new draft revision for safe restoration.
/// Khôi phục revision archived thành revision nháp mới để an toàn.
async fn restore_theme(
    State(state): State<AppState>,
    Extension(actor): Extension<AuthenticatedUser>,
    Path(id): Path<u64>,
    Json(input): Json<PublishInput>,
) -> Result<Json<Value>, AppError> {
    restore(&state, &actor, "content_themes", id, input.expected_version).await
}
/// Restore a template revision as a new draft.
/// Khôi phục template thành revision nháp mới.
async fn restore_template(
    State(state): State<AppState>,
    Extension(actor): Extension<AuthenticatedUser>,
    Path(id): Path<u64>,
    Json(input): Json<PublishInput>,
) -> Result<Json<Value>, AppError> {
    restore(
        &state,
        &actor,
        "content_templates",
        id,
        input.expected_version,
    )
    .await
}
/// Restore a global block revision as a new draft.
/// Khôi phục global block thành revision nháp mới.
async fn restore_global(
    State(state): State<AppState>,
    Extension(actor): Extension<AuthenticatedUser>,
    Path(id): Path<u64>,
    Json(input): Json<PublishInput>,
) -> Result<Json<Value>, AppError> {
    restore(
        &state,
        &actor,
        "content_global_blocks",
        id,
        input.expected_version,
    )
    .await
}
/// Restore a pattern revision as a new draft.
/// Khôi phục pattern thành revision nháp mới.
async fn restore_pattern(
    State(state): State<AppState>,
    Extension(actor): Extension<AuthenticatedUser>,
    Path(id): Path<u64>,
    Json(input): Json<PublishInput>,
) -> Result<Json<Value>, AppError> {
    restore(
        &state,
        &actor,
        "content_patterns",
        id,
        input.expected_version,
    )
    .await
}

/// Clone an archived revision into the next immutable draft revision.
/// Nhân bản revision archived thành revision draft bất biến tiếp theo.
async fn restore(
    state: &AppState,
    actor: &AuthenticatedUser,
    table: &str,
    id: u64,
    expected: u64,
) -> Result<Json<Value>, AppError> {
    allowed(state, actor).await?;
    let mut tx = state.db.begin().await?;
    let row: Option<(String,u64, String, Option<String>)>=sqlx::query_as(&format!("SELECT name,version,site_key,{} FROM {table} WHERE id=? AND site_key=DATABASE() FOR UPDATE", if table=="content_themes" {"CAST(tokens AS CHAR)"} else {"CAST(document AS CHAR)"})).bind(id).fetch_optional(&mut *tx).await?;
    let (name, version, site, data) = row.ok_or(AppError::NotFound)?;
    if version != expected {
        return Err(AppError::Conflict(format!(
            "Version changed; current_version={version}"
        )));
    }
    let latest: u64 = sqlx::query_scalar(&format!(
        "SELECT COALESCE(MAX(version),0) FROM {table} WHERE site_key=? AND name=?"
    ))
    .bind(&site)
    .bind(&name)
    .fetch_one(&mut *tx)
    .await?;
    let next = latest
        .checked_add(1)
        .ok_or_else(|| AppError::Conflict("Version exhausted".into()))?;
    let result = if table == "content_themes" {
        sqlx::query(
            "INSERT INTO content_themes(site_key,name,version,tokens,created_by) VALUES(?,?,?,?,?)",
        )
        .bind(&site)
        .bind(&name)
        .bind(next)
        .bind(data.unwrap_or_else(|| "{}".into()))
        .bind(actor.id)
        .execute(&mut *tx)
        .await?
    } else if table == "content_templates" {
        let ct: String =
            sqlx::query_scalar("SELECT content_type FROM content_templates WHERE id=?")
                .bind(id)
                .fetch_one(&mut *tx)
                .await?;
        sqlx::query("INSERT INTO content_templates(site_key,content_type,name,version,document,created_by) VALUES(?,?,?,?,?,?)").bind(&site).bind(ct).bind(&name).bind(next).bind(data.unwrap_or_else(||"{}".into())).bind(actor.id).execute(&mut *tx).await?
    } else if table == "content_patterns" {
        let ct: String = sqlx::query_scalar("SELECT content_type FROM content_patterns WHERE id=?")
            .bind(id)
            .fetch_one(&mut *tx)
            .await?;
        sqlx::query("INSERT INTO content_patterns(site_key,name,content_type,version,document,created_by) VALUES(?,?,?,?,?,?)").bind(&site).bind(&name).bind(ct).bind(next).bind(data.unwrap_or_else(||"{}".into())).bind(actor.id).execute(&mut *tx).await?
    } else {
        sqlx::query("INSERT INTO content_global_blocks(site_key,name,version,document,created_by) VALUES(?,?,?,?,?)").bind(&site).bind(&name).bind(next).bind(data.unwrap_or_else(||"{}".into())).bind(actor.id).execute(&mut *tx).await?
    };
    audit(
        &mut tx,
        actor.id,
        "restore",
        table,
        Some(result.last_insert_id()),
        Some(next),
        None,
    )
    .await?;
    tx.commit().await?;
    Ok(Json(
        json!({"id":result.last_insert_id(),"version":next,"status":"draft"}),
    ))
}

/// Unpublish a revision while preserving it as archived history.
/// Gỡ xuất bản revision nhưng giữ lịch sử archived.
async fn unpublish_theme(
    State(state): State<AppState>,
    Extension(actor): Extension<AuthenticatedUser>,
    Path(id): Path<u64>,
    Json(input): Json<PublishInput>,
) -> Result<Json<Value>, AppError> {
    unpublish(&state, &actor, "content_themes", id, input.expected_version).await
}
/// Unpublish a template revision.
/// Gỡ xuất bản template.
async fn unpublish_template(
    State(state): State<AppState>,
    Extension(actor): Extension<AuthenticatedUser>,
    Path(id): Path<u64>,
    Json(input): Json<PublishInput>,
) -> Result<Json<Value>, AppError> {
    unpublish(
        &state,
        &actor,
        "content_templates",
        id,
        input.expected_version,
    )
    .await
}
/// Unpublish a global block revision.
/// Gỡ xuất bản global block.
async fn unpublish_global(
    State(state): State<AppState>,
    Extension(actor): Extension<AuthenticatedUser>,
    Path(id): Path<u64>,
    Json(input): Json<PublishInput>,
) -> Result<Json<Value>, AppError> {
    unpublish(
        &state,
        &actor,
        "content_global_blocks",
        id,
        input.expected_version,
    )
    .await
}
/// Unpublish a pattern revision.
/// Gỡ xuất bản pattern.
async fn unpublish_pattern(
    State(state): State<AppState>,
    Extension(actor): Extension<AuthenticatedUser>,
    Path(id): Path<u64>,
    Json(input): Json<PublishInput>,
) -> Result<Json<Value>, AppError> {
    unpublish(
        &state,
        &actor,
        "content_patterns",
        id,
        input.expected_version,
    )
    .await
}

/// Archive the selected published revision and record a public invalidation.
/// Archive revision published và ghi public invalidation.
async fn unpublish(
    state: &AppState,
    actor: &AuthenticatedUser,
    table: &str,
    id: u64,
    expected: u64,
) -> Result<Json<Value>, AppError> {
    allowed(state, actor).await?;
    let mut tx = state.db.begin().await?;
    let version:Option<u64>=sqlx::query_scalar(&format!("SELECT version FROM {table} WHERE id=? AND site_key=DATABASE() AND status='published' FOR UPDATE")).bind(id).fetch_optional(&mut *tx).await?;
    let version = version.ok_or(AppError::NotFound)?;
    if version != expected {
        return Err(AppError::Conflict(format!(
            "Version changed; current_version={version}"
        )));
    }
    sqlx::query(&format!("UPDATE {table} SET status='archived' WHERE id=?"))
        .bind(id)
        .execute(&mut *tx)
        .await?;
    audit(
        &mut tx,
        actor.id,
        "unpublish",
        table,
        Some(id),
        Some(version),
        None,
    )
    .await?;
    tx.commit().await?;
    Ok(Json(json!({"id":id,"version":version,"status":"archived"})))
}

/// Publish a pattern revision with the same expected-version and idempotency rules.
/// Xuất bản pattern với expected-version và idempotency dùng chung.
async fn publish_pattern(
    State(state): State<AppState>,
    Extension(actor): Extension<AuthenticatedUser>,
    Path(id): Path<u64>,
    headers: HeaderMap,
    Json(input): Json<PublishInput>,
) -> Result<Json<Value>, AppError> {
    publish(
        &state,
        &actor,
        "content_patterns",
        id,
        input.expected_version,
        headers.get("Idempotency-Key").and_then(|v| v.to_str().ok()),
    )
    .await
}

/// Publish an authorized design resource.
/// Xuất bản resource design đã kiểm tra quyền.
async fn publish_theme(
    State(state): State<AppState>,
    Extension(actor): Extension<AuthenticatedUser>,
    Path(id): Path<u64>,
    headers: HeaderMap,
    Json(input): Json<PublishInput>,
) -> Result<Json<Value>, AppError> {
    publish(
        &state,
        &actor,
        "content_themes",
        id,
        input.expected_version,
        headers.get("Idempotency-Key").and_then(|v| v.to_str().ok()),
    )
    .await
}
/// Publish an authorized design resource.
/// Xuất bản resource design đã kiểm tra quyền.
async fn publish_template(
    State(state): State<AppState>,
    Extension(actor): Extension<AuthenticatedUser>,
    Path(id): Path<u64>,
    headers: HeaderMap,
    Json(input): Json<PublishInput>,
) -> Result<Json<Value>, AppError> {
    publish(
        &state,
        &actor,
        "content_templates",
        id,
        input.expected_version,
        headers.get("Idempotency-Key").and_then(|v| v.to_str().ok()),
    )
    .await
}
/// Publish an authorized design resource.
/// Xuất bản resource design đã kiểm tra quyền.
async fn publish_global(
    State(state): State<AppState>,
    Extension(actor): Extension<AuthenticatedUser>,
    Path(id): Path<u64>,
    headers: HeaderMap,
    Json(input): Json<PublishInput>,
) -> Result<Json<Value>, AppError> {
    publish(
        &state,
        &actor,
        "content_global_blocks",
        id,
        input.expected_version,
        headers.get("Idempotency-Key").and_then(|v| v.to_str().ok()),
    )
    .await
}
/// Publish an authorized design resource.
/// Xuất bản resource design đã kiểm tra quyền.
async fn publish(
    state: &AppState,
    actor: &AuthenticatedUser,
    table: &str,
    id: u64,
    expected: u64,
    idempotency_key: Option<&str>,
) -> Result<Json<Value>, AppError> {
    allowed(state, actor).await?;
    if let Some(key) = idempotency_key {
        if key.is_empty() || key.len() > 100 {
            return Err(AppError::BadRequest("Invalid Idempotency-Key".into()));
        }
        let prior: Option<(u64, u64)> = sqlx::query_as("SELECT resource_id,resource_version FROM content_design_audits WHERE site_key=DATABASE() AND idempotency_key=?")
            .bind(key).fetch_optional(&state.db).await?;
        if let Some((prior_id, prior_version)) = prior {
            return Ok(Json(
                json!({"id":prior_id,"version":prior_version,"status":"published","idempotent":true}),
            ));
        }
    }
    let mut tx = state.db.begin().await?;
    let selected: Option<(String, u64)> = sqlx::query_as(&format!(
        "SELECT name,version FROM {table} WHERE id=? AND site_key=DATABASE() FOR UPDATE"
    ))
    .bind(id)
    .fetch_optional(&mut *tx)
    .await?;
    let (name, version) = selected.ok_or(AppError::NotFound)?;
    if version != expected {
        return Err(AppError::Conflict(format!(
            "Version changed; current_version={version}"
        )));
    }
    // Lock all revisions before changing the published selection.
    sqlx::query(&format!(
        "SELECT id FROM {table} WHERE site_key=DATABASE() AND name=? ORDER BY id FOR UPDATE"
    ))
    .bind(&name)
    .fetch_all(&mut *tx)
    .await?;
    sqlx::query(&format!("UPDATE {table} SET status='archived' WHERE site_key=DATABASE() AND name=? AND status='published' AND id<>?"))
        .bind(&name).bind(id).execute(&mut *tx).await?;
    sqlx::query(&format!(
        "UPDATE {table} SET status='published' WHERE id=? AND site_key=DATABASE()"
    ))
    .bind(id)
    .execute(&mut *tx)
    .await?;
    audit(
        &mut tx,
        actor.id,
        "publish",
        table,
        Some(id),
        Some(version),
        None,
    )
    .await?;
    tx.commit().await?;
    Ok(Json(
        serde_json::json!({"id":id.to_string(),"version":version,"status":"published"}),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    /// Reject CSS injection and invalid dimensions in typed theme tokens.
    /// Chặn CSS injection và kích thước token ngoài giới hạn.
    #[test]
    fn theme_tokens_are_typed() {
        let mut input = ResourceInput {
            site_key: "test".into(),
            name: "theme".into(),
            content_type: None,
            document: Value::Null,
            expected_version: None,
            tokens: Some(json!({"colors":{"primary":"#123456"},"spacing":{"small":8}})),
            theme_id: None,
        };
        assert!(valid_resource(&input, "content_themes").is_ok());
        input.tokens = Some(json!({"colors":{"primary":"url(javascript:alert(1))"}}));
        assert!(valid_resource(&input, "content_themes").is_err());
        input.tokens = Some(json!({"spacing":{"small":999999}}));
        assert!(valid_resource(&input, "content_themes").is_err());
        assert!(valid_resource(&input, "content_patterns").is_err());
    }

    /// Reject repeated global-block references before persistence.
    /// Từ chối tham chiếu global block lặp trước khi ghi database.
    #[test]
    fn reference_cycle_is_rejected() {
        let document: crate::modules::content_blocks::Document = serde_json::from_value(json!({
            "schema_version": 1,
            "blocks": [{"id":"a","type":"section","version":1,"props":{"global_block_id":"42"},"children":[{"id":"b","type":"section","version":1,"props":{"global_block_id":"42"}}]}]
        })).unwrap();
        assert!(matches!(
            reject_reference_cycles(&document),
            Err(AppError::Conflict(_))
        ));
    }

    /// Exercise resource SQL, immutable updates and site guards on isolated MariaDB.
    /// Kiểm thử SQL resource, revision bất biến và giới hạn site trên MariaDB tạm.
    #[tokio::test]
    #[ignore = "Requires WEBSHOP_INSTALL_TEST_SOCKET disposable MariaDB"]
    async fn disposable_design_revisions() {
        let _ = tracing_subscriber::fmt()
            .with_max_level(tracing::Level::ERROR)
            .try_init();
        let socket = std::env::var("WEBSHOP_INSTALL_TEST_SOCKET").unwrap();
        assert!(socket.starts_with("/tmp/webshop-install-db-"));
        let options = sqlx::mysql::MySqlConnectOptions::new()
            .socket(&socket)
            .username("root");
        let admin = sqlx::mysql::MySqlPoolOptions::new()
            .connect_with(options.clone())
            .await
            .unwrap();
        let name = format!("design_{}", uuid::Uuid::new_v4().simple());
        sqlx::query(&format!("CREATE DATABASE `{name}`"))
            .execute(&admin)
            .await
            .unwrap();
        let pool = sqlx::mysql::MySqlPoolOptions::new()
            .connect_with(options.database(&name))
            .await
            .unwrap();
        crate::infrastructure::database::profile::run_profile(
            &pool,
            crate::infrastructure::database::profile::SiteProfile::Shop,
        )
        .await
        .unwrap();
        let migration_ok: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM _sqlx_migrations WHERE version=20261215004800 AND success=1",
        )
        .fetch_one(&pool)
        .await
        .unwrap();
        assert_eq!(migration_ok, 1);
        for table in ["content_design_audits", "content_render_invalidations"] {
            let exists: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM information_schema.tables WHERE table_schema=DATABASE() AND table_name=?")
                .bind(table).fetch_one(&pool).await.unwrap();
            assert_eq!(exists, 1, "missing recovery table {table}");
        }
        let user=sqlx::query("INSERT INTO users(username,email,password_hash) VALUES('designer','designer@example.test','test-only')").execute(&pool).await.unwrap().last_insert_id();
        sqlx::query(
            "INSERT INTO user_roles(user_id,role_id) SELECT ?,id FROM roles WHERE role_key='admin'",
        )
        .bind(user)
        .execute(&pool)
        .await
        .unwrap();
        let state = AppState::new(
            pool.clone(),
            crate::config::AuthSettings {
                jwt_secret: "test-only-secret-01234567890123456789".into(),
                jwt_issuer: "Webshop".into(),
                jwt_audience: "Webshop API".into(),
                access_token_ttl_secs: 900,
                refresh_token_ttl_secs: 604800,
            },
        );
        let actor = AuthenticatedUser {
            id: user,
            username: "designer".into(),
            email: "designer@example.test".into(),
            roles: vec!["admin".into()],
        };
        for table in [
            "content_themes",
            "content_templates",
            "content_global_blocks",
            "content_patterns",
        ] {
            let mut input = ResourceInput {
                site_key: name.clone(),
                name: table.into(),
                expected_version: None,
                content_type: Some("article".into()),
                document: json!({"schema_version":1,"blocks":[]}),
                tokens: None,
                theme_id: None,
            };
            let created = if table == "content_themes" {
                input.tokens = Some(json!({"colors":{"primary":"#abcdef"}}));
                create_theme(
                    State(state.clone()),
                    Extension(actor.clone()),
                    Json(ResourceInput {
                        site_key: input.site_key.clone(),
                        name: input.name.clone(),
                        expected_version: None,
                        content_type: None,
                        document: Value::Null,
                        tokens: input.tokens.clone(),
                        theme_id: None,
                    }),
                )
                .await
                .unwrap()
                .0
            } else {
                create_doc(&state, &actor, &input, table, table == "content_templates")
                    .await
                    .unwrap()
                    .0
            };
            let original = created["id"].as_u64().unwrap();
            let before = detail(&state, &actor, table, original).await.unwrap().0;
            assert_eq!(before["version"], 1);
            input.expected_version = Some(1);
            let updated = update(&state, &actor, table, original, &input)
                .await
                .unwrap()
                .0;
            assert_eq!(updated["version"], 2);
            assert_ne!(updated["id"], original.to_string());
            assert_eq!(
                detail(&state, &actor, table, original).await.unwrap().0["version"],
                1
            );
            assert!(matches!(
                update(&state, &actor, table, original, &input).await,
                Err(AppError::Conflict(_))
            ));
            input.site_key = "other-site".into();
            assert!(check_site(&state, &input.site_key).await.is_err());
        }
        pool.close().await;
        sqlx::query(&format!("DROP DATABASE `{name}`"))
            .execute(&admin)
            .await
            .unwrap();
        admin.close().await;
    }
}
