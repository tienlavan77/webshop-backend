//! CMS HTTP adapters share authentication and account permission checks across blog/shop.
use super::service::{self as svc, Content, Filter, NewPost, WriteContent};
use crate::shared::http::Payload;
use crate::{
    app_state::AppState,
    modules::{
        accounts::{
            dto::{Page, Pagination},
            service::permission,
        },
        auth::middleware::AuthenticatedUser,
    },
    shared::error::AppError,
};
use axum::{
    Extension, Json,
    extract::{Path, Query, State},
};
use serde::Deserialize;
use serde_json::Value;
/// Optional language selection for a post detail.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Language {
    pub language: Option<String>,
}
/// Restoration requires the current version seen by the editor.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Restore {
    pub expected_version: u64,
}
/// Choose the permission for the actual stored post/page type before returning or mutating editorial data.
async fn authorize(
    state: &AppState,
    actor: &AuthenticatedUser,
    id: Option<u64>,
    kind: Option<&str>,
) -> Result<(), AppError> {
    let kind = if let Some(id) = id {
        sqlx::query_scalar::<_, String>("SELECT content_type FROM posts WHERE id=?")
            .bind(id)
            .fetch_optional(&state.db)
            .await?
            .ok_or(AppError::NotFound)?
    } else {
        kind.unwrap_or("post").to_owned()
    };
    permission(
        &state.db,
        actor,
        if kind == "page" {
            "cms.pages.manage"
        } else {
            "cms.articles.manage"
        },
    )
    .await
}
/// List published posts; all filters are applied before pagination.
pub async fn list_public(
    State(state): State<AppState>,
    Query(mut filter): Query<Filter>,
) -> Result<Json<Page>, AppError> {
    filter.content_type = Some("post".into());
    Ok(Json(svc::list(&state.db, filter, true).await?))
}
/// List published pages independently from posts.
pub async fn pages(
    State(state): State<AppState>,
    Query(mut filter): Query<Filter>,
) -> Result<Json<Page>, AppError> {
    filter.content_type = Some("page".into());
    Ok(Json(svc::list(&state.db, filter, true).await?))
}
/// Read a published post without exposing drafts/private records.
pub async fn detail_public(
    State(state): State<AppState>,
    Path(id): Path<u64>,
    Query(lang): Query<Language>,
) -> Result<Json<Value>, AppError> {
    let value = svc::detail(
        &state.db,
        id,
        true,
        lang.language.as_deref().unwrap_or("vi"),
    )
    .await?;
    if value["content_type"] != "post" && value["content_type"] != "article" {
        return Err(AppError::NotFound);
    }
    Ok(Json(value))
}
/// Read a published page only from the page resource.
pub async fn page(
    State(state): State<AppState>,
    Path(id): Path<u64>,
    Query(lang): Query<Language>,
) -> Result<Json<Value>, AppError> {
    let value = svc::detail(
        &state.db,
        id,
        true,
        lang.language.as_deref().unwrap_or("vi"),
    )
    .await?;
    if value["content_type"] != "page" {
        return Err(AppError::NotFound);
    }
    Ok(Json(value))
}

/// List editorial metadata including draft/deleted records.
pub async fn list_admin(
    State(state): State<AppState>,
    Extension(actor): Extension<AuthenticatedUser>,
    Query(mut filter): Query<Filter>,
) -> Result<Json<Page>, AppError> {
    if filter.content_type.is_none() {
        filter.content_type = Some("post".into());
    }
    authorize(&state, &actor, None, filter.content_type.as_deref()).await?;
    Ok(Json(svc::list(&state.db, filter, false).await?))
}

/// Read editable post metadata and current content.
pub async fn detail_admin(
    State(state): State<AppState>,
    Extension(actor): Extension<AuthenticatedUser>,
    Path(id): Path<u64>,
    Query(lang): Query<Language>,
) -> Result<Json<Value>, AppError> {
    authorize(&state, &actor, Some(id), None).await?;
    Ok(Json(
        svc::detail(
            &state.db,
            id,
            false,
            lang.language.as_deref().unwrap_or("vi"),
        )
        .await?,
    ))
}

/// Create a draft post/page and initial immutable content.
pub async fn create(
    State(state): State<AppState>,
    Extension(actor): Extension<AuthenticatedUser>,
    Payload(value): Payload<NewPost>,
) -> Result<Json<Value>, AppError> {
    authorize(&state, &actor, None, Some(&value.content_type)).await?;
    Ok(Json(svc::create(&state.db, actor.id, value).await?))
}

/// Patch post metadata without allowing arbitrary source/status fields.
pub async fn patch(
    State(state): State<AppState>,
    Extension(actor): Extension<AuthenticatedUser>,
    Path(id): Path<u64>,
    Payload(value): Payload<Value>,
) -> Result<Json<Value>, AppError> {
    authorize(&state, &actor, Some(id), None).await?;
    Ok(Json(svc::patch(&state.db, id, value).await?))
}

/// Read the current language version.
pub async fn content(
    State(state): State<AppState>,
    Extension(actor): Extension<AuthenticatedUser>,
    Path((id, language)): Path<(u64, String)>,
) -> Result<Json<Content>, AppError> {
    authorize(&state, &actor, Some(id), None).await?;
    Ok(Json(
        svc::content(&state.db, "post", id, &language, None).await?,
    ))
}

/// Append a version with a required expected_version.
pub async fn write_content(
    State(state): State<AppState>,
    Extension(actor): Extension<AuthenticatedUser>,
    Path((id, language)): Path<(u64, String)>,
    Payload(value): Payload<WriteContent>,
) -> Result<Json<Content>, AppError> {
    authorize(&state, &actor, Some(id), None).await?;
    Ok(Json(
        svc::write(&state.db, "post", id, &language, actor.id, value).await?,
    ))
}

/// List bounded immutable version metadata.
pub async fn versions(
    State(state): State<AppState>,
    Extension(actor): Extension<AuthenticatedUser>,
    Path((id, language)): Path<(u64, String)>,
    Query(page): Query<Pagination>,
) -> Result<Json<Page>, AppError> {
    authorize(&state, &actor, Some(id), None).await?;
    Ok(Json(
        svc::versions(&state.db, "post", id, &language, page).await?,
    ))
}

/// Read one historical version without mutating it.
pub async fn version(
    State(state): State<AppState>,
    Extension(actor): Extension<AuthenticatedUser>,
    Path((id, language, version)): Path<(u64, String, u64)>,
) -> Result<Json<Content>, AppError> {
    authorize(&state, &actor, Some(id), None).await?;
    Ok(Json(
        svc::content(&state.db, "post", id, &language, Some(version)).await?,
    ))
}

/// Restore old content by appending a new version.
pub async fn restore_version(
    State(state): State<AppState>,
    Extension(actor): Extension<AuthenticatedUser>,
    Path((id, language, version)): Path<(u64, String, u64)>,
    Payload(value): Payload<Restore>,
) -> Result<Json<Content>, AppError> {
    authorize(&state, &actor, Some(id), None).await?;
    Ok(Json(
        svc::restore_version(
            &state.db,
            "post",
            id,
            &language,
            version,
            value.expected_version,
            actor.id,
        )
        .await?,
    ))
}

/// Apply the explicit publish editorial transition.
pub async fn publish(
    State(state): State<AppState>,
    Extension(actor): Extension<AuthenticatedUser>,
    Path(id): Path<u64>,
) -> Result<Json<Value>, AppError> {
    authorize(&state, &actor, Some(id), None).await?;
    Ok(Json(svc::transition(&state.db, id, "publish").await?))
}

/// Apply the explicit unpublish editorial transition.
pub async fn unpublish(
    State(state): State<AppState>,
    Extension(actor): Extension<AuthenticatedUser>,
    Path(id): Path<u64>,
) -> Result<Json<Value>, AppError> {
    authorize(&state, &actor, Some(id), None).await?;
    Ok(Json(svc::transition(&state.db, id, "unpublish").await?))
}

/// Apply the explicit delete editorial transition.
pub async fn delete(
    State(state): State<AppState>,
    Extension(actor): Extension<AuthenticatedUser>,
    Path(id): Path<u64>,
) -> Result<Json<Value>, AppError> {
    authorize(&state, &actor, Some(id), None).await?;
    Ok(Json(svc::transition(&state.db, id, "delete").await?))
}

/// Apply the explicit restore editorial transition.
pub async fn restore(
    State(state): State<AppState>,
    Extension(actor): Extension<AuthenticatedUser>,
    Path(id): Path<u64>,
) -> Result<Json<Value>, AppError> {
    authorize(&state, &actor, Some(id), None).await?;
    Ok(Json(svc::transition(&state.db, id, "restore").await?))
}
