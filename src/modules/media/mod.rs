//! Image media upload and metadata APIs with bounded parsing, immutable storage names and soft deletion.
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
use serde_json::Value;
use sha2::{Digest, Sha256};
use sqlx::MySqlPool;
use std::{io::Write, path::PathBuf};

/// Fixed safe projection excludes storage paths and source credentials.
const MEDIA: &str = "JSON_OBJECT('id',CAST(f.id AS CHAR),'file_name',f.file_name,'mime_type',f.mime_type,'title',f.title,'alt',f.alt,'status',f.status,'deleted',f.deleted_at IS NOT NULL,'uploaded_by',CAST(f.uploaded_by AS CHAR),'metadata',IF(m.id IS NULL,NULL,JSON_OBJECT('original_name',m.original_name,'file_extension',m.file_extension,'file_size',CAST(m.file_size AS CHAR),'width',m.width,'height',m.height,'checksum_sha256',m.checksum_sha256)))";

/// Mount authenticated uploads/editorial metadata; physical paths are never supplied by requests.
pub fn routes(state: AppState) -> Router<AppState> {
    let admin = Router::new()
        .route("/api/admin/media", get(list).post(upload))
        .route(
            "/api/admin/media/{id}",
            get(detail).patch(patch).delete(delete),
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
        serde_json::json!({"id":value["id"],"mime_type":value["mime_type"],"title":value["title"],"alt":value["alt"],"width":value["metadata"]["width"],"height":value["metadata"]["height"],"url":format!("/api/media/{id}/file")}),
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
        std::env::var("UPLOADS_DIR").ok()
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
    Query(page): Query<Pagination>,
) -> Result<Json<Page>, AppError> {
    permission(&state.db, &actor, "media.manage").await?;
    let (page, size, offset) = page.bounds()?;
    let total: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM media_files")
        .fetch_one(&state.db)
        .await?;
    let rows:Vec<String>=sqlx::query_scalar(&format!("SELECT {MEDIA} FROM media_files f LEFT JOIN media_metadata m ON m.media_file_id=f.id ORDER BY f.id DESC LIMIT ? OFFSET ?"))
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
    let id=sqlx::query("INSERT INTO media_files(file_name,mime_type,title,alt,uploaded_by,status) VALUES(?,?,?,?,?,'active')").bind(&name).bind(mime).bind(title).bind(alt).bind(actor.id).execute(&mut *tx).await?.last_insert_id();
    sqlx::query("INSERT INTO media_metadata(media_file_id,original_name,storage_disk,storage_path,file_extension,file_size,width,height,checksum_sha256) VALUES(?,?,'local',?,?,?,?,?,?)")
        .bind(id).bind(original).bind(&name).bind(extension).bind(size).bind(width).bind(height).bind(checksum).execute(&mut *tx).await?;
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
