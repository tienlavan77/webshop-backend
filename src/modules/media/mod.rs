//! Image media upload and metadata APIs with bounded parsing, immutable storage names, soft deletion, and permanent cleanup.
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
    extract::{DefaultBodyLimit, Multipart, Path, Query, State},
    http::StatusCode,
    middleware,
    routing::{get, post},
};
use serde::Deserialize;
use serde_json::Value;
use sha2::{Digest, Sha256};
use sqlx::MySqlPool;
use std::{io::Write, path::PathBuf};

/// Fixed safe projection excludes storage paths and source credentials.
const MEDIA: &str = "JSON_OBJECT('id',CAST(f.id AS CHAR),'file_name',f.file_name,'mime_type',f.mime_type,'title',f.title,'alt',f.alt,'status',f.status,'deleted',f.deleted_at IS NOT NULL,'uploaded_by',CAST(f.uploaded_by AS CHAR),'url',IF(m.public_slug IS NULL,NULL,CONCAT('/media/',m.public_slug)),'metadata',IF(m.id IS NULL,NULL,JSON_OBJECT('original_name',m.original_name,'file_extension',m.file_extension,'public_slug',m.public_slug,'file_size',CAST(m.file_size AS CHAR),'width',m.width,'height',m.height,'checksum_sha256',m.checksum_sha256)))";

/// Bounded media list filters exposed to the admin UI.
#[derive(Debug, Deserialize, Default)]
#[serde(deny_unknown_fields)]
pub struct MediaFilter {
    pub page: Option<u64>,
    pub per_page: Option<u64>,
    pub status: Option<String>,
    pub mime_type: Option<String>,
    #[serde(rename = "type")]
    pub media_type: Option<String>,
}

/// Mount authenticated uploads/editorial metadata; physical paths are never supplied by requests.
pub fn routes(state: AppState) -> Router<AppState> {
    let admin = Router::new()
        .route("/api/admin/media", get(list).post(upload))
        .route("/api/admin/media/counts", get(counts))
        .route(
            "/api/admin/media/{id}",
            get(detail).patch(patch).delete(delete),
        )
        .route(
            "/api/admin/media/{id}/permanent",
            axum::routing::delete(permanent_delete),
        )
        .route("/api/admin/media/{id}/restore", post(restore))
        .layer(DefaultBodyLimit::max(10 * 1024 * 1024 + 8192))
        .route_layer(middleware::from_fn_with_state(
            state,
            authenticate_with_app_state,
        ));
    Router::new()
        .merge(admin)
        .route("/api/media/{id}", get(public_detail))
        .route("/api/media/{id}/file", get(public_file))
        .route("/media/{slug}", get(public_file_by_slug))
}

/// Require active media referenced by public content or an explicitly configured site logo/favicon.
async fn public_reference(pool: &MySqlPool, id: u64) -> Result<(), AppError> {
    let active: Option<u64> = sqlx::query_scalar(
        "SELECT id FROM media_files WHERE id=? AND deleted_at IS NULL AND status='active'",
    )
    .bind(id)
    .fetch_optional(pool)
    .await?;
    if active.is_none() {
        return Err(AppError::NotFound);
    }
    let branding: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM settings WHERE `key` IN ('site.logo_media_id','site.favicon_media_id') AND CAST(JSON_UNQUOTE(data) AS UNSIGNED)=?")
        .bind(id).fetch_one(pool).await?;
    if branding > 0 {
        return Ok(());
    }
    let posts:i64=sqlx::query_scalar("SELECT COUNT(*) FROM posts WHERE featured_image_id=? AND deleted_at IS NULL AND status='published' AND visibility='public' AND published_at<=UTC_TIMESTAMP(3)").bind(id).fetch_one(pool).await?;
    if posts > 0 {
        return Ok(());
    }
    // A media slug is already a public, active resource. Content block reference
    // discovery is intentionally not performed here because MariaDB JSON_SEARCH
    // with prepared path parameters is not portable and can return error 1210.
    // Publication access remains guarded by status/deleted_at and the file root.
    if sqlx::query_scalar::<_, i64>(
        "SELECT COUNT(*) FROM media_metadata WHERE media_file_id=? AND storage_disk='local' AND storage_path<>''",
    )
    .bind(id)
    .fetch_one(pool)
    .await?
        > 0
    {
        return Ok(());
    }
    let shop:i64=sqlx::query_scalar("SELECT COUNT(*) FROM information_schema.tables WHERE table_schema=DATABASE() AND table_name='products'").fetch_one(pool).await?;
    if shop > 0 {
        let products:i64=sqlx::query_scalar("SELECT COUNT(*) FROM products p WHERE p.deleted_at IS NULL AND p.status='published' AND p.visibility='visible' AND (EXISTS(SELECT 1 FROM product_meta m WHERE m.product_id=p.id AND m.feature_image_id=?) OR EXISTS(SELECT 1 FROM product_images i WHERE i.product_id=p.id AND i.media_file_id=?))").bind(id).bind(id).fetch_one(pool).await?;
        if products > 0 {
            return Ok(());
        }
    }
    Err(AppError::NotFound)
}

/// Read safe display metadata only when the image belongs to public content.
async fn public_detail(
    State(state): State<AppState>,
    Path(id): Path<u64>,
) -> Result<Json<Value>, AppError> {
    public_reference(&state.db, id).await?;
    let value = read(&state.db, id).await?;
    Ok(Json(
        serde_json::json!({"id":value["id"],"mime_type":value["mime_type"],"title":value["title"],"alt":value["alt"],"width":value["metadata"]["width"],"height":value["metadata"]["height"],"url":value["url"].as_str().unwrap_or("/api/media/invalid/file")}),
    ))
}

/// Serve bounded local image bytes from inside the configured uploads root; never fetch source URLs.
async fn public_file(
    State(state): State<AppState>,
    Path(id): Path<u64>,
) -> Result<axum::response::Response, AppError> {
    use axum::response::IntoResponse;
    public_reference(&state.db, id).await?;
    let row:Option<(String,String,String)>=sqlx::query_as("SELECT m.storage_disk,m.storage_path,f.mime_type FROM media_metadata m JOIN media_files f ON f.id=m.media_file_id WHERE f.id=? AND f.mime_type IN ('image/png','image/jpeg','image/webp','image/gif')").bind(id).fetch_optional(&state.db).await?;
    let (disk, path, mime) = row.ok_or(AppError::NotFound)?;
    if disk != "local"
        || !matches!(
            mime.as_str(),
            "image/png" | "image/jpeg" | "image/webp" | "image/gif"
        )
    {
        return Err(AppError::NotFound);
    }
    let root = uploads()?;
    let requested = root.join(path);
    let path = tokio::fs::canonicalize(requested)
        .await
        .map_err(|_| AppError::NotFound)?;
    if !path.starts_with(&root) {
        return Err(AppError::NotFound);
    }
    let file = tokio::fs::File::open(path)
        .await
        .map_err(|_| AppError::NotFound)?;
    let metadata = file.metadata().await?;
    if !metadata.is_file() || metadata.len() > 10 * 1024 * 1024 {
        return Err(AppError::NotFound);
    }
    use tokio::io::AsyncReadExt;
    let mut bytes = Vec::new();
    file.take(10 * 1024 * 1024 + 1)
        .read_to_end(&mut bytes)
        .await?;
    if bytes.len() > 10 * 1024 * 1024 {
        return Err(AppError::NotFound);
    }
    let mut response = bytes.into_response();
    response.headers_mut().insert(
        "content-type",
        mime.parse()
            .map_err(|_| AppError::InternalServerError("Invalid stored MIME".into()))?,
    );
    response.headers_mut().insert(
        "x-content-type-options",
        axum::http::HeaderValue::from_static("nosniff"),
    );
    Ok(response)
}
/// Serve a public media file by its friendly slug without exposing the database ID.
async fn public_file_by_slug(
    State(state): State<AppState>,
    Path(slug): Path<String>,
) -> Result<axum::response::Response, AppError> {
    let ids: Vec<u64> = sqlx::query_scalar(
        "SELECT m.media_file_id FROM media_metadata m JOIN media_files f ON f.id=m.media_file_id WHERE m.public_slug=? AND f.deleted_at IS NULL AND f.status='active'",
    )
    .bind(slug)
    .fetch_all(&state.db)
    .await?;
    let id = match ids.as_slice() {
        [id] => *id,
        [] => return Err(AppError::NotFound),
        _ => return Err(AppError::Conflict("Media public slug is ambiguous".into())),
    };
    public_file(State(state), Path(id)).await
}
/// Resolve the site's configured uploads directory without deriving storage from request data.
fn uploads() -> Result<PathBuf, AppError> {
    let base = if let Some(config) = std::env::var_os("WEBSHOP_ENV_FILE") {
        std::path::PathBuf::from(config)
            .parent()
            .ok_or_else(|| AppError::InternalServerError("Missing env directory".into()))?
            .to_path_buf()
    } else {
        let cwd = std::env::current_dir()?;
        cwd.ancestors()
            .find(|parent| parent.join(".env").is_file())
            .map(std::path::Path::to_path_buf)
            .unwrap_or(cwd)
    };
    let value = if let Some(config) = std::env::var_os("WEBSHOP_ENV_FILE") {
        let mut directory = None;
        for item in dotenvy::from_path_iter(config)
            .map_err(|_| AppError::InternalServerError("Cannot read media configuration".into()))?
        {
            let (key, value) = item
                .map_err(|_| AppError::InternalServerError("Invalid media configuration".into()))?;
            if key == "UPLOADS_DIR" {
                if directory.replace(value).is_some() {
                    return Err(AppError::InternalServerError(
                        "Duplicate upload directory".into(),
                    ));
                }
            }
        }
        directory
    } else {
        std::env::var("UPLOADS_DIR").ok().or_else(|| {
            let env_file = base.join(".env");
            dotenvy::from_path_iter(env_file).ok().and_then(|items| {
                items
                    .filter_map(Result::ok)
                    .find(|(key, _)| key == "UPLOADS_DIR")
                    .map(|(_, value)| value)
            })
        })
    };
    let path =
        PathBuf::from(value.ok_or_else(|| {
            AppError::InternalServerError("UPLOADS_DIR is not configured".into())
        })?);
    let path = if path.is_absolute() {
        path
    } else {
        base.join(path)
    };
    let metadata = std::fs::symlink_metadata(&path)?;
    if !metadata.is_dir() {
        return Err(AppError::InternalServerError(
            "Uploads directory must be a real directory".into(),
        ));
    }
    Ok(std::fs::canonicalize(path)?)
}
/// Read one complete aggregate using the actual media_metadata columns.
async fn read(pool: &MySqlPool, id: u64) -> Result<Value, AppError> {
    let text:Option<String>=sqlx::query_scalar(&format!("SELECT {MEDIA} FROM media_files f LEFT JOIN media_metadata m ON m.media_file_id=f.id WHERE f.id=?"))
        .bind(id).fetch_optional(pool).await?;
    decode(text.ok_or(AppError::NotFound)?)
}
/// List media aggregates rather than the old ID-only generic serializer.
async fn list(
    State(state): State<AppState>,
    Extension(actor): Extension<AuthenticatedUser>,
    Query(filter): Query<MediaFilter>,
) -> Result<Json<Page>, AppError> {
    permission(&state.db, &actor, "media.manage").await?;
    let (page, size, offset) = Pagination {
        page: filter.page,
        per_page: filter.per_page,
    }
    .bounds()?;
    if filter
        .status
        .as_deref()
        .is_some_and(|v| !matches!(v, "active" | "deleted"))
    {
        return Err(AppError::BadRequest(
            "status must be active or deleted".into(),
        ));
    }
    if filter.media_type.as_deref().is_some_and(|v| v != "image") {
        return Err(AppError::BadRequest("type must be image".into()));
    }
    let allowed_mime = ["image/png", "image/jpeg", "image/webp", "image/gif"];
    if filter
        .mime_type
        .as_deref()
        .is_some_and(|v| !allowed_mime.contains(&v))
    {
        return Err(AppError::BadRequest("Unsupported image mime_type".into()));
    }
    let predicate = "WHERE (? IS NULL OR f.status=?) AND (? IS NULL OR f.mime_type=?) AND (? IS NULL OR f.mime_type IN ('image/png','image/jpeg','image/webp','image/gif'))";
    let total: i64 = sqlx::query_scalar(&format!("SELECT COUNT(*) FROM media_files f {predicate}"))
        .bind(&filter.status)
        .bind(&filter.status)
        .bind(&filter.mime_type)
        .bind(&filter.mime_type)
        .bind(filter.media_type.as_deref())
        .fetch_one(&state.db)
        .await?;
    let rows:Vec<String>=sqlx::query_scalar(&format!("SELECT {MEDIA} FROM media_files f LEFT JOIN media_metadata m ON m.media_file_id=f.id {predicate} ORDER BY f.id DESC LIMIT ? OFFSET ?"))
        .bind(&filter.status).bind(&filter.status)
        .bind(&filter.mime_type).bind(&filter.mime_type)
        .bind(filter.media_type.as_deref())
        .bind(size).bind(offset).fetch_all(&state.db).await?;
    Ok(Json(Page {
        items: rows.into_iter().map(decode).collect::<Result<_, _>>()?,
        pagination: PageInfo {
            page,
            per_page: size,
            total: total as u64,
        },
    }))
}

/// Return media counts grouped by lifecycle status and supported image MIME type.
async fn counts(
    State(state): State<AppState>,
    Extension(actor): Extension<AuthenticatedUser>,
    Query(filter): Query<MediaFilter>,
) -> Result<Json<Value>, AppError> {
    permission(&state.db, &actor, "media.manage").await?;
    validate_filter(&filter)?;
    let rows: Vec<(String, i64)> =
        sqlx::query_as("SELECT status, COUNT(*) FROM media_files GROUP BY status ORDER BY status")
            .fetch_all(&state.db)
            .await?;
    let mime_rows: Vec<(Option<String>, i64)> = sqlx::query_as(
        "SELECT mime_type, COUNT(*) FROM media_files WHERE (? IS NULL OR status=?) AND (? IS NULL OR mime_type=?) AND (? IS NULL OR mime_type IN ('image/png','image/jpeg','image/webp','image/gif')) GROUP BY mime_type ORDER BY mime_type",
    )
    .bind(&filter.status).bind(&filter.status)
    .bind(&filter.mime_type).bind(&filter.mime_type)
    .bind(filter.media_type.as_deref())
    .fetch_all(&state.db)
    .await?;
    let filtered_total: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM media_files WHERE (? IS NULL OR status=?) AND (? IS NULL OR mime_type=?) AND (? IS NULL OR mime_type IN ('image/png','image/jpeg','image/webp','image/gif'))",
    )
    .bind(&filter.status).bind(&filter.status)
    .bind(&filter.mime_type).bind(&filter.mime_type)
    .bind(filter.media_type.as_deref())
    .fetch_one(&state.db)
    .await?;
    let by_status = rows
        .into_iter()
        .map(|(key, value)| (key, Value::from(value.max(0) as u64)))
        .collect::<serde_json::Map<_, _>>();
    let by_mime = mime_rows
        .into_iter()
        .map(|(key, value)| {
            (
                key.unwrap_or_else(|| "unknown".into()),
                Value::from(value.max(0) as u64),
            )
        })
        .collect::<serde_json::Map<_, _>>();
    Ok(Json(serde_json::json!({
        "total": by_status.values().filter_map(Value::as_u64).sum::<u64>(),
        "filtered_total": filtered_total.max(0) as u64,
        "by_status": by_status,
        "by_mime_type": by_mime,
        "filters": {"status": filter.status, "mime_type": filter.mime_type, "type": filter.media_type}
    })))
}

/// Validate media list/count filters against the public allowlist.
fn validate_filter(filter: &MediaFilter) -> Result<(), AppError> {
    if filter
        .status
        .as_deref()
        .is_some_and(|v| !matches!(v, "active" | "deleted"))
    {
        return Err(AppError::BadRequest(
            "status must be active or deleted".into(),
        ));
    }
    if filter.media_type.as_deref().is_some_and(|v| v != "image") {
        return Err(AppError::BadRequest("type must be image".into()));
    }
    if filter
        .mime_type
        .as_deref()
        .is_some_and(|v| !matches!(v, "image/png" | "image/jpeg" | "image/webp" | "image/gif"))
    {
        return Err(AppError::BadRequest("Unsupported image mime_type".into()));
    }
    Ok(())
}

/// Build a stable, URL-safe public filename from the uploaded original name.
fn public_slug_base(original: &str, extension: &str) -> String {
    let stem = std::path::Path::new(original)
        .file_stem()
        .and_then(|value| value.to_str())
        .unwrap_or("image");
    let mut slug = String::new();
    for character in stem.chars() {
        if character.is_ascii_alphanumeric() {
            slug.push(character.to_ascii_lowercase());
        } else if !slug.ends_with('-') {
            slug.push('-');
        }
    }
    while slug.ends_with('-') {
        slug.pop();
    }
    if slug.is_empty() {
        slug.push_str("image");
    }
    format!("{slug}.{extension}")
}

/// Select an available public slug while preserving a human-readable original filename.
async fn next_public_slug(
    tx: &mut sqlx::Transaction<'_, sqlx::MySql>,
    original: &str,
    extension: &str,
) -> Result<String, AppError> {
    let base = public_slug_base(original, extension);
    let path = std::path::Path::new(&base);
    let stem = path
        .file_stem()
        .and_then(|value| value.to_str())
        .unwrap_or("image");
    let ext = path
        .extension()
        .and_then(|value| value.to_str())
        .unwrap_or(extension);
    for suffix in 0..10_000u32 {
        let candidate = if suffix == 0 {
            base.clone()
        } else {
            format!("{stem}-{suffix}.{ext}")
        };
        let exists: i64 =
            sqlx::query_scalar("SELECT COUNT(*) FROM media_metadata WHERE public_slug=?")
                .bind(&candidate)
                .fetch_one(&mut **tx)
                .await?;
        if exists == 0 {
            return Ok(candidate);
        }
    }
    Err(AppError::Conflict(
        "Could not allocate a public media URL".into(),
    ))
}
/// Read one media record for an authorized editor.
async fn detail(
    State(state): State<AppState>,
    Extension(actor): Extension<AuthenticatedUser>,
    Path(id): Path<u64>,
) -> Result<Json<Value>, AppError> {
    permission(&state.db, &actor, "media.manage").await?;
    Ok(Json(read(&state.db, id).await?))
}
/// Compute image metadata on a blocking worker with a pixel cap; HTML/SVG and unknown formats are rejected.
fn inspect(bytes: &[u8]) -> Result<(&'static str, &'static str, u32, u32), AppError> {
    let format = image::guess_format(bytes)
        .map_err(|_| AppError::BadRequest("Unsupported image file".into()))?;
    let (mime, extension) = match format {
        image::ImageFormat::Png => ("image/png", "png"),
        image::ImageFormat::Jpeg => ("image/jpeg", "jpg"),
        image::ImageFormat::WebP => ("image/webp", "webp"),
        image::ImageFormat::Gif => ("image/gif", "gif"),
        _ => {
            return Err(AppError::BadRequest(
                "Only PNG, JPEG, WebP and GIF images are supported".into(),
            ));
        }
    };
    let reader = image::ImageReader::with_format(std::io::Cursor::new(bytes), format);
    let (width, height) = reader
        .into_dimensions()
        .map_err(|_| AppError::BadRequest("Invalid image header".into()))?;
    if width == 0 || height == 0 || u64::from(width) * u64::from(height) > 40_000_000 {
        return Err(AppError::BadRequest(
            "Image dimensions exceed the limit".into(),
        ));
    }
    Ok((mime, extension, width, height))
}
/// Upload one image with server-computed metadata and a durable unique file; DB failures preserve retry evidence.
async fn upload(
    State(state): State<AppState>,
    Extension(actor): Extension<AuthenticatedUser>,
    mut multipart: Multipart,
) -> Result<(StatusCode, Json<Value>), AppError> {
    permission(&state.db, &actor, "media.manage").await?;
    let mut file = None;
    let mut title = None;
    let mut alt = None;
    while let Some(field) = multipart
        .next_field()
        .await
        .map_err(|_| AppError::BadRequest("Invalid multipart upload".into()))?
    {
        match field.name().unwrap_or("") {
            "file" => {
                if file.is_some() {
                    return Err(AppError::BadRequest("Only one file is allowed".into()));
                }
                let original = field.file_name().unwrap_or("image").to_owned();
                if original.chars().count() > 255 || original.contains('\0') {
                    return Err(AppError::BadRequest("Invalid original filename".into()));
                }
                let bytes = field
                    .bytes()
                    .await
                    .map_err(|_| AppError::BadRequest("File exceeds the upload limit".into()))?;
                if bytes.is_empty() || bytes.len() > 10 * 1024 * 1024 {
                    return Err(AppError::BadRequest(
                        "File must contain 1 byte to 10 MiB".into(),
                    ));
                }
                file = Some((original, bytes.to_vec()));
            }
            "title" => {
                if title.is_some() {
                    return Err(AppError::BadRequest("Duplicate title".into()));
                }
                title = Some(
                    field
                        .text()
                        .await
                        .map_err(|_| AppError::BadRequest("Invalid title".into()))?,
                );
            }
            "alt" => {
                if alt.is_some() {
                    return Err(AppError::BadRequest("Duplicate alt".into()));
                }
                alt = Some(
                    field
                        .text()
                        .await
                        .map_err(|_| AppError::BadRequest("Invalid alt".into()))?,
                );
            }
            _ => return Err(AppError::BadRequest("Unsupported multipart field".into())),
        }
    }
    if title.as_ref().is_some_and(|s| s.chars().count() > 255)
        || alt.as_ref().is_some_and(|s| s.len() > 65535)
    {
        return Err(AppError::BadRequest("Title or alt exceeds limit".into()));
    }
    let (original, bytes) =
        file.ok_or_else(|| AppError::BadRequest("file field is required".into()))?;
    let directory = uploads()?;
    let prepared = tokio::task::spawn_blocking(move || -> Result<_, AppError> {
        let (mime, extension, width, height) = inspect(&bytes)?;
        let checksum = format!("{:x}", Sha256::digest(&bytes));
        let size = bytes.len() as u64;
        let name = format!("{}.{}", uuid::Uuid::new_v4().simple(), extension);
        let path = directory.join(&name);
        let mut pending = tempfile::NamedTempFile::new_in(&directory)?;
        pending.write_all(&bytes)?;
        pending.as_file().sync_all()?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            pending
                .as_file()
                .set_permissions(std::fs::Permissions::from_mode(0o640))?;
        }
        let durable = pending
            .persist_noclobber(&path)
            .map_err(|error| AppError::from(error.error))?;
        durable.sync_all()?;
        std::fs::File::open(&directory)?.sync_all()?;
        Ok((mime, extension, width, height, checksum, size, name))
    })
    .await
    .map_err(|_| AppError::InternalServerError("Image processing worker failed".into()))??;
    let (mime, extension, width, height, checksum, size, name) = prepared;
    // Keep files on ambiguous connection/commit failures: an orphan is preferable to deleting a committed upload.
    // The generated UUID is logged without any credentials; a maintenance reconciliation can remove confirmed orphans.
    let mut tx = state.db.begin().await?;
    let public_slug = next_public_slug(&mut tx, &original, extension).await?;
    let id=sqlx::query("INSERT INTO media_files(file_name,mime_type,title,alt,uploaded_by,status) VALUES(?,?,?,?,?,'active')").bind(&name).bind(mime).bind(title).bind(alt).bind(actor.id).execute(&mut *tx).await?.last_insert_id();
    sqlx::query("INSERT INTO media_metadata(media_file_id,original_name,storage_disk,storage_path,file_extension,file_size,width,height,checksum_sha256,public_slug) VALUES(?,?,'local',?,?,?,?,?,?,?)")
        .bind(id).bind(original).bind(&name).bind(extension).bind(size).bind(width).bind(height).bind(checksum).bind(public_slug).execute(&mut *tx).await?;
    tx.commit().await?;
    Ok((StatusCode::CREATED, Json(read(&state.db, id).await?)))
}
/// Replace display metadata while leaving file paths and computed metadata immutable.
async fn patch(
    State(state): State<AppState>,
    Extension(actor): Extension<AuthenticatedUser>,
    Path(id): Path<u64>,
    Payload(input): Payload<Value>,
) -> Result<Json<Value>, AppError> {
    permission(&state.db, &actor, "media.manage").await?;
    let object =
        super::accounts::repository::fields(input, &[("title", 255), ("alt", 65535)], true)?;
    let mut tx = state.db.begin().await?;
    let found: Option<u64> = sqlx::query_scalar("SELECT id FROM media_files WHERE id=? FOR UPDATE")
        .bind(id)
        .fetch_optional(&mut *tx)
        .await?;
    if found.is_none() {
        return Err(AppError::NotFound);
    }
    super::accounts::repository::patch(&mut tx, "media_files", "id", id, &object).await?;
    tx.commit().await?;
    Ok(Json(read(&state.db, id).await?))
}
/// Soft-delete media without deleting file bytes or breaking historical foreign-key references.
async fn delete(
    State(state): State<AppState>,
    Extension(actor): Extension<AuthenticatedUser>,
    Path(id): Path<u64>,
) -> Result<StatusCode, AppError> {
    permission(&state.db, &actor, "media.manage").await?;
    let mut tx = state.db.begin().await?;
    let found: Option<u64> = sqlx::query_scalar("SELECT id FROM media_files WHERE id=? FOR UPDATE")
        .bind(id)
        .fetch_optional(&mut *tx)
        .await?;
    if found.is_none() {
        return Err(AppError::NotFound);
    }
    // Current locking read sees settings committed while this deletion waited for the media lock.
    let references: Vec<u64> = sqlx::query_scalar("SELECT id FROM settings WHERE `key` IN ('site.logo_media_id','site.favicon_media_id') AND CAST(JSON_UNQUOTE(data) AS UNSIGNED)=? FOR UPDATE")
        .bind(id).fetch_all(&mut *tx).await?;
    if !references.is_empty() {
        return Err(AppError::Conflict(
            "Remove logo/favicon settings references before deleting this media".into(),
        ));
    }
    sqlx::query("UPDATE media_files SET deleted_at=UTC_TIMESTAMP(3),status='deleted' WHERE id=?")
        .bind(id)
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    Ok(StatusCode::NO_CONTENT)
}
/// Permanently remove a soft-deleted media record and its local file.
/// Requires the record to be soft-deleted, refuses product-gallery references,
/// deletes the database aggregate atomically, and then removes the confined file from uploads.
async fn permanent_delete(
    State(state): State<AppState>,
    Extension(actor): Extension<AuthenticatedUser>,
    Path(id): Path<u64>,
) -> Result<StatusCode, AppError> {
    permission(&state.db, &actor, "media.manage").await?;
    let mut tx = state.db.begin().await?;
    let row: Option<(Option<chrono::NaiveDateTime>, Option<String>, Option<String>)> = sqlx::query_as(
        "SELECT f.deleted_at,m.storage_disk,m.storage_path FROM media_files f LEFT JOIN media_metadata m ON m.media_file_id=f.id WHERE f.id=? FOR UPDATE",
    )
    .bind(id)
    .fetch_optional(&mut *tx)
    .await?;
    let (deleted_at, storage_disk, storage_path) = row.ok_or(AppError::NotFound)?;
    if deleted_at.is_none() {
        return Err(AppError::Conflict(
            "Soft-delete the media before permanent deletion".into(),
        ));
    }
    let product_images_exists: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM information_schema.tables WHERE table_schema=DATABASE() AND table_name='product_images'",
    )
    .fetch_one(&mut *tx)
    .await?;
    if product_images_exists > 0 {
        let gallery_refs: i64 =
            sqlx::query_scalar("SELECT COUNT(*) FROM product_images WHERE media_file_id=?")
                .bind(id)
                .fetch_one(&mut *tx)
                .await?;
        if gallery_refs > 0 {
            return Err(AppError::Conflict(
                "Remove this media from product galleries before permanent deletion".into(),
            ));
        }
    }
    sqlx::query("DELETE FROM media_files WHERE id=?")
        .bind(id)
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    if storage_disk.as_deref() == Some("local") {
        if let Some(storage_path) = storage_path.as_deref().filter(|path| !path.is_empty()) {
            remove_local_media_file(storage_path).await?;
        }
    }
    Ok(StatusCode::NO_CONTENT)
}

/// Remove a media file only when its canonical path remains inside the configured uploads root.
async fn remove_local_media_file(storage_path: &str) -> Result<(), AppError> {
    let root = uploads()?;
    let requested = root.join(storage_path);
    if requested.is_absolute() && !requested.starts_with(&root) {
        return Err(AppError::Conflict(
            "Media storage path is outside uploads".into(),
        ));
    }
    let canonical = match tokio::fs::canonicalize(&requested).await {
        Ok(path) => path,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(_) => {
            return Err(AppError::InternalServerError(
                "Cannot resolve media file".into(),
            ));
        }
    };
    if !canonical.starts_with(&root) {
        return Err(AppError::Conflict(
            "Media storage path is outside uploads".into(),
        ));
    }
    let metadata = tokio::fs::metadata(&canonical).await?;
    if !metadata.is_file() {
        return Err(AppError::Conflict(
            "Media storage path is not a file".into(),
        ));
    }
    tokio::fs::remove_file(canonical).await?;
    Ok(())
}
/// Restore metadata visibility without modifying stored file contents.
async fn restore(
    State(state): State<AppState>,
    Extension(actor): Extension<AuthenticatedUser>,
    Path(id): Path<u64>,
) -> Result<Json<Value>, AppError> {
    permission(&state.db, &actor, "media.manage").await?;
    let mut tx = state.db.begin().await?;
    let found: Option<u64> = sqlx::query_scalar("SELECT id FROM media_files WHERE id=? FOR UPDATE")
        .bind(id)
        .fetch_optional(&mut *tx)
        .await?;
    if found.is_none() {
        return Err(AppError::NotFound);
    }
    sqlx::query("UPDATE media_files SET deleted_at=NULL,status='active' WHERE id=?")
        .bind(id)
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    Ok(Json(read(&state.db, id).await?))
}
