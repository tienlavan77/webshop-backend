//! Bounded local/HTTP media ingestion into configured storage, using immutable content-addressed files.
//! Redirects require explicit allowed hosts; preflight uses temporary files outside destination storage.

use super::super::source::WordPressSource;
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeSet,
    io::{Read, Write},
    path::{Component, Path, PathBuf},
    time::Duration,
};

/// Runtime storage settings isolated to the selected environment file.
pub struct Storage {
    pub mode: String,
    pub root: Option<PathBuf>,
    pub source_root: Option<PathBuf>,
    pub base_url: Option<String>,
    hosts: BTreeSet<String>,
    limit: u64,
}

/// Verified source bytes and optional image dimensions; temporary content is deleted on drop.
pub struct Evidence {
    pub file: tempfile::NamedTempFile,
    pub hash: String,
    pub size: u64,
    pub width: Option<u32>,
    pub height: Option<u32>,
    pub mime: String,
    pub extension: String,
}

/// Resolve relative storage roots against the selected dotenv directory, never request input.
pub(crate) fn configured_path(base: &Path, value: &str) -> Result<PathBuf, String> {
    let path = Path::new(value);
    if value.is_empty() || path.components().any(|c| matches!(c, Component::ParentDir)) {
        return Err("invalid configured storage root".into());
    }
    Ok(if path.is_absolute() {
        path.to_path_buf()
    } else {
        base.join(path)
    })
}

impl Storage {
    /// Load an explicit ingestion mode and bounded host policy; database-only is the default.
    pub fn load(source: &WordPressSource) -> Result<Self, String> {
        let (values, base) = source.runtime();
        let mode = values
            .get("WP_MEDIA_MODE")
            .cloned()
            .unwrap_or_else(|| "database".into());
        if !["database", "http", "copy"].contains(&mode.as_str()) {
            return Err("WP_MEDIA_MODE must be database, http or copy".into());
        }
        let limit = values
            .get("WP_MEDIA_MAX_BYTES")
            .map(|v| v.parse::<u64>())
            .transpose()
            .map_err(|_| "invalid WP_MEDIA_MAX_BYTES")?
            .unwrap_or(10 * 1024 * 1024);
        if limit == 0 || limit > 100 * 1024 * 1024 {
            return Err("WP_MEDIA_MAX_BYTES must be 1..104857600".into());
        }
        let root = values
            .get("UPLOADS_DIR")
            .map(|s| configured_path(base, s))
            .transpose()?;
        let source_root = values
            .get("WP_UPLOADS_ROOT")
            .map(|s| configured_path(base, s))
            .transpose()?;
        let base_url = values.get("WP_UPLOADS_BASE_URL").cloned();
        let hosts = values
            .get("WP_MEDIA_ALLOWED_HOSTS")
            .map(|s| {
                s.split(',')
                    .map(|s| s.trim().to_ascii_lowercase())
                    .filter(|s| !s.is_empty())
                    .collect()
            })
            .unwrap_or_default();
        if mode != "database" && root.is_none() {
            return Err("UPLOADS_DIR is required for media file ingestion".into());
        }
        if mode == "copy" && source_root.is_none() {
            return Err("WP_UPLOADS_ROOT required for copy mode".into());
        }
        let result = Self {
            mode,
            root,
            source_root,
            base_url,
            hosts,
            limit,
        };
        if result.mode == "http" && result.hosts.is_empty() {
            return Err(
                "HTTP media requires explicit WP_MEDIA_ALLOWED_HOSTS (comma-separated hosts)"
                    .into(),
            );
        }
        Ok(result)
    }

    /// Select a verified uploads base URL plus safe relative path, falling back to attachment guid.
    pub fn url(&self, path: &str, guid: &str) -> Result<url::Url, String> {
        let raw = if let Some(base) = &self.base_url {
            let base = url::Url::parse(&format!("{}/", base.trim_end_matches('/')))
                .map_err(|_| "invalid WP_UPLOADS_BASE_URL")?;
            base.join(path).map_err(|_| "invalid attachment URL")?
        } else {
            url::Url::parse(guid).map_err(|_| "attachment has no usable URL")?
        };
        self.check_url(&raw)?;
        Ok(raw)
    }

    /// Validate every request/redirect against the configured exact host allowlist.
    fn check_url(&self, url: &url::Url) -> Result<(), String> {
        if !matches!(url.scheme(), "https" | "http")
            || !url.username().is_empty()
            || url.password().is_some()
            || !url
                .host_str()
                .is_some_and(|s| self.hosts.contains(&s.to_ascii_lowercase()))
        {
            return Err("media URL host/scheme/credentials are not allowed".into());
        }
        Ok(())
    }

    /// Download with bounded retries/redirects or copy confined local bytes into OS scratch storage.
    pub async fn fetch(&self, path: &str, guid: &str) -> Result<Evidence, String> {
        if self.mode == "copy" {
            let root = self
                .source_root
                .as_ref()
                .ok_or("missing source root")?
                .canonicalize()
                .map_err(|_| "source root unavailable")?;
            let file = root
                .join(path)
                .canonicalize()
                .map_err(|_| "source file missing")?;
            if !file.starts_with(root) {
                return Err("source file escapes uploads root".into());
            }
            let limit = self.limit;
            return tokio::task::spawn_blocking(move || {
                let mut input = std::fs::File::open(file).map_err(|_| "source file unreadable")?;
                let before = input.metadata().map_err(|_| "cannot stat source file")?;
                if !before.is_file() || before.len() > limit {
                    return Err("source file exceeds limit or is not regular".into());
                }
                let mut temp =
                    tempfile::NamedTempFile::new().map_err(|_| "cannot create scratch file")?;
                std::io::copy(&mut (&mut input).take(limit + 1), &mut temp)
                    .map_err(|_| "cannot copy source file")?;
                let after = input.metadata().map_err(|_| "cannot stat source file")?;
                if before.len() != after.len() || before.modified().ok() != after.modified().ok() {
                    return Err("source file changed while reading".into());
                }
                inspect(temp, limit)
            })
            .await
            .map_err(|_| "local media inspection task failed")?;
        }
        let start = self.url(path, guid)?;
        let client = reqwest::Client::builder()
            .no_proxy()
            .redirect(reqwest::redirect::Policy::none())
            .connect_timeout(Duration::from_secs(5))
            .timeout(Duration::from_secs(30))
            .build()
            .map_err(|_| "cannot initialize media HTTP client")?;
        for attempt in 0..3 {
            let mut current = start.clone();
            let result = async {
                for _ in 0..=5 {
                    self.check_url(&current)?;
                    let mut response = client
                        .get(current.clone())
                        .send()
                        .await
                        .map_err(|_| "retryable download network failure".to_string())?;
                    if response.status().is_redirection() {
                        let location = response
                            .headers()
                            .get(reqwest::header::LOCATION)
                            .and_then(|v| v.to_str().ok())
                            .ok_or("redirect missing location")?;
                        let next = current.join(location).map_err(|_| "invalid redirect")?;
                        if current.scheme() == "https" && next.scheme() != "https" {
                            return Err("unsafe HTTPS redirect downgrade".into());
                        }
                        self.check_url(&next)?;
                        current = next;
                        continue;
                    }
                    let status = response.status();
                    if status.as_u16() == 429 || status.is_server_error() {
                        return Err("retryable HTTP status".into());
                    }
                    if !status.is_success() {
                        return Err(format!("media HTTP {}", status.as_u16()));
                    }
                    if response.content_length().is_some_and(|s| s > self.limit) {
                        return Err("download exceeds media size limit".into());
                    }
                    let mut temp = tempfile::NamedTempFile::new()
                        .map_err(|_| "cannot create scratch download")?;
                    let mut size = 0u64;
                    while let Some(chunk) = response
                        .chunk()
                        .await
                        .map_err(|_| "retryable interrupted download")?
                    {
                        size += chunk.len() as u64;
                        if size > self.limit {
                            return Err("download exceeds media size limit".into());
                        }
                        temp.write_all(&chunk)
                            .map_err(|_| "cannot write scratch download")?;
                    }
                    return inspect(temp, self.limit);
                }
                Err("too many media redirects".into())
            }
            .await;
            match result {
                Err(ref error) if error.starts_with("retryable") && attempt < 2 => {
                    tokio::time::sleep(Duration::from_millis(250 * (1 << attempt))).await
                }
                _ => return result,
            }
        }
        Err("download retry limit reached".into())
    }

    /// Publish immutable bytes with no-clobber semantics; failed DB writes may leave reusable bytes.
    pub fn publish(
        &self,
        evidence: &Evidence,
        source: &str,
        sid: u64,
        confirm: bool,
    ) -> Result<String, String> {
        let relative = format!(
            "media/{}-{sid}-{}.{}",
            &source[..16],
            evidence.hash,
            evidence.extension
        );
        if !confirm {
            return Ok(relative);
        }
        let root = self.root.as_ref().ok_or("UPLOADS_DIR missing")?;
        std::fs::create_dir_all(root).map_err(|_| "cannot create uploads root")?;
        let root = root
            .canonicalize()
            .map_err(|_| "uploads root unavailable")?;
        let directory = root.join("media");
        if directory
            .symlink_metadata()
            .is_ok_and(|m| !m.is_dir() || m.file_type().is_symlink())
        {
            return Err("media storage must be a real directory".into());
        }
        std::fs::create_dir_all(&directory).map_err(|_| "cannot create media directory")?;
        let destination = root.join(&relative);
        if destination.exists() {
            verify_local(&root, &relative, &evidence.hash, evidence.size)?;
            return Ok(relative);
        }
        let mut staged =
            tempfile::NamedTempFile::new_in(&directory).map_err(|_| "cannot stage media")?;
        let mut input =
            std::fs::File::open(evidence.file.path()).map_err(|_| "scratch file missing")?;
        std::io::copy(&mut input, &mut staged).map_err(|_| "cannot stage media bytes")?;
        staged
            .as_file()
            .sync_all()
            .map_err(|_| "cannot sync staged media")?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            staged
                .as_file()
                .set_permissions(std::fs::Permissions::from_mode(0o644))
                .map_err(|_| "cannot set media permissions")?;
        }
        match staged.persist_noclobber(&destination) {
            Ok(_) => {}
            Err(e) if e.error.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(_) => return Err("cannot publish media".into()),
        }
        std::fs::File::open(directory)
            .and_then(|f| f.sync_all())
            .map_err(|_| "cannot sync media directory")?;
        verify_local(&root, &relative, &evidence.hash, evidence.size)?;
        Ok(relative)
    }
}

/// Decode image bytes with bounded allocation; use verified format rather than headers/extensions.
fn inspect(file: tempfile::NamedTempFile, limit: u64) -> Result<Evidence, String> {
    let size = file
        .as_file()
        .metadata()
        .map_err(|_| "cannot stat downloaded file")?
        .len();
    if size == 0 || size > limit {
        return Err("download empty or exceeds size limit".into());
    }
    let mut reader = image::ImageReader::open(file.path())
        .map_err(|_| "cannot inspect image")?
        .with_guessed_format()
        .map_err(|_| "invalid image format")?;
    let format = reader
        .format()
        .ok_or("download is not a supported image (possibly HTML/login page)")?;
    let (mime, extension) = match format {
        image::ImageFormat::Png => ("image/png", "png"),
        image::ImageFormat::Jpeg => ("image/jpeg", "jpg"),
        image::ImageFormat::WebP => ("image/webp", "webp"),
        image::ImageFormat::Gif => ("image/gif", "gif"),
        _ => return Err("unsupported downloaded image format".into()),
    };
    let mut bounds = image::Limits::default();
    bounds.max_image_width = Some(16384);
    bounds.max_image_height = Some(16384);
    bounds.max_alloc = Some(128 * 1024 * 1024);
    reader.limits(bounds);
    let decoded = reader
        .decode()
        .map_err(|_| "image decode failed or exceeds limits")?;
    let (hash, observed) = hash_file(file.path(), limit)?;
    if observed != size {
        return Err("scratch file changed".into());
    }
    Ok(Evidence {
        file,
        hash,
        size,
        width: Some(decoded.width()),
        height: Some(decoded.height()),
        mime: mime.into(),
        extension: extension.into(),
    })
}

/// Stream hash regular files without accepting symlink storage paths or unbounded reads.
fn hash_file(path: &Path, limit: u64) -> Result<(String, u64), String> {
    if path
        .symlink_metadata()
        .map_err(|_| "media file missing")?
        .file_type()
        .is_symlink()
    {
        return Err("media symlink refused".into());
    }
    let mut file = std::fs::File::open(path).map_err(|_| "media file unreadable")?;
    if !file.metadata().map_err(|_| "cannot stat media")?.is_file() {
        return Err("not a regular media file".into());
    }
    let mut hash = Sha256::new();
    let mut size = 0u64;
    let mut buffer = [0u8; 65536];
    loop {
        let n = file.read(&mut buffer).map_err(|_| "cannot read media")?;
        if n == 0 {
            break;
        }
        size += n as u64;
        if size > limit {
            return Err("local media exceeds expected size".into());
        }
        hash.update(&buffer[..n]);
    }
    Ok((format!("{:x}", hash.finalize()), size))
}

/// Verify saved local bytes under the current uploads root before reusing a completed download.
pub fn verify_local(root: &Path, relative: &str, hash: &str, size: u64) -> Result<(), String> {
    if Path::new(relative)
        .components()
        .any(|c| !matches!(c, Component::Normal(_)))
        || relative.contains('\\')
    {
        return Err("unsafe stored media path".into());
    }
    let root = root
        .canonicalize()
        .map_err(|_| "uploads root unavailable")?;
    let path = root.join(relative);
    let resolved = path
        .canonicalize()
        .map_err(|_| "local media file missing")?;
    if !resolved.starts_with(&root) {
        return Err("stored media escapes uploads root".into());
    }
    let (actual, actual_size) = hash_file(&path, size)?;
    if actual != hash || actual_size != size {
        return Err("local media checksum mismatch".into());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Reject HTML, redirects outside the allowlist and payloads over the configured limit.
    #[tokio::test]
    async fn downloads_reject_invalid_bytes_and_redirects() {
        use axum::{
            Router,
            http::{StatusCode, header},
            routing::get,
        };
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let app = Router::new()
            .route("/html", get(|| async { "<html>login</html>" }))
            .route(
                "/redirect",
                get(|| async {
                    (
                        StatusCode::FOUND,
                        [(header::LOCATION, "http://untrusted.invalid/file")],
                    )
                }),
            )
            .route("/huge", get(|| async { vec![0u8; 128] }));
        let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        let storage = Storage {
            mode: "http".into(),
            root: None,
            source_root: None,
            base_url: None,
            hosts: BTreeSet::from(["127.0.0.1".into()]),
            limit: 64,
        };
        for name in ["html", "redirect", "huge"] {
            assert!(
                storage
                    .fetch(name, &format!("http://127.0.0.1:{port}/{name}"))
                    .await
                    .is_err()
            );
        }
        assert!(
            storage
                .check_url(&url::Url::parse("http://user:secret@127.0.0.1/file").unwrap())
                .is_err()
        );
        assert_eq!(
            configured_path(Path::new("/fixture/site"), "uploads").unwrap(),
            PathBuf::from("/fixture/site/uploads")
        );
        assert!(configured_path(Path::new("/fixture/site"), "../escape").is_err());
        server.abort();
    }
}
