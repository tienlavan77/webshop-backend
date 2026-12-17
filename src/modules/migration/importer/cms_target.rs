//! Reconcile CMS aggregates and individual relations with provenance and immutable source fingerprints.
//! Đối soát post/content nguyên tử và từng quan hệ, giữ dữ liệu đích đã sửa.
use super::{cms, cms_contract::Contract, cms_source::CmsRow, common};
use sqlx::{MySqlConnection, Row};
use std::collections::BTreeSet;

pub struct Core {
    pub id: Option<u64>,
    pub existing: bool,
    pub slug: String,
    pub key: String,
    pub copied: bool,
    pub defaulted: u64,
    pub content_changed: bool,
}

/// Preserve valid slugs and supply a stable bounded fallback for missing/oversized slugs.
/// Giữ slug hợp lệ, dùng fallback ổn định khi rỗng/quá dài.
pub(super) fn destination_slug(slug: &str, post_type: &str, id: u64) -> Result<String, String> {
    Ok(if slug.trim().is_empty() || slug.chars().count() > 255 {
        format!("wp-{post_type}-{id}")
    } else {
        slug.to_owned()
    })
}

/// Resolve known statuses and default unknown states to restricted drafts.
/// Quy đổi trạng thái; chưa hỗ trợ thì draft/private, không public ngầm.
pub(super) fn content_state(value: &str) -> Result<(&'static str, &'static str), String> {
    Ok(match value {
        "publish" => ("published", "public"),
        "draft" | "auto-draft" => ("draft", "public"),
        "pending" => ("pending_review", "public"),
        "future" => ("scheduled", "public"),
        "private" => ("published", "private"),
        "trash" => ("archived", "private"),
        _ => ("draft", "private"),
    })
}

/// Read the target index collation and reject identifiers outside schema-owned charset names.
/// Đọc collation đích, chỉ cho phép identifier charset đã kiểm tra.
pub async fn collation(conn: &mut MySqlConnection) -> Result<String, String> {
    let c:String=sqlx::query_scalar("SELECT COLLATION_NAME FROM information_schema.COLUMNS WHERE TABLE_SCHEMA=DATABASE() AND TABLE_NAME='posts' AND COLUMN_NAME='slug'").fetch_one(conn).await.map_err(common::db_error)?;
    if !c.starts_with("utf8mb4_") || !c.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_') {
        return Err("unsupported posts.slug collation".into());
    }
    Ok(c)
}

/// Compute the same fixed-width comparison key used for unique slug planning.
/// Tạo key so sánh slug theo collation đích cho cả preflight trong bộ nhớ.
async fn slug_key(
    conn: &mut MySqlConnection,
    slug: &str,
    collation: &str,
) -> Result<String, String> {
    sqlx::query_scalar(&format!("SELECT HEX(WEIGHT_STRING(CAST(? AS CHAR CHARACTER SET utf8mb4) COLLATE {collation} AS CHAR(255)))")).bind(slug).fetch_one(conn).await.map_err(common::db_error)
}

/// Hash nullable content without collapsing NULL to an empty string.
/// Hash nội dung nullable và tính metrics, không đổi NULL thành rỗng.
fn metrics(item: &CmsRow) -> Result<(String, u32, u32), String> {
    let (_, words, seconds) = cms::content_metrics(
        item.excerpt.as_deref().unwrap_or_default(),
        item.body.as_deref().unwrap_or_default(),
    )?;
    Ok((
        common::fingerprint(&(&item.excerpt, &item.body, "html"))?,
        words,
        seconds,
    ))
}

/// Verify or insert the current content stream; never overwrite body or create revisions on rerun.
/// Ghi/đối soát content hiện tại, không ghi đè body hoặc tạo revision khi chạy lại.
async fn content(
    conn: &mut MySqlConnection,
    id: u64,
    item: &CmsRow,
    language: &str,
    author: Option<u64>,
    confirm: bool,
) -> Result<bool, String> {
    let (hash, words, seconds) = metrics(item)?;
    let row=sqlx::query("SELECT id,excerpt,body,body_format,content_hash,word_count,reading_time_seconds,version,created_by,change_note FROM contents WHERE entity_type='post' AND relation_id=? AND language_code=? AND is_current=1 FOR UPDATE").bind(id).bind(language).fetch_optional(&mut *conn).await.map_err(common::db_error)?;
    if let Some(row) = row {
        if row
            .try_get::<Option<String>, _>("excerpt")
            .map_err(common::db_error)?
            != item.excerpt
            || row
                .try_get::<Option<String>, _>("body")
                .map_err(common::db_error)?
                != item.body
            || row
                .try_get::<String, _>("body_format")
                .map_err(common::db_error)?
                != "html"
        {
            return Err("current target content differs; refusing overwrite".into());
        }
        let old_hash: Option<String> = row.try_get("content_hash").map_err(common::db_error)?;
        let old_words: Option<u32> = row.try_get("word_count").map_err(common::db_error)?;
        let old_seconds: Option<u32> = row
            .try_get("reading_time_seconds")
            .map_err(common::db_error)?;
        if old_hash.as_ref().is_some_and(|h| h != &hash)
            || old_words.is_some_and(|w| w != words)
            || old_seconds.is_some_and(|s| s != seconds)
        {
            return Err("target content metrics conflict".into());
        }
        let state_hash = common::fingerprint(&(
            language,
            row.try_get::<u64, _>("version").map_err(common::db_error)?,
            row.try_get::<Option<u64>, _>("created_by")
                .map_err(common::db_error)?,
            row.try_get::<Option<String>, _>("change_note")
                .map_err(common::db_error)?,
        ))?;
        track(
            conn,
            item,
            "cms_content_state_v1",
            id,
            &state_hash,
            confirm,
            "content-state",
        )
        .await?;
        let pending = old_hash.is_none() || old_words.is_none() || old_seconds.is_none();
        if pending && confirm {
            sqlx::query("UPDATE contents SET content_hash=?,word_count=?,reading_time_seconds=?,updated_at=updated_at WHERE id=?").bind(hash).bind(words).bind(seconds).bind(row.try_get::<u64,_>("id").map_err(common::db_error)?).execute(&mut *conn).await.map_err(common::db_error)?;
        }
        Ok(pending)
    } else {
        let count:i64=sqlx::query_scalar("SELECT COUNT(*) FROM contents WHERE entity_type='post' AND relation_id=? AND language_code=?").bind(id).bind(language).fetch_one(&mut *conn).await.map_err(common::db_error)?;
        if count != 0 {
            return Err("target has history but no current content".into());
        }
        // An established state map means current content was deleted; do not silently recreate it.
        let tracked:bool=sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM migration_entity_maps WHERE source_system=(SELECT source_system FROM posts WHERE id=?) AND source_entity_type='cms_content_state_v1' AND source_entity_id=?)").bind(id).bind(item.id.to_string()).fetch_one(&mut *conn).await.map_err(common::db_error)?;
        if tracked {
            return Err("tracked current content disappeared".into());
        }
        if confirm {
            sqlx::query("INSERT INTO contents(entity_type,relation_id,language_code,excerpt,body,body_format,content_hash,word_count,reading_time_seconds,created_at,updated_at,version,is_current,created_by,change_note) VALUES('post',?,?,?,?,'html',?,?,?,?,?,1,TRUE,?,NULL)")
                .bind(id).bind(language).bind(&item.excerpt).bind(&item.body).bind(hash).bind(words).bind(seconds).bind(item.date).bind(item.modified).bind(author).execute(&mut *conn).await.map_err(common::db_error)?;
            let state_hash =
                common::fingerprint(&(language, 1u64, author, Option::<String>::None))?;
            track(
                conn,
                item,
                "cms_content_state_v1",
                id,
                &state_hash,
                true,
                "content-state",
            )
            .await?;
        }
        Ok(true)
    }
}

/// Track only verified data using the post's real source ownership and destination ID.
/// Ghi mapping phụ cho dữ liệu đã kiểm chứng, dùng ID post đích thật.
async fn track(
    conn: &mut MySqlConnection,
    item: &CmsRow,
    namespace: &str,
    id: u64,
    hash: &str,
    confirm: bool,
    run: &str,
) -> Result<(), String> {
    let source: String = sqlx::query_scalar("SELECT source_system FROM posts WHERE id=?")
        .bind(id)
        .fetch_one(&mut *conn)
        .await
        .map_err(common::db_error)?;
    let old = common::existing(conn, &source, namespace, item.id, "posts", hash).await?;
    if old.is_some_and(|old| old != id) {
        return Err("supplemental mapping owner differs".into());
    }
    if old.is_none() && confirm {
        common::save(conn, &source, namespace, item.id, "posts", id, hash, run).await?;
    }
    Ok(())
}

/// Hash stable post columns, excluding nullable dependencies reconciled separately.
/// Hash cột core đích, tách quan hệ nullable để backfill an toàn.
fn destination_hash(
    kind: &str,
    title: &str,
    slug: &str,
    status: &str,
    visibility: &str,
    item: &CmsRow,
    language: &str,
) -> Result<String, String> {
    common::fingerprint(&(
        kind,
        title,
        slug,
        status,
        visibility,
        item.date.to_string(),
        item.modified.to_string(),
        language,
    ))
}

/// Reconcile one aggregate inside its caller's transaction, preserving canonical legacy hashes.
/// Đối soát post+content+mapping trong một transaction, giữ hash canonical cũ.
pub async fn core(
    conn: &mut MySqlConnection,
    source: &str,
    item: &CmsRow,
    contract: &Contract,
    used: &BTreeSet<String>,
    collation: &str,
    author: Option<u64>,
    confirm: bool,
    run: &str,
) -> Result<Core, String> {
    if !item.password.is_empty() {
        return Err(
            "password-protected content requires supported access control; core deferred".into(),
        );
    }
    let title = item
        .title
        .as_deref()
        .filter(|v| !v.trim().is_empty() && v.chars().count() <= 255)
        .map(str::to_owned)
        .unwrap_or_else(|| format!("WordPress {} {}", item.post_type, item.id));
    let base = destination_slug(
        item.slug.as_deref().unwrap_or_default(),
        &item.post_type,
        item.id,
    )?;
    let defaults = u64::from(item.title.as_deref() != Some(&title))
        + u64::from(item.slug.as_deref() != Some(&base));
    let hash = item.core_hash()?;
    let (status, visibility) = content_state(&item.status)?;
    let existing = common::existing(conn, source, "posts", item.id, "posts", &hash).await?;
    if let Some(id) = existing {
        let row=sqlx::query("SELECT content_type,title,slug,status,visibility,source_system,source_id,created_at,updated_at,published_at,deleted_at FROM posts WHERE id=? FOR UPDATE").bind(id).fetch_one(&mut *conn).await.map_err(common::db_error)?;
        let old_title: String = row.try_get("title").map_err(common::db_error)?;
        let slug: String = row.try_get("slug").map_err(common::db_error)?;
        let created: chrono::DateTime<chrono::Utc> =
            row.try_get("created_at").map_err(common::db_error)?;
        let updated: chrono::DateTime<chrono::Utc> =
            row.try_get("updated_at").map_err(common::db_error)?;
        if row
            .try_get::<String, _>("content_type")
            .map_err(common::db_error)?
            != item.kind
            || row
                .try_get::<String, _>("status")
                .map_err(common::db_error)?
                != status
            || row
                .try_get::<String, _>("visibility")
                .map_err(common::db_error)?
                != visibility
            || row
                .try_get::<Option<String>, _>("source_system")
                .map_err(common::db_error)?
                .as_deref()
                != Some(source)
            || row
                .try_get::<Option<String>, _>("source_id")
                .map_err(common::db_error)?
                != Some(item.id.to_string())
            || created.naive_utc() != item.date
            || updated.naive_utc() != item.modified
        {
            return Err("mapped target post identity/state changed".into());
        }
        let expected_published = if matches!(status, "published" | "scheduled") {
            Some(item.date)
        } else {
            None
        };
        if row
            .try_get::<Option<chrono::NaiveDateTime>, _>("published_at")
            .map_err(common::db_error)?
            != expected_published
        {
            return Err("mapped publication date changed".into());
        }
        let dest = destination_hash(
            &item.kind,
            &old_title,
            &slug,
            status,
            visibility,
            item,
            &contract.language,
        )?;
        let tracked =
            common::existing(conn, source, "cms_destination_v1", item.id, "posts", &dest).await?;
        if tracked.is_some_and(|v| v != id)
            || tracked.is_none() && (old_title != title || slug != base)
        {
            return Err("untracked target labels differ".into());
        }
        // Legacy cms_details is validated without treating missing relations as completed.
        if common::existing(
            conn,
            source,
            "cms_details",
            item.id,
            "posts",
            &item.details_hash()?,
        )
        .await?
        .is_some_and(|v| v != id)
        {
            return Err("legacy details owner differs".into());
        }
        let snapshot = common::existing(
            conn,
            source,
            "cms_source_v1",
            item.id,
            "posts",
            &item.source_hash,
        )
        .await?;
        if snapshot.is_some_and(|v| v != id) {
            return Err("snapshot owner differs".into());
        }
        let changed = content(conn, id, item, &contract.language, author, confirm).await?;
        let deleted: Option<chrono::NaiveDateTime> =
            row.try_get("deleted_at").map_err(common::db_error)?;
        let expected_deleted = if item.status == "trash" {
            Some(item.modified)
        } else {
            None
        };
        if deleted != expected_deleted {
            // Legacy importer omitted trash.deleted_at; first upgrade may fill only that missing value.
            if deleted.is_none() && expected_deleted.is_some() && tracked.is_none() {
                if confirm {
                    sqlx::query("UPDATE posts SET deleted_at=?,updated_at=updated_at WHERE id=?")
                        .bind(expected_deleted)
                        .bind(id)
                        .execute(&mut *conn)
                        .await
                        .map_err(common::db_error)?;
                }
            } else {
                return Err("target deleted_at changed".into());
            }
        }
        if confirm {
            if tracked.is_none() {
                common::save(
                    conn,
                    source,
                    "cms_destination_v1",
                    item.id,
                    "posts",
                    id,
                    &dest,
                    run,
                )
                .await?;
            }
            if snapshot.is_none() {
                common::save(
                    conn,
                    source,
                    "cms_source_v1",
                    item.id,
                    "posts",
                    id,
                    &item.source_hash,
                    run,
                )
                .await?;
            }
        }
        return Ok(Core {
            id: Some(id),
            existing: true,
            key: slug_key(conn, &slug, collation).await?,
            slug,
            copied: false,
            defaulted: defaults,
            content_changed: changed,
        });
    }
    let occupied: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM posts WHERE source_system=? AND source_id=?)",
    )
    .bind(source)
    .bind(item.id.to_string())
    .fetch_one(&mut *conn)
    .await
    .map_err(common::db_error)?;
    if occupied {
        return Err("source tuple exists without mapping; recovery_required".into());
    }
    for ordinal in 0..100 {
        let slug = match ordinal {
            0 => base.clone(),
            1 => format!("wp-{}-{}", item.post_type, item.id),
            _ => format!("wp-{}-{}-{ordinal}", &source[..12], item.id),
        };
        let key = slug_key(conn, &slug, collation).await?;
        let occupied: bool = sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM posts WHERE slug=?)")
            .bind(&slug)
            .fetch_one(&mut *conn)
            .await
            .map_err(common::db_error)?;
        if occupied || used.contains(&key) {
            continue;
        }
        let id = if confirm {
            let id=sqlx::query("INSERT INTO posts(content_type,author_id,title,slug,status,visibility,published_at,created_at,updated_at,deleted_at,source_system,source_id) VALUES(?,?,?,?,?,?,?,?,?,?,?,?)")
                .bind(&item.kind).bind(author).bind(&title).bind(&slug).bind(status).bind(visibility).bind(if matches!(status,"published"|"scheduled"){Some(item.date)}else{None}).bind(item.date).bind(item.modified).bind(if item.status=="trash"{Some(item.modified)}else{None}).bind(source).bind(item.id.to_string()).execute(&mut *conn).await.map_err(common::db_error)?.last_insert_id();
            content(conn, id, item, &contract.language, author, true).await?;
            common::save(conn, source, "posts", item.id, "posts", id, &hash, run).await?;
            common::save(
                conn,
                source,
                "cms_destination_v1",
                item.id,
                "posts",
                id,
                &destination_hash(
                    &item.kind,
                    &title,
                    &slug,
                    status,
                    visibility,
                    item,
                    &contract.language,
                )?,
                run,
            )
            .await?;
            common::save(
                conn,
                source,
                "cms_source_v1",
                item.id,
                "posts",
                id,
                &item.source_hash,
                run,
            )
            .await?;
            Some(id)
        } else {
            metrics(item)?;
            None
        };
        return Ok(Core {
            id,
            existing: false,
            slug,
            key,
            copied: ordinal != 0,
            defaulted: defaults,
            content_changed: true,
        });
    }
    Err("no free slug after 100 candidates".into())
}

/// Resolve typed dependency maps and verify source provenance for media/taxonomy rows.
/// Resolve mapping đúng kiểu, verify provenance media/term để tránh nhận nhầm dữ liệu.
pub async fn dependency(
    conn: &mut MySqlConnection,
    source: &str,
    namespace: &str,
    sid: u64,
    table: &str,
    term: Option<(u64, &str)>,
) -> Result<u64, String> {
    let id = common::resolve(conn, source, namespace, sid, table).await?;
    if table == "media_files" {
        let valid:bool=sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM media_files WHERE id=? AND source_system=? AND source_id=?)").bind(id).bind(source).bind(sid.to_string()).fetch_one(&mut *conn).await.map_err(common::db_error)?;
        if !valid {
            return Err("media mapping provenance differs".into());
        }
    }
    if let Some((term_id, taxonomy)) = term {
        let valid:bool=sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM terms WHERE id=? AND source_system=? AND source_id=? AND source_taxonomy=? AND term_type=?)").bind(id).bind(source).bind(term_id.to_string()).bind(taxonomy).bind(if taxonomy=="category"{"category"}else{"tag"}).fetch_one(&mut *conn).await.map_err(common::db_error)?;
        if !valid {
            return Err("term mapping provenance/type differs".into());
        }
    }
    Ok(id)
}

/// Reconcile a nullable FK without overwriting user edits or storing pending fake target IDs.
/// Đối soát FK nullable, không ghi đè dữ liệu đã sửa hoặc dùng ID giả khi pending.
pub async fn relation(
    conn: &mut MySqlConnection,
    source: &str,
    item: &CmsRow,
    id: Option<u64>,
    field: &str,
    expected: Option<u64>,
    virtual_parent: bool,
    confirm: bool,
    run: &str,
) -> Result<bool, String> {
    let namespace = match field {
        "author_id" => "cms_author_v1",
        "parent_id" => "cms_parent_v1",
        "featured_image_id" => "cms_image_v1",
        _ => return Err("unregistered CMS relation".into()),
    };
    let sid = match field {
        "author_id" => item.author,
        "parent_id" => item.parent,
        _ => item.thumbnail.unwrap_or(0),
    };
    let hash = common::fingerprint(&(sid, expected))?;
    // Source identity is immutable; expected target is stable after a successful resolution.
    let tracked = if virtual_parent {
        let any:bool=sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM migration_entity_maps WHERE source_system=? AND source_entity_type=? AND source_entity_id=?)").bind(source).bind(namespace).bind(item.id.to_string()).fetch_one(&mut *conn).await.map_err(common::db_error)?;
        if any {
            return Err("tracked relation conflicts with virtual parent".into());
        }
        None
    } else {
        common::existing(conn, source, namespace, item.id, "posts", &hash).await?
    };
    if tracked.is_some() && tracked != id {
        return Err("relation mapping owner differs".into());
    }
    let current = if let Some(id) = id {
        sqlx::query_scalar::<_, Option<u64>>(&format!(
            "SELECT {field} FROM posts WHERE id=? FOR UPDATE"
        ))
        .bind(id)
        .fetch_one(&mut *conn)
        .await
        .map_err(common::db_error)?
    } else {
        None
    };
    if current != expected && (current.is_some() || tracked.is_some()) {
        return Err(format!("target {field} edited; preserved"));
    }
    if field == "parent_id" {
        if let (Some(child), Some(parent)) = (id, expected) {
            let mut cursor = Some(parent);
            let mut seen = BTreeSet::new();
            while let Some(p) = cursor {
                if p == child || !seen.insert(p) {
                    return Err("target parent cycle".into());
                }
                let row =
                    sqlx::query("SELECT parent_id,content_type FROM posts WHERE id=? FOR UPDATE")
                        .bind(p)
                        .fetch_one(&mut *conn)
                        .await
                        .map_err(common::db_error)?;
                if row
                    .try_get::<String, _>("content_type")
                    .map_err(common::db_error)?
                    != item.kind
                {
                    return Err("parent destination type differs".into());
                }
                cursor = row.try_get("parent_id").map_err(common::db_error)?;
            }
        }
    }
    let changed = current != expected || virtual_parent;
    if confirm {
        let id = id.ok_or("post core pending")?;
        if virtual_parent {
            return Err("virtual target cannot be committed".into());
        }
        if changed {
            sqlx::query(&format!(
                "UPDATE posts SET {field}=?,updated_at=updated_at WHERE id=?"
            ))
            .bind(expected)
            .bind(id)
            .execute(&mut *conn)
            .await
            .map_err(common::db_error)?;
        }
        if tracked.is_none() {
            common::save(conn, source, namespace, item.id, "posts", id, &hash, run).await?;
        }
    }
    Ok(changed)
}

/// Insert or compare one category/tag link using the real unique key and immutable provenance.
/// Ghi/đối soát một link category/tag theo unique và provenance, không ghi đè link đích.
pub async fn term_link(
    conn: &mut MySqlConnection,
    source: &str,
    item: &CmsRow,
    id: Option<u64>,
    link: &(u64, u64, String, i32),
    confirm: bool,
) -> Result<bool, String> {
    let (taxonomy, sid, kind, order) = link;
    let term = dependency(
        conn,
        source,
        "term_taxonomy",
        *taxonomy,
        "terms",
        Some((*sid, kind)),
    )
    .await?;
    let Some(id) = id else { return Ok(true) };
    let old:Option<(i32,Option<String>,Option<String>,Option<String>)>=sqlx::query_as("SELECT sort_order,source_system,source_object_id,source_taxonomy_id FROM term_assignments WHERE term_id=? AND entity_type='post' AND entity_id=? FOR UPDATE").bind(term).bind(id).fetch_optional(&mut *conn).await.map_err(common::db_error)?;
    if let Some(old) = old {
        if old
            != (
                *order,
                Some(source.into()),
                Some(item.id.to_string()),
                Some(taxonomy.to_string()),
            )
        {
            return Err("existing term assignment sort/provenance conflicts".into());
        }
        return Ok(false);
    }
    if confirm {
        sqlx::query("INSERT INTO term_assignments(term_id,entity_type,entity_id,sort_order,source_system,source_object_id,source_taxonomy_id) VALUES(?,'post',?,?,?,?,?)").bind(term).bind(id).bind(order).bind(source).bind(item.id.to_string()).bind(taxonomy.to_string()).execute(conn).await.map_err(common::db_error)?;
    }
    Ok(true)
}
