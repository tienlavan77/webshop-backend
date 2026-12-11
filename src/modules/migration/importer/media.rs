//! WordPress media import/backfill with source snapshots and insert-only metadata.
//! Import/bổ sung media bằng snapshot nguồn, không ghi đè metadata có sẵn.
use super::{
    super::{
        report::MigrationReport,
        source::WordPressSource,
        transformer::php_serialized::{self, Value},
    },
    common,
};
use sha2::{Digest, Sha256};
use sqlx::{Acquire, MySqlPool, Row};
use std::{
    collections::BTreeMap,
    path::{Component, Path},
};

/// Validated technical properties without claiming that files were copied.
/// Thuộc tính kỹ thuật đã kiểm tra, không ngụ ý file đã được copy.
#[derive(Debug, PartialEq, serde::Serialize)]
struct Technical {
    original: String,
    path: String,
    extension: Option<String>,
    size: Option<u64>,
    width: Option<u32>,
    height: Option<u32>,
    checksum: Option<String>,
}

/// Decode and validate selected scalar properties from WordPress metadata.
/// Giải mã và kiểm tra các thuộc tính scalar trong metadata WordPress.
fn technical(meta: &BTreeMap<String, String>) -> Result<Technical, String> {
    let path = meta
        .get("_wp_attached_file")
        .ok_or("missing _wp_attached_file")?;
    if path.is_empty()
        || path.contains('\\')
        || Path::new(path)
            .components()
            .any(|p| !matches!(p, Component::Normal(_)))
    {
        return Err("unsafe relative attachment path".into());
    }
    let data = match meta
        .get("_wp_attachment_metadata")
        .filter(|v| !v.is_empty())
    {
        Some(raw) => match php_serialized::parse(raw)? {
            Value::Array(map) => map,
            _ => return Err("attachment metadata must be an array".into()),
        },
        None => BTreeMap::new(),
    };
    let number = |key: &str| -> Result<Option<u64>, String> {
        match data.get(key) {
            Some(Value::Text(text)) => text
                .parse()
                .map(Some)
                .map_err(|_| format!("invalid metadata {key}")),
            None => Ok(None),
            _ => Err(format!("invalid metadata type {key}")),
        }
    };
    let width = number("width")?
        .map(u32::try_from)
        .transpose()
        .map_err(|_| "width overflow")?;
    let height = number("height")?
        .map(u32::try_from)
        .transpose()
        .map_err(|_| "height overflow")?;
    let original = match data.get("original_image") {
        Some(Value::Text(v)) if !v.contains('/') && !v.contains('\\') && !v.is_empty() => v.clone(),
        None => Path::new(path)
            .file_name()
            .and_then(|v| v.to_str())
            .ok_or("missing file name")?
            .into(),
        _ => return Err("invalid original_image".into()),
    };
    Ok(Technical {
        original,
        path: path.clone(),
        extension: Path::new(path)
            .extension()
            .and_then(|v| v.to_str())
            .map(str::to_lowercase),
        size: number("filesize")?,
        width,
        height,
        checksum: None,
    })
}

/// Check file confinement and hash the real source file without loading it into memory.
/// Kiểm tra file trong root và hash theo stream, không nạp toàn bộ vào RAM.
fn inspect_file(mut data: Technical, root: Option<&Path>) -> Result<Technical, String> {
    use std::io::Read;
    if let Some(root) = root {
        let root = root
            .canonicalize()
            .map_err(|_| "WP_UPLOADS_ROOT is not accessible")?;
        let path = root
            .join(&data.path)
            .canonicalize()
            .map_err(|_| "source media file is missing")?;
        if !path.starts_with(&root) {
            return Err("media path escapes WP_UPLOADS_ROOT".into());
        }
        let mut file = std::fs::File::open(path).map_err(|_| "cannot read media file")?;
        let before = file.metadata().map_err(|_| "cannot stat media")?;
        if !before.is_file() {
            return Err("media is not a regular file".into());
        }
        let mut digest = Sha256::new();
        let mut buffer = [0u8; 65536];
        loop {
            let n = file.read(&mut buffer).map_err(|_| "cannot read media")?;
            if n == 0 {
                break;
            }
            digest.update(&buffer[..n]);
        }
        let after = file.metadata().map_err(|_| "cannot stat media")?;
        if before.len() != after.len() || before.modified().ok() != after.modified().ok() {
            return Err("media changed during hashing".into());
        }
        data.size = Some(after.len());
        data.checksum = Some(format!("{:x}", digest.finalize()));
    }
    Ok(data)
}

/// Import attachments and backfill mapped metadata; preflight never writes target rows.
/// Import attachment và bổ sung metadata đã mapping; preflight không ghi dòng đích.
pub async fn import_media(
    source: &WordPressSource,
    target: &MySqlPool,
    confirm: bool,
) -> Result<MigrationReport, String> {
    let root = std::env::var_os("WP_UPLOADS_ROOT").map(std::path::PathBuf::from);
    let mut conn = source.pool().acquire().await.map_err(common::db_error)?;
    sqlx::query("SET SESSION TRANSACTION ISOLATION LEVEL REPEATABLE READ")
        .execute(&mut *conn)
        .await
        .map_err(common::db_error)?;
    let mut snapshot = conn.begin().await.map_err(common::db_error)?;
    let rows=sqlx::query(&format!("SELECT ID,post_title,post_name,guid,post_mime_type FROM \x60{}posts\x60 WHERE post_type='attachment' ORDER BY ID",source.prefix())).fetch_all(&mut *snapshot).await.map_err(common::db_error)?;
    let mut inputs = Vec::new();
    for row in rows {
        let sid: u64 = row.try_get("ID").map_err(common::db_error)?;
        let metadata=sqlx::query(&format!("SELECT meta_key,meta_value FROM \x60{}postmeta\x60 WHERE post_id=? AND meta_key IN ('_wp_attached_file','_wp_attachment_metadata','_wp_attachment_image_alt') ORDER BY meta_id",source.prefix())).bind(sid).fetch_all(&mut *snapshot).await.map_err(common::db_error)?;
        let mut meta = BTreeMap::new();
        for m in metadata {
            let key: String = m.try_get("meta_key").map_err(common::db_error)?;
            let value: Option<String> = m.try_get("meta_value").map_err(common::db_error)?;
            if let Some(value) = value {
                if let Some(old) = meta.insert(key, value.clone()) {
                    if old != value {
                        return Err(format!("media {sid}: conflicting duplicate metadata"));
                    }
                }
            }
        }
        let data = technical(&meta).map_err(|e| format!("media {sid}: {e}"))?;
        let owned = root.clone();
        let data = tokio::task::spawn_blocking(move || inspect_file(data, owned.as_deref()))
            .await
            .map_err(|_| "media inspection task failed")??;
        inputs.push((
            sid,
            row.try_get::<String, _>("post_title")
                .map_err(common::db_error)?,
            row.try_get::<String, _>("guid").map_err(common::db_error)?,
            row.try_get::<String, _>("post_mime_type")
                .map_err(common::db_error)?,
            meta,
            data,
        ));
    }
    snapshot.rollback().await.map_err(common::db_error)?;
    let mut report = MigrationReport {
        run_id: uuid::Uuid::new_v4().to_string(),
        module: "media".into(),
        checked: inputs.len() as u64,
        ..Default::default()
    };
    let mut tx = target.begin().await.map_err(common::db_error)?;
    // Resolve table/column availability even when every attachment is new.
    sqlx::query("SELECT media_file_id,storage_path,checksum_sha256 FROM media_metadata WHERE 1=0")
        .fetch_all(&mut *tx)
        .await
        .map_err(common::db_error)?;
    let mut metadata_new = 0u64;
    let mut metadata_existing = 0u64;
    for (sid, title, guid, mime, meta, data) in inputs {
        // Preserve the historical identity fingerprint so existing imports can be backfilled.
        let hash = format!("{:x}", Sha256::digest(format!("{sid}:{guid}:{mime}")));
        let existing = common::existing(
            &mut tx,
            source.identity(),
            "attachments",
            sid,
            "media_files",
            &hash,
        )
        .await?;
        let id = if let Some(id) = existing {
            let found: Option<(Option<String>, Option<String>)> = sqlx::query_as(
                "SELECT source_url,mime_type FROM media_files WHERE id=? FOR UPDATE",
            )
            .bind(id)
            .fetch_optional(&mut *tx)
            .await
            .map_err(common::db_error)?;
            if found != Some((Some(guid.clone()), Some(mime.clone()))) {
                return Err(format!("media {sid}: mapped target missing or changed"));
            }
            report.existing += 1;
            Some(id)
        } else {
            if confirm {
                let id=sqlx::query("INSERT INTO media_files (file_name,source_url,mime_type,title,alt,status,source_system,source_id) VALUES (?,?,?,?,?,'active',?,?)")
                    .bind(Path::new(&data.path).file_name().and_then(|v|v.to_str()).ok_or("invalid filename")?).bind(&guid).bind(&mime).bind(&title).bind(meta.get("_wp_attachment_image_alt")).bind(source.identity()).bind(sid.to_string()).execute(&mut *tx).await.map_err(common::db_error)?.last_insert_id();
                common::save(
                    &mut tx,
                    source.identity(),
                    "attachments",
                    sid,
                    "media_files",
                    id,
                    &hash,
                    &report.run_id,
                )
                .await?;
                report.inserted += 1;
                Some(id)
            } else {
                None
            }
        };
        let current = if let Some(id) = id {
            sqlx::query("SELECT id,original_name,file_extension,storage_path,width,height,file_size,checksum_sha256 FROM media_metadata WHERE media_file_id=? FOR UPDATE").bind(id).fetch_optional(&mut *tx).await.map_err(common::db_error)?
        } else {
            None
        };
        if confirm {
            if let (Some(id), Some(alt)) = (id, meta.get("_wp_attachment_image_alt")) {
                sqlx::query("UPDATE media_files SET alt=? WHERE id=? AND alt IS NULL")
                    .bind(alt)
                    .bind(id)
                    .execute(&mut *tx)
                    .await
                    .map_err(common::db_error)?;
            }
        }
        let source_metadata_hash = common::fingerprint(&meta)?;
        let previous_metadata = common::existing(
            &mut tx,
            source.identity(),
            "attachment_metadata",
            sid,
            "media_metadata",
            &source_metadata_hash,
        )
        .await?;
        let metadata_id = if let Some(row) = current {
            let same = row
                .try_get::<String, _>("storage_path")
                .map_err(common::db_error)?
                == data.path
                && row
                    .try_get::<Option<u32>, _>("width")
                    .map_err(common::db_error)?
                    == data.width
                && row
                    .try_get::<Option<u32>, _>("height")
                    .map_err(common::db_error)?
                    == data.height;
            let same = same
                && row
                    .try_get::<Option<String>, _>("original_name")
                    .map_err(common::db_error)?
                    .as_deref()
                    == Some(data.original.as_str())
                && row
                    .try_get::<Option<String>, _>("file_extension")
                    .map_err(common::db_error)?
                    == data.extension;
            if !same {
                return Err(format!(
                    "media {sid}: metadata differs; review instead of overwriting"
                ));
            }
            if let Some(hash) = &data.checksum {
                let existing: Option<String> =
                    row.try_get("checksum_sha256").map_err(common::db_error)?;
                let size: Option<u64> = row.try_get("file_size").map_err(common::db_error)?;
                if existing.as_ref() != Some(hash) || size != data.size {
                    return Err(format!("media {sid}: target file evidence differs"));
                }
            }
            metadata_existing += 1;
            Some(row.try_get::<u64, _>("id").map_err(common::db_error)?)
        } else {
            if previous_metadata.is_some() {
                return Err(format!("media {sid}: mapped metadata row is missing"));
            }
            metadata_new += 1;
            if confirm {
                let result = sqlx::query("INSERT INTO media_metadata (media_file_id,original_name,storage_disk,storage_path,file_extension,file_size,width,height,checksum_sha256) VALUES (?,?, 'wordpress_source',?,?,?,?,?,?)")
                    .bind(id.ok_or("missing media ID")?).bind(&data.original).bind(&data.path).bind(&data.extension).bind(data.size).bind(data.width).bind(data.height).bind(&data.checksum).execute(&mut *tx).await.map_err(common::db_error)?;
                Some(result.last_insert_id())
            } else {
                None
            }
        };
        if let Some(metadata_id) = metadata_id {
            if let Some(previous) = previous_metadata {
                if previous != metadata_id {
                    return Err(format!("media {sid}: metadata mapping conflicts"));
                }
            } else if confirm {
                common::save(
                    &mut tx,
                    source.identity(),
                    "attachment_metadata",
                    sid,
                    "media_metadata",
                    metadata_id,
                    &source_metadata_hash,
                    &report.run_id,
                )
                .await?;
            }
        }
    }
    report.media_metadata_checked = Some(report.checked);
    report.media_metadata_inserted = Some(if confirm { metadata_new } else { 0 });
    report.media_metadata_pending = Some(if confirm { 0 } else { metadata_new });
    report.media_metadata_existing = Some(metadata_existing);
    if confirm {
        tx.commit().await.map_err(common::db_error)?
    } else {
        tx.rollback().await.map_err(common::db_error)?
    }
    eprintln!(
        "Media metadata: pending/inserted={metadata_new}, existing={metadata_existing}; file mode={}",
        if root.is_some() {
            "verify source files"
        } else {
            "database metadata only; checksum not calculated"
        }
    );
    Ok(report)
}

#[cfg(test)]
mod tests {
    use super::*;
    /// Refuse traversal and preserve absent metadata rather than invent values.
    /// Chặn traversal và giữ giá trị thiếu, không tự tạo thông tin.
    #[test]
    fn metadata_policy() {
        let mut m = BTreeMap::new();
        for bad in ["../secret", "/etc/passwd", "a\\b"] {
            m.insert("_wp_attached_file".into(), bad.into());
            assert!(technical(&m).is_err());
        }
        m.insert("_wp_attached_file".into(), "2025/01/photo.jpg".into());
        m.insert(
            "_wp_attachment_metadata".into(),
            "a:2:{s:5:\"width\";i:800;s:6:\"height\";i:600;}".into(),
        );
        let d = technical(&m).unwrap();
        assert_eq!(d.width, Some(800));
        assert_eq!(d.height, Some(600));
        assert_eq!(d.checksum, None);
    }
}
