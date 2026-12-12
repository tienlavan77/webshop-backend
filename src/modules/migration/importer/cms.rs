//! Import post/page content, featured media and taxonomy links with atomic reconciliation.
//! Import post/page, nội dung, ảnh đại diện và term theo transaction; không import revision.
use super::{
    super::{report::MigrationReport, source::WordPressSource},
    common,
};
use chrono::{FixedOffset, NaiveDateTime, TimeZone};
use scraper::Html;
use sqlx::{Acquire, MySqlConnection, MySqlPool, Row};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Debug)]
struct CmsRow {
    id: u64,
    post_type: String,
    author: u64,
    author_missing: bool,
    parent: u64,
    title: String,
    slug: String,
    body: String,
    excerpt: String,
    status: String,
    password: String,
    date: NaiveDateTime,
    modified: NaiveDateTime,
    timestamp_fallbacks: u64,
    thumbnail: Option<u64>,
    terms: Vec<(u64, u64, String, i32)>,
}

impl CmsRow {
    /// Preserve the historical core fingerprint for safe backfills of earlier imports.
    /// Giữ fingerprint core cũ để bổ sung các lần import trước an toàn.
    fn core_hash(&self) -> Result<String, String> {
        common::fingerprint(&(
            self.id,
            &self.post_type,
            self.author,
            self.parent,
            &self.title,
            &self.slug,
            &self.body,
            &self.excerpt,
            &self.status,
            &self.password,
            self.date.to_string(),
            self.modified.to_string(),
        ))
    }

    /// Fingerprint supplemental source fields separately; changed sources require review.
    /// Hash riêng ảnh/term nguồn; nguồn thay đổi phải được kiểm tra lại.
    fn details_hash(&self) -> Result<String, String> {
        common::fingerprint(&(self.thumbnail, &self.terms))
    }
}

/// Preserve source slugs; give empty WordPress drafts a deterministic destination slug.
/// Giữ slug nguồn; tạo slug đích ổn định cho bài WordPress chưa có slug.
fn destination_slug(source_slug: &str, post_type: &str, id: u64) -> Result<String, String> {
    if source_slug.chars().count() > 255 {
        return Err("slug exceeds destination limit of 255 characters; review required".into());
    }
    if source_slug.trim().is_empty() {
        Ok(format!("wp-{post_type}-{id}"))
    } else {
        Ok(source_slug.to_owned())
    }
}

/// Validate duplicate thumbnail metadata without selecting an arbitrary value.
/// Kiểm tra thumbnail trùng, không lấy ngẫu nhiên một giá trị.
fn thumbnail(values: &[Option<String>]) -> Result<Option<u64>, String> {
    let mut result = None;
    let mut seen = false;
    for value in values {
        let value = value.as_deref().ok_or("NULL thumbnail metadata")?.trim();
        let parsed = if value.is_empty() || value == "0" {
            None
        } else {
            Some(
                value
                    .parse::<u64>()
                    .map_err(|_| "invalid thumbnail source ID")?,
            )
        };
        if seen && result != parsed {
            return Err("conflicting duplicate thumbnail metadata".into());
        }
        seen = true;
        result = parsed;
    }
    Ok(result)
}

/// Hash exact excerpt/body and estimate reading at 200 whitespace-delimited words/minute.
/// Hash chính xác excerpt/body; ước tính đọc 200 từ cách nhau bằng khoảng trắng mỗi phút.
pub(super) fn content_metrics(excerpt: &str, body: &str) -> Result<(String, u32, u32), String> {
    let html = Html::parse_fragment(body);
    let mut text = String::new();
    for node in html.tree.nodes() {
        if let Some(value) = node.value().as_text() {
            let hidden = node.ancestors().any(|ancestor| {
                ancestor.value().as_element().is_some_and(|e| {
                    matches!(e.name(), "script" | "style" | "template" | "noscript")
                })
            });
            if !hidden {
                // A separator prevents adjacent block/inline nodes from merging words.
                text.push_str(value);
                text.push(' ');
            }
        }
    }
    let words = u32::try_from(
        text.split_whitespace()
            .filter(|w| w.chars().any(char::is_alphanumeric))
            .count(),
    )
    .map_err(|_| "content word count overflow")?;
    let seconds = u32::try_from((u64::from(words) * 60).div_ceil(200))
        .map_err(|_| "reading time overflow")?;
    Ok((
        common::fingerprint(&(excerpt, body, "html"))?,
        words,
        seconds,
    ))
}

/// Reject missing parents and cycles before any destination writes.
/// Từ chối thiếu parent hoặc vòng lặp trước khi ghi đích.
fn validate_hierarchy(rows: &[CmsRow]) -> Result<(), String> {
    let parents: BTreeMap<_, _> = rows.iter().map(|r| (r.id, r.parent)).collect();
    let mut done = BTreeSet::new();
    for row in rows {
        let mut trail = BTreeSet::new();
        let mut cursor = row.id;
        while cursor != 0 && !done.contains(&cursor) {
            if !trail.insert(cursor) {
                return Err(format!("CMS source ID {}: parent cycle", row.id));
            }
            cursor = *parents.get(&cursor).ok_or_else(|| {
                format!("CMS source ID {}: parent outside post/page scope", row.id)
            })?;
        }
        done.extend(trail);
    }
    Ok(())
}

/// Resolve zero/missing GMT from valid local time and WordPress timezone; never invent dates.
/// Chuyển GMT thiếu từ ngày local và múi giờ WP; không tự tạo ngày hay đoán DST.
fn source_timestamp(
    gmt: Option<&str>,
    local: Option<&str>,
    options: &BTreeMap<String, String>,
) -> Result<(NaiveDateTime, bool), String> {
    let missing = |value: &str| value.is_empty() || value == "0000-00-00 00:00:00";
    let parse = |value: &str| {
        NaiveDateTime::parse_from_str(value, "%Y-%m-%d %H:%M:%S")
            .map_err(|_| "invalid source datetime".to_string())
    };
    if let Some(gmt) = gmt.filter(|v| !missing(v)) {
        return Ok((parse(gmt)?, false));
    }
    let local = parse(
        local
            .filter(|v| !missing(v))
            .ok_or("GMT and local datetime are both missing")?,
    )?;
    let name = options
        .get("timezone_string")
        .map(String::as_str)
        .unwrap_or("");
    let utc = if !name.is_empty() {
        let timezone: chrono_tz::Tz = name
            .parse()
            .map_err(|_| "invalid WordPress timezone_string")?;
        timezone
            .from_local_datetime(&local)
            .single()
            .ok_or("ambiguous/nonexistent local datetime in WordPress timezone")?
            .naive_utc()
    } else {
        let raw = options
            .get("gmt_offset")
            .ok_or("missing WordPress timezone settings")?;
        let hours: f64 = raw.parse().map_err(|_| "invalid WordPress gmt_offset")?;
        let seconds = hours * 3600.0;
        if !seconds.is_finite()
            || !(-43200.0..=50400.0).contains(&seconds)
            || seconds.fract().abs() > 0.000001
        {
            return Err("invalid WordPress gmt_offset".into());
        }
        let offset =
            FixedOffset::east_opt(seconds.round() as i32).ok_or("invalid WordPress offset")?;
        offset
            .from_local_datetime(&local)
            .single()
            .ok_or("local datetime overflow")?
            .naive_utc()
    };
    Ok((utc, true))
}

/// Read consistent post/page, thumbnail and category/tag data; revisions are excluded.
/// Đọc snapshot post/page, thumbnail, category/tag; loại revision khỏi phạm vi.
async fn read_source(source: &WordPressSource) -> Result<Vec<CmsRow>, String> {
    let mut conn = source.pool().acquire().await.map_err(common::db_error)?;
    sqlx::query("SET SESSION TRANSACTION ISOLATION LEVEL REPEATABLE READ")
        .execute(&mut *conn)
        .await
        .map_err(common::db_error)?;
    let mut snapshot = conn.begin().await.map_err(common::db_error)?;
    let option_rows: Vec<(String, String)> = sqlx::query_as(&format!(
        "SELECT option_name,option_value FROM `{}options` WHERE option_name IN ('timezone_string','gmt_offset')", source.prefix()))
        .fetch_all(&mut *snapshot).await.map_err(common::db_error)?;
    let mut options = BTreeMap::new();
    for (name, value) in option_rows {
        if options.insert(name, value).is_some() {
            return Err("duplicate WordPress timezone option".into());
        }
    }
    let rows = sqlx::query(&format!(
        "SELECT ID,post_type,post_author,post_parent,post_title,post_name,post_content,post_excerpt,post_status,post_password,CAST(post_date_gmt AS CHAR) AS post_date_gmt,CAST(post_modified_gmt AS CHAR) AS post_modified_gmt,CAST(post_date AS CHAR) AS post_date,CAST(post_modified AS CHAR) AS post_modified FROM `{}posts` WHERE post_type IN ('post','page') ORDER BY ID",
        source.prefix()))
        .fetch_all(&mut *snapshot).await.map_err(common::db_error)?;
    let mut result = Vec::new();
    for row in rows {
        let id: u64 = row.try_get("ID").map_err(common::db_error)?;
        let meta: Vec<(Option<String>,)> = sqlx::query_as(&format!(
            "SELECT meta_value FROM `{}postmeta` WHERE post_id=? AND meta_key='_thumbnail_id' ORDER BY meta_id", source.prefix()))
            .bind(id).fetch_all(&mut *snapshot).await.map_err(common::db_error)?;
        let thumbnail = thumbnail(&meta.into_iter().map(|r| r.0).collect::<Vec<_>>())
            .map_err(|e| format!("CMS source ID {id}: {e}"))?;
        let terms = sqlx::query(&format!(
            "SELECT r.term_taxonomy_id,t.term_id,t.taxonomy,r.term_order FROM `{}term_relationships` r JOIN `{}term_taxonomy` t ON t.term_taxonomy_id=r.term_taxonomy_id WHERE r.object_id=? AND t.taxonomy IN ('category','post_tag') ORDER BY r.term_taxonomy_id",
            source.prefix(), source.prefix()))
            .bind(id).fetch_all(&mut *snapshot).await.map_err(common::db_error)?
            .into_iter().map(|r| Ok((
                r.try_get("term_taxonomy_id").map_err(common::db_error)?,
                r.try_get("term_id").map_err(common::db_error)?,
                r.try_get("taxonomy").map_err(common::db_error)?,
                r.try_get("term_order").map_err(common::db_error)?,
            ))).collect::<Result<Vec<_>, String>>()?;
        let read_date = |gmt: &str, local: &str| -> Result<(NaiveDateTime, bool), String> {
            let gmt_value: Option<String> = row.try_get(gmt).map_err(common::db_error)?;
            let local_value: Option<String> = row.try_get(local).map_err(common::db_error)?;
            source_timestamp(gmt_value.as_deref(), local_value.as_deref(), &options)
                .map_err(|e| format!("CMS source ID {id}: {gmt}: {e}"))
        };
        let (date, date_fallback) = read_date("post_date_gmt", "post_date")?;
        let (modified, modified_fallback) = read_date("post_modified_gmt", "post_modified")?;
        let author: u64 = row.try_get("post_author").map_err(common::db_error)?;
        let author_missing = if author == 0 {
            false
        } else {
            !sqlx::query_scalar::<_, bool>(&format!(
                "SELECT EXISTS(SELECT 1 FROM `{}users` WHERE ID=?)",
                source.prefix()
            ))
            .bind(author)
            .fetch_one(&mut *snapshot)
            .await
            .map_err(common::db_error)?
        };
        let item = CmsRow {
            id,
            post_type: row.try_get("post_type").map_err(common::db_error)?,
            author,
            author_missing,
            parent: row.try_get("post_parent").map_err(common::db_error)?,
            title: row.try_get("post_title").map_err(common::db_error)?,
            slug: row.try_get("post_name").map_err(common::db_error)?,
            body: row.try_get("post_content").map_err(common::db_error)?,
            excerpt: row.try_get("post_excerpt").map_err(common::db_error)?,
            status: row.try_get("post_status").map_err(common::db_error)?,
            password: row.try_get("post_password").map_err(common::db_error)?,
            date,
            modified,
            timestamp_fallbacks: u64::from(date_fallback) + u64::from(modified_fallback),
            thumbnail,
            terms,
        };
        destination_slug(&item.slug, &item.post_type, item.id)
            .map_err(|e| format!("CMS source ID {id}: {e}"))?;
        if item.title.chars().count() > 255 {
            return Err(format!(
                "CMS source ID {id}: title exceeds 255 characters; refusing truncation"
            ));
        }
        if !item.password.is_empty() {
            return Err(format!(
                "CMS source ID {id}: password-protected content requires supported access control; refusing public import"
            ));
        }
        content_state(&item.status).map_err(|e| format!("CMS source ID {id}: {e}"))?;
        result.push(item);
    }
    validate_hierarchy(&result)?;
    snapshot.rollback().await.map_err(common::db_error)?;
    Ok(result)
}

/// Resolve references and verify the mapped target row and taxonomy scope still exist.
/// Resolve tham chiếu và xác minh dòng đích, taxonomy vẫn tồn tại đúng nguồn.
async fn references(
    conn: &mut MySqlConnection,
    source: &WordPressSource,
    item: &CmsRow,
) -> Result<(Option<u64>, Option<u64>, Vec<(u64, u64, i32)>), String> {
    let author = if item.author == 0 || item.author_missing {
        None
    } else {
        let id = common::resolve(conn, source.identity(), "users", item.author, "users").await?;
        let exists: bool = sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM users WHERE id=?)")
            .bind(id)
            .fetch_one(&mut *conn)
            .await
            .map_err(common::db_error)?;
        if !exists {
            return Err("mapped author is missing".into());
        }
        Some(id)
    };
    let image = if let Some(sid) = item.thumbnail {
        let id =
            common::resolve(conn, source.identity(), "attachments", sid, "media_files").await?;
        let exists: bool = sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM media_files WHERE id=? AND source_system=? AND source_id=?)")
            .bind(id).bind(source.identity()).bind(sid.to_string())
            .fetch_one(&mut *conn).await.map_err(common::db_error)?;
        if !exists {
            return Err("mapped featured media is missing or conflicts".into());
        }
        Some(id)
    } else {
        None
    };
    let mut terms = Vec::new();
    for (taxonomy_id, sid, taxonomy, order) in &item.terms {
        let id = common::resolve(
            conn,
            source.identity(),
            "term_taxonomy",
            *taxonomy_id,
            "terms",
        )
        .await?;
        let exists: bool = sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM terms WHERE id=? AND source_system=? AND source_id=? AND source_taxonomy=? AND term_type=?)")
            .bind(id).bind(source.identity()).bind(sid.to_string()).bind(taxonomy)
            .bind(if taxonomy == "category" { "category" } else { "tag" })
            .fetch_one(&mut *conn).await.map_err(common::db_error)?;
        if !exists {
            return Err("mapped category/tag is missing or conflicts".into());
        }
        terms.push((id, *taxonomy_id, *order));
    }
    Ok((author, image, terms))
}

/// Insert or verify content and only backfill missing metrics on identical current content.
/// Ghi/kiểm tra content; chỉ bổ sung metrics thiếu khi nội dung hiện hành giống nguồn.
async fn reconcile_content(
    conn: &mut MySqlConnection,
    id: u64,
    item: &CmsRow,
    confirm: bool,
) -> Result<bool, String> {
    let (hash, words, seconds) = content_metrics(&item.excerpt, &item.body)?;
    let current = sqlx::query("SELECT id,excerpt,body,body_format,content_hash,word_count,reading_time_seconds FROM contents WHERE entity_type='post' AND relation_id=? AND language_code='vi' AND is_current=1 FOR UPDATE")
        .bind(id).fetch_optional(&mut *conn).await.map_err(common::db_error)?;
    if let Some(row) = current {
        if row
            .try_get::<Option<String>, _>("excerpt")
            .map_err(common::db_error)?
            .as_deref()
            != Some(&item.excerpt)
            || row
                .try_get::<Option<String>, _>("body")
                .map_err(common::db_error)?
                .as_deref()
                != Some(&item.body)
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
        if old_hash.as_ref().is_some_and(|v| v != &hash)
            || old_words.is_some_and(|v| v != words)
            || old_seconds.is_some_and(|v| v != seconds)
        {
            return Err("target content metrics conflict".into());
        }
        let pending = old_hash.is_none() || old_words.is_none() || old_seconds.is_none();
        if pending && confirm {
            sqlx::query("UPDATE contents SET content_hash=?,word_count=?,reading_time_seconds=?,updated_at=updated_at WHERE id=?")
                .bind(hash).bind(words).bind(seconds).bind(row.try_get::<u64, _>("id").map_err(common::db_error)?)
                .execute(conn).await.map_err(common::db_error)?;
        }
        Ok(pending)
    } else {
        // Do not recreate a current version over an existing historical content stream.
        let count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM contents WHERE entity_type='post' AND relation_id=? AND language_code='vi'")
            .bind(id).fetch_one(&mut *conn).await.map_err(common::db_error)?;
        if count != 0 {
            return Err("target content has history but no current version".into());
        }
        if confirm {
            sqlx::query("INSERT INTO contents (entity_type,relation_id,excerpt,body,body_format,content_hash,word_count,reading_time_seconds,created_by,created_at,updated_at) VALUES ('post',?,?,?,'html',?,?,?,(SELECT author_id FROM posts WHERE id=?),?,?)")
                .bind(id).bind(&item.excerpt).bind(&item.body).bind(hash).bind(words).bind(seconds)
                .bind(id).bind(item.date).bind(item.modified)
                .execute(conn).await.map_err(common::db_error)?;
        }
        Ok(true)
    }
}

/// Reconcile category/tag links without deleting or overwriting destination-owned links.
/// Đối soát category/tag; không xóa hay ghi đè liên kết do hệ thống đích tạo.
async fn reconcile_terms(
    conn: &mut MySqlConnection,
    source: &WordPressSource,
    item: &CmsRow,
    id: u64,
    terms: &[(u64, u64, i32)],
    confirm: bool,
) -> Result<u64, String> {
    let mut pending = 0;
    for (term, taxonomy, order) in terms {
        let current: Option<(i32, Option<String>, Option<String>, Option<String>)> = sqlx::query_as(
            "SELECT sort_order,source_system,source_object_id,source_taxonomy_id FROM term_assignments WHERE term_id=? AND entity_type='post' AND entity_id=? FOR UPDATE")
            .bind(term).bind(id).fetch_optional(&mut *conn).await.map_err(common::db_error)?;
        if let Some(current) = current {
            if current
                != (
                    *order,
                    Some(source.identity().into()),
                    Some(item.id.to_string()),
                    Some(taxonomy.to_string()),
                )
            {
                return Err("existing term assignment conflicts".into());
            }
        } else {
            pending += 1;
            if confirm {
                sqlx::query("INSERT INTO term_assignments (term_id,entity_type,entity_id,sort_order,source_system,source_object_id,source_taxonomy_id) VALUES (?,'post',?,?,?,?,?)")
                    .bind(term).bind(id).bind(order).bind(source.identity()).bind(item.id.to_string()).bind(taxonomy.to_string())
                    .execute(&mut *conn).await.map_err(common::db_error)?;
            }
        }
    }
    Ok(pending)
}

/// Validate and import CMS in one transaction; preflight follows the same path without writes.
/// Kiểm tra/import CMS trong một transaction; preflight dùng cùng luồng và không ghi.
pub async fn import_cms(
    source: &WordPressSource,
    target: &MySqlPool,
    confirm: bool,
) -> Result<MigrationReport, String> {
    let rows = read_source(source).await?;
    let mut report = MigrationReport {
        run_id: uuid::Uuid::new_v4().to_string(),
        module: "cms".into(),
        checked: rows.len() as u64,
        cms_missing_authors: Some(rows.iter().filter(|r| r.author_missing).count() as u64),
        cms_generated_slugs: Some(rows.iter().filter(|r| r.slug.trim().is_empty()).count() as u64),
        cms_timestamp_fallbacks: Some(rows.iter().map(|r| r.timestamp_fallbacks).sum()),
        ..Default::default()
    };
    let mut tx = target.begin().await.map_err(common::db_error)?;
    // Check schema even on empty sources/preflight.
    sqlx::query("SELECT run_id,module,source_entity_id,error_code,message,retryable FROM migration_error_logs WHERE 1=0")
        .fetch_all(&mut *tx).await.map_err(common::db_error)?;
    sqlx::query("SELECT content_hash,word_count,reading_time_seconds,is_current,created_by FROM contents WHERE 1=0")
        .fetch_all(&mut *tx).await.map_err(common::db_error)?;
    sqlx::query("SELECT term_id,entity_type,entity_id,sort_order,source_system,source_object_id,source_taxonomy_id FROM term_assignments WHERE 1=0")
        .fetch_all(&mut *tx).await.map_err(common::db_error)?;
    let mut slugs = BTreeSet::new();
    let mut ids = BTreeMap::new();
    let mut images = 0;
    let mut links = 0;
    let mut contents = 0;
    for item in &rows {
        let slug = destination_slug(&item.slug, &item.post_type, item.id)?;
        let result: Result<(), String> = async {
            let slug_key: String = sqlx::query_scalar("SELECT HEX(WEIGHT_STRING(CONVERT(RTRIM(?) USING utf8mb4) COLLATE utf8mb4_unicode_ci))")
                .bind(&slug).fetch_one(&mut *tx).await.map_err(common::db_error)?;
            if !slugs.insert(slug_key) { return Err("duplicate source slug under target collation".into()); }
            let (author, image, terms) = references(&mut tx, source, item).await?;
            let hash = item.core_hash()?;
            let details_hash = item.details_hash()?;
            let existing = common::existing(&mut tx, source.identity(), "posts", item.id, "posts", &hash).await?;
            let tracked = common::existing(&mut tx, source.identity(), "cms_details", item.id, "posts", &details_hash).await?;
            if tracked.is_some() && tracked != existing { return Err("supplemental mapping target conflicts".into()); }
            let (status, visibility) = content_state(&item.status)?;
            let content_type = if item.post_type == "post" { "article" } else { "page" };
            let id = if let Some(id) = existing {
                let row = sqlx::query("SELECT content_type,author_id,title,slug,status,visibility,featured_image_id,source_system,source_id FROM posts WHERE id=? FOR UPDATE")
                    .bind(id).fetch_optional(&mut *tx).await.map_err(common::db_error)?.ok_or("mapped post is missing")?;
                if row.try_get::<String,_>("content_type").map_err(common::db_error)? != content_type
                    || row.try_get::<Option<u64>,_>("author_id").map_err(common::db_error)? != author
                    || row.try_get::<String,_>("title").map_err(common::db_error)? != item.title
                    || row.try_get::<String,_>("slug").map_err(common::db_error)? != slug
                    || row.try_get::<String,_>("status").map_err(common::db_error)? != status
                    || row.try_get::<String,_>("visibility").map_err(common::db_error)? != visibility
                    || row.try_get::<Option<String>,_>("source_system").map_err(common::db_error)?.as_deref() != Some(source.identity())
                    || row.try_get::<Option<String>,_>("source_id").map_err(common::db_error)? != Some(item.id.to_string())
                { return Err("mapped target post changed".into()); }
                let current: Option<u64> = row.try_get("featured_image_id").map_err(common::db_error)?;
                if current != image && (current.is_some() || tracked.is_some()) { return Err("featured image conflicts".into()); }
                if current != image {
                    images += 1;
                    if confirm {
                        sqlx::query("UPDATE posts SET featured_image_id=?,updated_at=updated_at WHERE id=?")
                            .bind(image).bind(id).execute(&mut *tx).await.map_err(common::db_error)?;
                    }
                }
                report.existing += 1;
                Some(id)
            } else {
                let collision: bool = sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM posts WHERE slug=? OR (source_system=? AND source_id=?))")
                    .bind(&slug).bind(source.identity()).bind(item.id.to_string())
                    .fetch_one(&mut *tx).await.map_err(common::db_error)?;
                if collision { return Err("unmapped target post collision".into()); }
                if image.is_some() { images += 1; }
                if confirm {
                    let id = sqlx::query("INSERT INTO posts (content_type,author_id,title,slug,status,visibility,featured_image_id,published_at,created_at,updated_at,source_system,source_id) VALUES (?,?,?,?,?,?,?,?,?,?,?,?)")
                        .bind(content_type).bind(author).bind(&item.title).bind(&slug).bind(status).bind(visibility).bind(image)
                        .bind(if matches!(status, "published" | "scheduled") { Some(item.date) } else { None })
                        .bind(item.date).bind(item.modified).bind(source.identity()).bind(item.id.to_string())
                        .execute(&mut *tx).await.map_err(common::db_error)?.last_insert_id();
                    common::save(&mut tx, source.identity(), "posts", item.id, "posts", id, &hash, &report.run_id).await?;
                    report.inserted += 1;
                    Some(id)
                } else { None }
            };
            if let Some(id) = id {
                if item.author_missing {
                    let audit_hash = common::fingerprint(&(item.id, item.author, "source_author_absent"))?;
                    let previous = common::existing(&mut tx, source.identity(), "cms_missing_author", item.id, "posts", &audit_hash).await?;
                    if previous.is_some_and(|previous| previous != id) {
                        return Err("missing author audit target conflicts".into());
                    }
                    if previous.is_none() && confirm {
                        sqlx::query("INSERT INTO migration_error_logs (run_id,module,source_entity_id,error_code,message,retryable) VALUES (?,'cms',?,'CMS_SOURCE_AUTHOR_MISSING',?,FALSE)")
                            .bind(&report.run_id).bind(item.id.to_string())
                            .bind(format!("Source author ID {} absent from WordPress users; imported author_id=NULL; source_system={}", item.author, source.identity()))
                            .execute(&mut *tx).await.map_err(common::db_error)?;
                        common::save(&mut tx, source.identity(), "cms_missing_author", item.id, "posts", id, &audit_hash, &report.run_id).await?;
                    }
                }
                if reconcile_content(&mut tx, id, item, confirm).await? { contents += 1; }
                links += reconcile_terms(&mut tx, source, item, id, &terms, confirm).await?;
                if tracked.is_none() && confirm {
                    common::save(&mut tx, source.identity(), "cms_details", item.id, "posts", id, &details_hash, &report.run_id).await?;
                }
                ids.insert(item.id, id);
            } else {
                content_metrics(&item.excerpt, &item.body)?;
                contents += 1;
                links += terms.len() as u64;
            }
            Ok(())
        }.await;
        result.map_err(|e| format!("CMS source ID {}: {e}", item.id))?;
    }
    for item in &rows {
        if let Some(id) = ids.get(&item.id) {
            let expected = if item.parent == 0 {
                None
            } else {
                ids.get(&item.parent).copied()
            };
            let current: Option<u64> =
                sqlx::query_scalar("SELECT parent_id FROM posts WHERE id=? FOR UPDATE")
                    .bind(id)
                    .fetch_one(&mut *tx)
                    .await
                    .map_err(common::db_error)?;
            if current.is_some() && current != expected {
                return Err(format!(
                    "CMS source ID {}: target parent conflicts",
                    item.id
                ));
            }
            if confirm && current != expected {
                sqlx::query("UPDATE posts SET parent_id=?,updated_at=updated_at WHERE id=?")
                    .bind(expected)
                    .bind(id)
                    .execute(&mut *tx)
                    .await
                    .map_err(common::db_error)?;
            }
        }
    }
    report.cms_featured_images_pending = Some(if confirm { 0 } else { images });
    report.cms_featured_images_updated = Some(if confirm { images } else { 0 });
    report.cms_term_assignments_pending = Some(if confirm { 0 } else { links });
    report.cms_term_assignments_inserted = Some(if confirm { links } else { 0 });
    report.cms_contents_pending = Some(if confirm { 0 } else { contents });
    report.cms_contents_updated = Some(if confirm { contents } else { 0 });
    if confirm {
        tx.commit().await
    } else {
        tx.rollback().await
    }
    .map_err(common::db_error)?;
    Ok(report)
}

/// Map publication state; password-protected content needs an explicit separate policy.
/// Map trạng thái; bài có mật khẩu cần policy riêng trước khi import.
fn content_state(value: &str) -> Result<(&'static str, &'static str), String> {
    match value {
        "publish" => Ok(("published", "public")),
        "draft" | "auto-draft" => Ok(("draft", "public")),
        "pending" => Ok(("pending_review", "public")),
        "private" => Ok(("published", "private")),
        "future" => Ok(("scheduled", "public")),
        "trash" => Ok(("archived", "private")),
        _ => Err(format!("unsupported CMS status: {value}")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Preserve valid slugs and safely import empty auto-draft/draft slugs without source edits.
    /// Giữ slug có sẵn và xử lý slug rỗng ổn định, không sửa dữ liệu nguồn.
    #[test]
    fn empty_wordpress_slug_policy() {
        assert_eq!(destination_slug("", "post", 4519).unwrap(), "wp-post-4519");
        assert_eq!(destination_slug("  ", "page", 42).unwrap(), "wp-page-42");
        assert_eq!(
            destination_slug("gioi-thieu", "page", 42).unwrap(),
            "gioi-thieu"
        );
        assert_eq!(
            destination_slug("", "post", 4519).unwrap(),
            destination_slug("", "post", 4519).unwrap()
        );
        assert_ne!(
            destination_slug("", "post", 4519).unwrap(),
            destination_slug("", "post", 4520).unwrap()
        );
        assert!(destination_slug(&"a".repeat(256), "post", 1).is_err());
        assert_eq!(content_state("auto-draft").unwrap(), ("draft", "public"));
    }

    /// Cover WordPress zero GMT, fixed/named zones, invalid dates and DST ambiguity.
    /// Kiểm tra GMT zero, múi giờ cố định/IANA, ngày sai và DST mơ hồ.
    #[test]
    fn wordpress_timestamp_policy() {
        let zero = Some("0000-00-00 00:00:00");
        let local = Some("2021-09-14 10:36:10");
        let mut options = BTreeMap::from([("gmt_offset".into(), "7".into())]);
        let expected =
            NaiveDateTime::parse_from_str("2021-09-14 03:36:10", "%Y-%m-%d %H:%M:%S").unwrap();
        assert_eq!(
            source_timestamp(zero, local, &options).unwrap(),
            (expected, true)
        );
        assert_eq!(
            source_timestamp(Some("2021-09-14 03:36:10"), None, &BTreeMap::new()).unwrap(),
            (expected, false)
        );
        options.insert("timezone_string".into(), "Asia/Ho_Chi_Minh".into());
        assert_eq!(source_timestamp(zero, local, &options).unwrap().0, expected);
        assert!(source_timestamp(zero, zero, &options).is_err());
        assert!(source_timestamp(Some("2021-02-30 10:00:00"), local, &options).is_err());
        assert!(source_timestamp(zero, local, &BTreeMap::new()).is_err());
        options.insert("timezone_string".into(), "America/New_York".into());
        assert!(source_timestamp(zero, Some("2021-11-07 01:30:00"), &options).is_err());
        assert!(source_timestamp(zero, Some("2021-03-14 02:30:00"), &options).is_err());
        options.remove("timezone_string");
        for raw in ["NaN", "25", "bad"] {
            options.insert("gmt_offset".into(), raw.into());
            assert!(source_timestamp(zero, local, &options).is_err());
        }
    }

    /// Decode entities, ignore non-content elements and preserve the exact source hash.
    /// Giải mã entity, bỏ script/style và giữ hash theo nội dung nguồn chính xác.
    #[test]
    fn metrics_html_and_hash() {
        let body = "<p>Xin chào&nbsp;anh!</p><script>ignore these words</script><style>ignore</style><p>Webshop</p>";
        let (hash, words, seconds) = content_metrics("Tóm tắt", body).unwrap();
        assert_eq!((words, seconds), (4, 2));
        assert_eq!(hash.len(), 64);
        assert_ne!(hash, content_metrics("Khác", body).unwrap().0);
        assert_ne!(
            hash,
            content_metrics("Tóm tắt", &format!("{body} ")).unwrap().0
        );
        assert_eq!(
            content_metrics("", "<!-- comment --><p>&amp; !!!</p>")
                .unwrap()
                .1,
            0
        );
        assert_eq!(content_metrics("", "").unwrap().2, 0);
    }

    /// Round up reading seconds without a one-minute minimum or arithmetic overflow.
    /// Làm tròn giây đọc lên, không ép tối thiểu một phút.
    #[test]
    fn reading_time_rounding() {
        for (words, seconds) in [(1, 1), (200, 60), (201, 61)] {
            let body = "word ".repeat(words);
            let (_, count, time) = content_metrics("", &body).unwrap();
            assert_eq!(count, words as u32);
            assert_eq!(time, seconds);
        }
    }

    /// Reject conflicting/invalid thumbnail keys and allow absent featured images.
    /// Từ chối thumbnail xung đột/sai; cho phép không có ảnh đại diện.
    #[test]
    fn thumbnail_policy() {
        assert_eq!(thumbnail(&[]).unwrap(), None);
        assert_eq!(thumbnail(&[Some("0".into())]).unwrap(), None);
        assert_eq!(
            thumbnail(&[Some("42".into()), Some("42".into())]).unwrap(),
            Some(42)
        );
        assert!(thumbnail(&[Some("42".into()), Some("43".into())]).is_err());
        assert!(thumbnail(&[Some("-1".into())]).is_err());
        assert!(thumbnail(&[None]).is_err());
    }

    /// Keep pending and scheduled publication semantics aligned with the approved schema.
    /// Giữ pending/scheduled đúng schema đã duyệt.
    #[test]
    fn publication_policy() {
        assert_eq!(
            content_state("pending").unwrap(),
            ("pending_review", "public")
        );
        assert_eq!(content_state("future").unwrap(), ("scheduled", "public"));
        assert!(content_state("unknown").is_err());
    }
}
