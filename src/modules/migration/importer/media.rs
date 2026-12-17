//! Contract-driven WordPress media ingestion with one transaction per attachment.
//! Record failures are reported and do not discard earlier commits or block independent attachments.
use super::{
    super::{
        report::MigrationReport,
        source::WordPressSource,
        transformer::php_serialized::{self, Value},
    },
    common,
    media_contract::{self, Contract},
    media_storage::{self, Evidence, Storage},
};
use serde::Serialize;
use sha2::{Digest, Sha256};
use sqlx::{Acquire, Connection, MySqlConnection, MySqlPool, Row};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Component, Path},
};

/// Per-attachment diagnostics omit raw metadata, credentials and potentially signed source URLs.
#[derive(Debug, Clone, Serialize)]
pub struct MediaIssue {
    pub source_id: u64,
    pub code: String,
    pub message: String,
}

/// Truthful counts distinguish planned rows, committed aggregates and unresolved references.
#[derive(Debug, Default, Clone, Serialize)]
pub struct MediaReport {
    pub mode: String,
    pub complete: bool,
    pub planned: u64,
    pub deferred: u64,
    pub defaulted_fields: u64,
    pub downloaded: u64,
    pub reused_local: u64,
    pub pending_uploaded_by: u64,
    pub orphan_metadata: u64,
    pub issues: Vec<MediaIssue>,
}

/// A source snapshot decoded independently so one bad payload does not abort source discovery.
struct Input {
    sid: u64,
    title: String,
    guid: String,
    mime: String,
    status: String,
    author: u64,
    author_missing: bool,
    date: chrono::NaiveDateTime,
    modified: chrono::NaiveDateTime,
    meta: BTreeMap<String, String>,
    data: Technical,
    warnings: Vec<String>,
}

/// Known source metadata; checksum remains absent until real bytes have been inspected.
#[derive(Debug, PartialEq, Serialize)]
struct Technical {
    original: Option<String>,
    path: String,
    extension: Option<String>,
    size: Option<u64>,
    width: Option<u32>,
    height: Option<u32>,
}

/// Accept only bounded relative paths, never traversal, backslashes, NUL or URL delimiters.
fn safe_path(path: &str) -> bool {
    !path.is_empty()
        && path.chars().count() <= 1000
        && !path.contains(['\\', '\0', '?', '#', ':'])
        && Path::new(path)
            .components()
            .all(|c| matches!(c, Component::Normal(_)))
}

/// Decode optional fields conservatively; missing mandatory paths defer only this attachment.
fn technical(
    meta: &BTreeMap<String, String>,
    contract: &Contract,
    warnings: &mut Vec<String>,
) -> Result<Technical, String> {
    let data = match meta
        .get("_wp_attachment_metadata")
        .filter(|v| !v.is_empty())
    {
        Some(raw) => match php_serialized::parse(raw) {
            Ok(Value::Array(map)) => map,
            _ => {
                warnings.push("metadata_invalid: technical fields defaulted to NULL".into());
                BTreeMap::new()
            }
        },
        None => BTreeMap::new(),
    };
    let path = contract
        .meta(meta, "storage_path")?
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
        .or_else(|| match data.get("file") {
            Some(Value::Text(s)) => Some(s.clone()),
            _ => None,
        })
        .ok_or("missing safe storage_path")?;
    if !safe_path(&path) {
        return Err("unsafe attachment path".into());
    }
    let mut number = |key: &str, max: u64| -> Option<u64> {
        match data.get(key) {
            None => None,
            Some(Value::Text(s)) => match s.parse::<u64>() {
                Ok(n) if n <= max => Some(n),
                _ => {
                    warnings.push(format!("invalid {key}: default NULL"));
                    None
                }
            },
            _ => {
                warnings.push(format!("invalid {key}: default NULL"));
                None
            }
        }
    };
    let size = number("filesize", u64::MAX);
    let width = number("width", u32::MAX as u64).map(|n| n as u32);
    let height = number("height", u32::MAX as u64).map(|n| n as u32);
    let original = match data.get("original_image") {
        Some(Value::Text(s)) if !s.contains(['/', '\\', '\0']) && !s.is_empty() => Some(s.clone()),
        _ => Path::new(&path)
            .file_name()
            .and_then(|s| s.to_str())
            .map(str::to_owned),
    };
    let extension = Path::new(&path)
        .extension()
        .and_then(|s| s.to_str())
        .filter(|s| s.chars().count() <= 20)
        .map(str::to_lowercase);
    Ok(Technical {
        original: optional(
            original.as_deref().unwrap_or(""),
            255,
            warnings,
            "original_name",
        ),
        path,
        extension,
        size,
        width,
        height,
    })
}

/// Use NULL rather than truncating optional strings outside the destination column bounds.
fn optional(value: &str, limit: usize, warnings: &mut Vec<String>, field: &str) -> Option<String> {
    if value.is_empty() {
        return None;
    }
    if value.chars().count() > limit || (field == "alt" && value.len() > 65535) {
        warnings.push(format!(
            "{field} exceeds destination capacity: default NULL"
        ));
        None
    } else {
        Some(value.into())
    }
}

/// Prefer source UTC, then local WordPress timezone; missing dates use a fixed valid fallback.
fn date(
    gmt: &str,
    local: &str,
    options: &BTreeMap<String, String>,
    warnings: &mut Vec<String>,
) -> chrono::NaiveDateTime {
    match super::cms::source_timestamp(Some(gmt), Some(local), options)
        .or_else(|_| super::cms::source_timestamp(None, Some(local), options))
    {
        Ok((date, fallback)) => {
            if fallback {
                warnings.push("GMT missing/invalid: normalized source local time".into());
            }
            date
        }
        Err(_) => {
            warnings.push("invalid source timestamp: fixed UTC default used".into());
            chrono::NaiveDateTime::parse_from_str("1970-01-01 00:00:01", "%Y-%m-%d %H:%M:%S")
                .unwrap()
        }
    }
}

/// Read all required inputs in one source snapshot; parse failures are captured per attachment.
async fn load(
    source: &WordPressSource,
    files: &Contract,
    metadata: &Contract,
) -> Result<(Vec<(u64, Result<Input, String>)>, u64), String> {
    let mut conn = source.pool().acquire().await.map_err(common::db_error)?;
    sqlx::query("SET SESSION TRANSACTION ISOLATION LEVEL REPEATABLE READ")
        .execute(&mut *conn)
        .await
        .map_err(common::db_error)?;
    let mut tx = conn.begin().await.map_err(common::db_error)?;
    let prefix = source.prefix();
    let users: Vec<u64> = sqlx::query_scalar(&format!("SELECT ID FROM `{prefix}users`"))
        .fetch_all(&mut *tx)
        .await
        .map_err(common::db_error)?;
    let users: BTreeSet<_> = users.into_iter().collect();
    let options: BTreeMap<String,String>=sqlx::query_as::<_,(String,String)>(&format!("SELECT option_name,option_value FROM `{prefix}options` WHERE option_name IN ('timezone_string','gmt_offset')")).fetch_all(&mut *tx).await.map_err(common::db_error)?.into_iter().collect();
    let orphan: i64=sqlx::query_scalar(&format!("SELECT COUNT(*) FROM `{prefix}postmeta` m LEFT JOIN `{prefix}posts` p ON p.ID=m.post_id WHERE p.ID IS NULL AND m.meta_key IN ('_wp_attached_file','_wp_attachment_metadata','_wp_attachment_image_alt')")).fetch_one(&mut *tx).await.map_err(common::db_error)?;
    let rows = sqlx::query(&format!(
        "SELECT {} FROM `{prefix}posts` WHERE post_type='attachment' ORDER BY ID",
        files.projection()?
    ))
    .fetch_all(&mut *tx)
    .await
    .map_err(common::db_error)?;
    let mut result = Vec::new();
    for row in rows {
        let sid = files
            .text(&row, "source_id")?
            .parse::<u64>()
            .map_err(|_| "invalid attachment ID")?;
        let meta_rows:Vec<(Option<String>,Option<String>)>=sqlx::query_as(&format!("SELECT meta_key,meta_value FROM `{prefix}postmeta` WHERE post_id=? AND meta_key IN ('_wp_attached_file','_wp_attachment_metadata','_wp_attachment_image_alt') ORDER BY meta_id"))
            .bind(sid).fetch_all(&mut *tx).await.map_err(common::db_error)?;
        let input = (|| {
            let mut meta = BTreeMap::new();
            let mut conflicts = BTreeSet::new();
            let mut warnings = Vec::new();
            for (key, value) in meta_rows {
                if let (Some(key), Some(value)) = (key, value) {
                    if meta.get(&key).is_some_and(|old| old != &value) {
                        conflicts.insert(key.clone());
                    }
                    meta.insert(key, value);
                }
            }
            // Ambiguous paths cannot safely identify a file; other fields default without hiding evidence.
            for key in conflicts {
                if key == "_wp_attached_file" {
                    return Err("conflicting attachment paths".into());
                }
                warnings.push(format!("conflicting {key}: optional data defaulted"));
                meta.remove(&key);
            }
            let data = technical(&meta, metadata, &mut warnings)?;
            let author = files.text(&row, "uploaded_by")?.parse().unwrap_or(0);
            let created = date(
                &files.text(&row, "created_at")?,
                row.try_get::<Option<String>, _>("source_local_date")
                    .map_err(common::db_error)?
                    .as_deref()
                    .unwrap_or(""),
                &options,
                &mut warnings,
            );
            let modified = date(
                &files.text(&row, "updated_at")?,
                row.try_get::<Option<String>, _>("source_local_modified")
                    .map_err(common::db_error)?
                    .as_deref()
                    .unwrap_or(""),
                &options,
                &mut warnings,
            );
            Ok(Input {
                sid,
                title: files.text(&row, "title")?,
                guid: files.text(&row, "source_url")?,
                mime: files.text(&row, "mime_type")?,
                status: files.text(&row, "status")?,
                author,
                author_missing: author != 0 && !users.contains(&author),
                date: created,
                modified,
                meta,
                data,
                warnings,
            })
        })();
        result.push((sid, input));
    }
    tx.rollback().await.map_err(common::db_error)?;
    Ok((result, orphan as u64))
}

/// A committed/planned record outcome; no counters are incremented before transaction completion.
struct Outcome {
    existing: bool,
    metadata_existing: bool,
    pending_author: bool,
    downloaded: bool,
    reused: bool,
}

/// Reconcile one attachment, preserving historical fingerprints and upgrading verified source metadata to local.
async fn record(
    conn: &mut MySqlConnection,
    source: &WordPressSource,
    input: &Input,
    storage: &Storage,
    confirm: bool,
    run: &str,
    issues: &mut Vec<MediaIssue>,
) -> Result<Outcome, String> {
    let sid = input.sid;
    // Historical attachment/meta namespaces and fingerprints must remain byte compatible.
    let identity_hash = format!(
        "{:x}",
        Sha256::digest(format!("{sid}:{}:{}", input.guid, input.mime))
    );
    let meta_hash = common::fingerprint(&input.meta)?;
    let existing = common::existing(
        conn,
        source.identity(),
        "attachments",
        sid,
        "media_files",
        &identity_hash,
    )
    .await?;
    let tracked = common::existing(
        conn,
        source.identity(),
        "attachment_metadata",
        sid,
        "media_metadata",
        &meta_hash,
    )
    .await?;
    let mut pending_author = false;
    let author = if input.author == 0 || input.author_missing {
        None
    } else {
        match common::resolve(conn, source.identity(), "users", input.author, "users").await {
            Ok(id) => Some(id),
            Err(error) => {
                pending_author = true;
                issues.push(MediaIssue {
                    source_id: sid,
                    code: "pending_uploaded_by".into(),
                    message: error,
                });
                None
            }
        }
    };
    let mut defaults = Vec::new();
    let title = optional(&input.title, 255, &mut defaults, "title");
    let alt = optional(
        input
            .meta
            .get("_wp_attachment_image_alt")
            .map(String::as_str)
            .unwrap_or(""),
        65535,
        &mut defaults,
        "alt",
    );
    let url = url::Url::parse(&input.guid)
        .ok()
        .filter(|url| {
            matches!(url.scheme(), "http" | "https")
                && url.username().is_empty()
                && url.password().is_none()
                && input.guid.chars().count() <= 1000
        })
        .map(|_| input.guid.clone());
    let source_mime = optional(&input.mime, 150, &mut defaults, "mime_type");
    for message in defaults {
        issues.push(MediaIssue {
            source_id: sid,
            code: "source_defaulted".into(),
            message,
        });
    }
    let old = if let Some(id) = existing {
        sqlx::query("SELECT id,storage_disk,storage_path,original_name,file_extension,file_size,width,height,checksum_sha256 FROM media_metadata WHERE media_file_id=? FOR UPDATE").bind(id).fetch_optional(&mut *conn).await.map_err(common::db_error)?
    } else {
        None
    };
    if let Some(row) = &old {
        if tracked.is_some_and(|id| row.try_get::<u64, _>("id").ok() != Some(id)) {
            return Err("metadata mapping ownership conflicts".into());
        }
    }
    if old.is_none() && tracked.is_some() {
        return Err("tracked metadata is missing".into());
    }
    let mut reused = false;
    let mut evidence: Option<Evidence> = None;
    let mut path = input.data.path.clone();
    let mut disk = "wordpress_source".to_string();
    let mut checksum = None;
    let mut size = input.data.size;
    let mut width = input.data.width;
    let mut height = input.data.height;
    let mut extension = input.data.extension.clone();
    let mut mime = source_mime.clone();
    if storage.mode != "database" {
        if let Some(row) = &old {
            let old_disk: String = row.try_get("storage_disk").map_err(common::db_error)?;
            if old_disk == "local" {
                let stored: String = row.try_get("storage_path").map_err(common::db_error)?;
                let hash: Option<String> =
                    row.try_get("checksum_sha256").map_err(common::db_error)?;
                let bytes: Option<u64> = row.try_get("file_size").map_err(common::db_error)?;
                if let (Some(hash), Some(bytes), Some(root)) = (hash, bytes, storage.root.as_ref())
                {
                    media_storage::verify_local(root, &stored, &hash, bytes)?;
                    path = stored;
                    disk = "local".into();
                    checksum = Some(hash);
                    size = Some(bytes);
                    reused = true;
                    width = row.try_get("width").map_err(common::db_error)?;
                    height = row.try_get("height").map_err(common::db_error)?;
                    extension = row.try_get("file_extension").map_err(common::db_error)?;
                    mime = match extension.as_deref() {
                        Some("png") => Some("image/png".into()),
                        Some("jpg" | "jpeg") => Some("image/jpeg".into()),
                        Some("webp") => Some("image/webp".into()),
                        Some("gif") => Some("image/gif".into()),
                        _ => return Err("unsupported local media extension".into()),
                    };
                } else {
                    return Err("local metadata lacks verified bytes evidence".into());
                }
            }
        }
        if !reused {
            let found = storage.fetch(&input.data.path, &input.guid).await?;
            path = storage.publish(&found, source.identity(), sid, confirm)?;
            disk = "local".into();
            checksum = Some(found.hash.clone());
            size = Some(found.size);
            width = found.width;
            height = found.height;
            extension = Some(found.extension.clone());
            mime = Some(found.mime.clone());
            evidence = Some(found);
        }
    } else if let Some(row) = &old {
        if row
            .try_get::<String, _>("storage_disk")
            .map_err(common::db_error)?
            == "local"
        {
            return Err(
                "existing local media requires copy/http mode for file verification".into(),
            );
        }
    }
    let name = Path::new(&input.data.path)
        .file_name()
        .and_then(|s| s.to_str())
        .filter(|s| s.chars().count() <= 255)
        .map(str::to_owned)
        .unwrap_or_else(|| format!("wp-attachment-{sid}"));
    let status = if input.status == "trash" {
        "deleted"
    } else {
        "active"
    };
    let id = if let Some(id) = existing {
        let row=sqlx::query("SELECT source_system,source_id,source_url,mime_type,title,alt,uploaded_by FROM media_files WHERE id=? FOR UPDATE").bind(id).fetch_one(&mut *conn).await.map_err(common::db_error)?;
        if row
            .try_get::<Option<String>, _>("source_system")
            .map_err(common::db_error)?
            .as_deref()
            != Some(source.identity())
            || row
                .try_get::<Option<String>, _>("source_id")
                .map_err(common::db_error)?
                .as_deref()
                != Some(sid.to_string().as_str())
            || row
                .try_get::<Option<String>, _>("source_url")
                .map_err(common::db_error)?
                != url
        {
            return Err("mapped attachment ownership/source URL changed".into());
        }
        for (field, expected) in [("title", &title), ("alt", &alt)] {
            let current: Option<String> = row.try_get(field).map_err(common::db_error)?;
            if current.is_some() && current != *expected {
                return Err(format!("target {field} changed; preserved"));
            }
        }
        let current_mime: Option<String> = row.try_get("mime_type").map_err(common::db_error)?;
        if current_mime != source_mime && current_mime != mime {
            return Err("target MIME changed".into());
        }
        let current_author: Option<u64> = row.try_get("uploaded_by").map_err(common::db_error)?;
        if current_author.is_some() && current_author != author {
            return Err("target uploaded_by changed".into());
        }
        if confirm {
            sqlx::query("UPDATE media_files SET title=COALESCE(title,?),alt=COALESCE(alt,?),uploaded_by=COALESCE(uploaded_by,?),mime_type=?,updated_at=updated_at WHERE id=?")
            .bind(&title).bind(&alt).bind(author).bind(&mime).bind(id).execute(&mut *conn).await.map_err(common::db_error)?;
        }
        Some(id)
    } else if confirm {
        let id=sqlx::query("INSERT INTO media_files(file_name,source_url,mime_type,title,alt,status,uploaded_by,created_at,updated_at,deleted_at,source_system,source_id) VALUES (?,?,?,?,?,?,?,?,?,?,?,?)")
            .bind(name).bind(&url).bind(&mime).bind(&title).bind(&alt).bind(status).bind(author).bind(input.date).bind(input.modified).bind(if status=="deleted"{Some(input.modified)}else{None}).bind(source.identity()).bind(sid.to_string()).execute(&mut *conn).await.map_err(common::db_error)?.last_insert_id();
        common::save(
            conn,
            source.identity(),
            "attachments",
            sid,
            "media_files",
            id,
            &identity_hash,
            run,
        )
        .await?;
        Some(id)
    } else {
        None
    };
    let metadata_id = if let Some(row) = &old {
        let old_disk: String = row.try_get("storage_disk").map_err(common::db_error)?;
        let old_path: String = row.try_get("storage_path").map_err(common::db_error)?;
        if old_disk == "wordpress_source" {
            if old_path != input.data.path
                || row
                    .try_get::<Option<String>, _>("file_extension")
                    .map_err(common::db_error)?
                    != input.data.extension
                || row
                    .try_get::<Option<String>, _>("original_name")
                    .map_err(common::db_error)?
                    != input.data.original
                || row
                    .try_get::<Option<u32>, _>("width")
                    .map_err(common::db_error)?
                    != input.data.width
                || row
                    .try_get::<Option<u32>, _>("height")
                    .map_err(common::db_error)?
                    != input.data.height
            {
                return Err("source metadata target differs; preserved".into());
            }
        } else if old_disk != "local" || !reused {
            return Err("metadata storage ownership conflicts".into());
        }
        let mid: u64 = row.try_get("id").map_err(common::db_error)?;
        if disk == "local" && old_disk == "wordpress_source" && confirm {
            sqlx::query("UPDATE media_metadata SET storage_disk='local',storage_path=?,file_extension=?,file_size=?,width=?,height=?,checksum_sha256=?,updated_at=updated_at WHERE id=?")
                .bind(&path).bind(&extension).bind(size).bind(width).bind(height).bind(&checksum).bind(mid).execute(&mut *conn).await.map_err(common::db_error)?;
        }
        Some(mid)
    } else if let Some(id) = id.filter(|_| confirm) {
        Some(sqlx::query("INSERT INTO media_metadata(media_file_id,original_name,storage_disk,storage_path,file_extension,file_size,width,height,checksum_sha256,created_at,updated_at) VALUES (?,?,?,?,?,?,?,?,?,?,?)")
            .bind(id).bind(&input.data.original).bind(&disk).bind(&path).bind(&extension).bind(size).bind(width).bind(height).bind(&checksum).bind(input.date).bind(input.modified).execute(&mut *conn).await.map_err(common::db_error)?.last_insert_id())
    } else {
        None
    };
    if confirm && tracked.is_none() {
        if let Some(mid) = metadata_id {
            common::save(
                conn,
                source.identity(),
                "attachment_metadata",
                sid,
                "media_metadata",
                mid,
                &meta_hash,
                run,
            )
            .await?;
        }
    }
    Ok(Outcome {
        existing: existing.is_some(),
        metadata_existing: old.is_some(),
        pending_author,
        downloaded: evidence.is_some(),
        reused,
    })
}

/// Verify, normalize and import each attachment independently; report every failed element and continue.
pub async fn import_media(
    source: &WordPressSource,
    target: &MySqlPool,
    confirm: bool,
) -> Result<MigrationReport, String> {
    let (files, metadata) = media_contract::load()?;
    let storage = Storage::load(source)?;
    let (inputs, orphans) = load(source, &files, &metadata).await?;
    let mut report = MigrationReport {
        run_id: uuid::Uuid::new_v4().to_string(),
        module: "media".into(),
        checked: inputs.len() as u64,
        ..Default::default()
    };
    let mut detail = MediaReport {
        mode: storage.mode.clone(),
        orphan_metadata: orphans,
        ..Default::default()
    };
    let mut meta_new = 0;
    let mut meta_existing = 0;
    let mut lock = target.acquire().await.map_err(common::db_error)?.detach();
    let key = format!("media:{}", &source.identity()[..48]);
    let acquired: Option<i64> = sqlx::query_scalar("SELECT GET_LOCK(?,0)")
        .bind(&key)
        .fetch_one(&mut lock)
        .await
        .map_err(common::db_error)?;
    if acquired != Some(1) {
        return Err("another media import is running for this source".into());
    }
    for (sid, input) in inputs {
        let input = match input {
            Ok(input) => input,
            Err(error) => {
                report.errors += 1;
                detail.deferred += 1;
                detail.issues.push(MediaIssue {
                    source_id: sid,
                    code: "source_invalid".into(),
                    message: error,
                });
                continue;
            }
        };
        for warning in &input.warnings {
            detail.defaulted_fields += 1;
            detail.issues.push(MediaIssue {
                source_id: sid,
                code: "source_defaulted".into(),
                message: warning.clone(),
            });
        }
        if input.author_missing {
            detail.issues.push(MediaIssue {
                source_id: sid,
                code: "source_author_absent".into(),
                message: format!("WP user {} absent; uploaded_by=NULL", input.author),
            });
        }
        let result = async {
            let mut tx = sqlx::Connection::begin(&mut lock)
                .await
                .map_err(common::db_error)?;
            let result = record(
                &mut tx,
                source,
                &input,
                &storage,
                confirm,
                &report.run_id,
                &mut detail.issues,
            )
            .await;
            match result {
                Ok(outcome) => {
                    if confirm {
                        tx.commit().await.map_err(common::db_error)?;
                    } else {
                        tx.rollback().await.map_err(common::db_error)?;
                    }
                    Ok(outcome)
                }
                Err(error) => {
                    tx.rollback().await.map_err(common::db_error)?;
                    Err(error)
                }
            }
        }
        .await;
        match result {
            Ok(outcome) => {
                if outcome.existing {
                    report.existing += 1;
                } else if confirm {
                    report.inserted += 1;
                } else {
                    detail.planned += 1;
                }
                if outcome.metadata_existing {
                    meta_existing += 1;
                } else {
                    meta_new += 1;
                }
                detail.pending_uploaded_by += u64::from(outcome.pending_author);
                detail.downloaded += u64::from(outcome.downloaded);
                detail.reused_local += u64::from(outcome.reused);
            }
            Err(error) => {
                report.errors += 1;
                detail.deferred += 1;
                detail.issues.push(MediaIssue {
                    source_id: sid,
                    code: "attachment_deferred".into(),
                    message: error,
                });
            }
        }
    }
    let released = sqlx::query("SELECT RELEASE_LOCK(?)")
        .bind(key)
        .execute(&mut lock)
        .await;
    let closed = lock.close().await;
    if released.is_err() || closed.is_err() {
        report.errors += 1;
        detail.issues.push(MediaIssue {
            source_id: 0,
            code: "infrastructure_error".into(),
            message: "Connection closed abnormally; committed record counters retained; reconcile mappings before retrying".into(),
        });
    }
    detail.defaulted_fields = detail
        .issues
        .iter()
        .filter(|issue| issue.code == "source_defaulted")
        .count() as u64;
    detail.complete = report.errors == 0 && detail.pending_uploaded_by == 0;
    report.media_metadata_checked = Some(report.checked);
    report.media_metadata_inserted = Some(if confirm { meta_new } else { 0 });
    report.media_metadata_pending = Some(if confirm { 0 } else { meta_new });
    report.media_metadata_existing = Some(meta_existing);
    report.media = Some(detail);
    Ok(report)
}

#[cfg(test)]
mod tests {
    use super::*;
    /// Reject traversal while defaulting malformed optional technical metadata instead of aborting the batch.
    #[test]
    fn metadata_policy() {
        let (_, contract) = media_contract::load().unwrap();
        let mut meta = BTreeMap::new();
        for path in ["../x", "/etc/passwd", "a\\b", "x\0jpg"] {
            meta.insert("_wp_attached_file".into(), path.into());
            assert!(technical(&meta, &contract, &mut vec![]).is_err());
        }
        meta.insert("_wp_attached_file".into(), "2025/photo.png".into());
        meta.insert("_wp_attachment_metadata".into(), "broken".into());
        let mut warnings = vec![];
        assert_eq!(
            technical(&meta, &contract, &mut warnings).unwrap().width,
            None
        );
        assert!(!warnings.is_empty());
    }
}
