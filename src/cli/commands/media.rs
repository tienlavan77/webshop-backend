//! CLI repair for imported media files and site uploads storage.
//! Đọc source URL, tải file vào uploads và cập nhật metadata media theo site.

use super::migration_config::{self, ConfigLocation};
use crate::shared::error::AppError;
use clap::Args;
use reqwest::header::HOST;
use sha2::{Digest, Sha256};
use sqlx::mysql::MySqlPoolOptions;
use std::{
    path::{Path, PathBuf},
    time::Duration,
};
use tokio::io::AsyncWriteExt;

/// Select a site environment and whether media repair should write files/database rows.
#[derive(Debug, Args)]
pub struct MediaArgs {
    #[arg(long, conflicts_with = "env_file")]
    pub site: Option<String>,
    #[arg(long)]
    pub env_file: Option<PathBuf>,
    #[arg(long)]
    pub confirm: bool,
    /// Show planned downloads without writing files or database rows.
    #[arg(long, conflicts_with = "confirm")]
    pub check: bool,
    #[arg(long, default_value_t = 100)]
    pub limit: u64,
}

/// Download source media into the selected uploads root and update local metadata.
pub async fn execute(args: MediaArgs) -> Result<(), AppError> {
    let path = ConfigLocation {
        site: args.site,
        env_file: args.env_file,
    }
    .resolve()?;
    let values = migration_config::read(&path)?;
    let database_url = values
        .get("DATABASE_URL")
        .ok_or_else(|| AppError::BadRequest("Selected runtime file has no DATABASE_URL".into()))?;
    let uploads_value = values
        .get("UPLOADS_DIR")
        .ok_or_else(|| AppError::BadRequest("UPLOADS_DIR is required".into()))?;
    let uploads = configured_path(
        path.parent()
            .ok_or_else(|| AppError::BadRequest("Environment directory missing".into()))?,
        uploads_value,
    )?;
    tokio::fs::create_dir_all(uploads.join("media")).await?;
    let pool = MySqlPoolOptions::new()
        .max_connections(2)
        .connect(database_url)
        .await
        .map_err(|_| {
            AppError::BadRequest("Cannot connect to selected database; credentials hidden".into())
        })?;
    let limit = args.limit.clamp(1, 10_000);
    let rows: Vec<(u64, String, String, Option<String>, Option<String>, Option<String>)> = sqlx::query_as("SELECT f.id,f.file_name,f.source_url,m.storage_disk,m.storage_path,m.file_extension FROM media_files f JOIN media_metadata m ON m.media_file_id=f.id WHERE f.deleted_at IS NULL AND (m.storage_disk <> 'local' OR m.storage_path IS NULL OR m.storage_path='') AND f.source_url IS NOT NULL ORDER BY f.id LIMIT ?")
        .bind(limit).fetch_all(&pool).await?;
    let mut copied = 0u64;
    let mut skipped = 0u64;
    let mut failures = Vec::new();
    let client = reqwest::Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::limited(5))
        .connect_timeout(Duration::from_secs(5))
        .timeout(Duration::from_secs(60))
        .build()
        .map_err(|e| AppError::InternalServerError(e.to_string()))?;
    let local_client = reqwest::Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::limited(5))
        .connect_timeout(Duration::from_secs(5))
        .timeout(Duration::from_secs(60))
        .danger_accept_invalid_certs(true)
        .build()
        .map_err(|e| AppError::InternalServerError(e.to_string()))?;
    for (id, file_name, source_url, old_disk, old_path, old_ext) in rows {
        let (download_url, host_override) = match normalize_source_url(&source_url) {
            Ok(value) => value,
            Err(error) => {
                eprintln!("skipped media_id={id}: {error}");
                skipped += 1;
                failures.push((id, error));
                continue;
            }
        };
        let relative = match safe_relative(&old_path, &file_name, id) {
            Ok(value) => value,
            Err(error) => {
                eprintln!("skipped media_id={id}: {error:?}");
                skipped += 1;
                failures.push((id, format!("{error:?}")));
                continue;
            }
        };
        let destination = uploads.join("media").join(&relative);
        if !args.confirm {
            println!(
                "would download media_id={id} url={download_url} -> media/{}",
                relative.display()
            );
            skipped += 1;
            continue;
        }
        let result: Result<(), String> = async {
            if let Some(parent) = destination.parent() {
                tokio::fs::create_dir_all(parent).await.map_err(|e| e.to_string())?;
            }
            let request = if let Some(host) = &host_override {
                local_client.get(&download_url).header(HOST, host)
            } else {
                client.get(&download_url)
            };
            let response = request.send().await.map_err(|e| e.to_string())?.error_for_status().map_err(|e| e.to_string())?;
            let bytes = response.bytes().await.map_err(|e| e.to_string())?;
            if bytes.is_empty() || bytes.len() > 100 * 1024 * 1024 { return Err("invalid or oversized media".into()); }
            let mut hash = Sha256::new(); hash.update(&bytes); let checksum = format!("{:x}", hash.finalize());
            if destination.exists() {
                let existing = tokio::fs::read(&destination).await.map_err(|e| e.to_string())?;
                let mut h = Sha256::new(); h.update(&existing);
                if format!("{:x}", h.finalize()) != checksum { return Err("destination differs; preserved".into()); }
            } else {
                let temporary = destination.with_extension("part");
                let mut file = tokio::fs::File::create(&temporary).await.map_err(|e| e.to_string())?;
                file.write_all(&bytes).await.map_err(|e| e.to_string())?; file.sync_all().await.map_err(|e| e.to_string())?;
                tokio::fs::rename(temporary, &destination).await.map_err(|e| e.to_string())?;
            }
            let extension = old_ext.clone().or_else(|| Path::new(&file_name).extension().and_then(|v| v.to_str()).map(str::to_ascii_lowercase));
            sqlx::query("UPDATE media_metadata SET storage_disk='local',storage_path=?,file_size=?,checksum_sha256=?,file_extension=COALESCE(?,file_extension),updated_at=updated_at WHERE media_file_id=?").bind(format!("media/{}",relative.display())).bind(bytes.len() as u64).bind(checksum).bind(extension).bind(id).execute(&pool).await.map_err(|e| e.to_string())?;
            Ok(())
        }.await;
        if let Err(error) = result {
            eprintln!("skipped media_id={id}: {error}");
            skipped += 1;
            failures.push((id, error));
            continue;
        }
        println!("downloaded media_id={id} -> media/{}", relative.display());
        copied += 1;
        let _ = old_disk;
    }
    println!(
        "Media repair complete: copied={copied}, skipped={skipped}, failures={}",
        failures.len()
    );
    Ok(())
}

/// Rewrite only the known legacy API host while preserving path, query and fragment.
fn normalize_source_url(source: &str) -> Result<(String, Option<String>), String> {
    let mut url = url::Url::parse(source).map_err(|_| "invalid source URL".to_owned())?;
    let mut host_override = None;
    if url.host_str() == Some("plugins.local") {
        host_override = Some("plugins.local".to_owned());
        url.set_scheme("https")
            .map_err(|_| "cannot rewrite local source URL scheme".to_owned())?;
        url.set_host(Some("127.0.0.1"))
            .map_err(|_| "cannot rewrite local source URL host".to_owned())?;
    }
    if url.host_str() == Some("api.tinsinhphat.com") {
        url.set_host(Some("tinsinhphat.com"))
            .map_err(|_| "cannot rewrite source URL host".to_owned())?;
    }
    Ok((url.to_string(), host_override))
}

/// Resolve a configured uploads path relative to the selected environment file.
fn configured_path(base: &Path, value: &str) -> Result<PathBuf, AppError> {
    let path = Path::new(value);
    if value.is_empty()
        || path
            .components()
            .any(|c| matches!(c, std::path::Component::ParentDir))
    {
        return Err(AppError::BadRequest("Invalid UPLOADS_DIR".into()));
    }
    Ok(if path.is_absolute() {
        path.to_path_buf()
    } else {
        base.join(path)
    })
}

/// Preserve the source relative path while preventing traversal and absolute paths.
fn safe_relative(old_path: &Option<String>, file_name: &str, id: u64) -> Result<PathBuf, AppError> {
    let raw = old_path.as_deref().unwrap_or(file_name);
    let path = Path::new(raw);
    if path.is_absolute()
        || path
            .components()
            .any(|c| matches!(c, std::path::Component::ParentDir))
    {
        return Err(AppError::BadRequest(format!(
            "media {id} has unsafe source path"
        )));
    }
    let clean = path
        .iter()
        .filter_map(|v| v.to_str())
        .filter(|v| !v.is_empty())
        .collect::<PathBuf>();
    if clean.as_os_str().is_empty() {
        return Err(AppError::BadRequest(format!(
            "media {id} has empty source path"
        )));
    }
    Ok(clean)
}
