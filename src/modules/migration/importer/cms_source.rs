//! Read consistent CMS source snapshots and distinguish broken references from pending target maps.
//! Đọc snapshot CMS, verify nguồn trước mapping và giữ nguyên nội dung để đối soát.
use super::super::source::WordPressSource;
use super::{cms, cms_contract::Contract, cms_pipeline::CmsReport, common};
use chrono::NaiveDateTime;
use sqlx::{Acquire, Row, mysql::MySqlRow};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Debug)]
pub struct CmsRow {
    pub id: u64,
    pub post_type: String,
    pub kind: String,
    pub author: u64,
    pub author_missing: bool,
    pub parent: u64,
    pub title: Option<String>,
    pub slug: Option<String>,
    pub body: Option<String>,
    pub excerpt: Option<String>,
    pub status: String,
    pub password: String,
    pub date: NaiveDateTime,
    pub modified: NaiveDateTime,
    pub thumbnail: Option<u64>,
    pub image_invalid: bool,
    pub image_absent: bool,
    pub terms: Vec<(u64, u64, String, i32)>,
    pub source_hash: String,
    pub builder_only: bool,
}
impl CmsRow {
    /// Preserve the canonical historical source hash, including raw labels and content.
    /// Giữ hash nguồn cũ cho bài đã nhập; Option Some serialize giống giá trị cũ.
    pub fn core_hash(&self) -> Result<String, String> {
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
    /// Keep historical supplementary hash for legacy map validation only.
    /// Giữ hash ảnh/term cũ, không đánh dấu toàn relation hoàn tất khi đang pending.
    pub fn details_hash(&self) -> Result<String, String> {
        common::fingerprint(&(self.thumbnail, &self.terms))
    }
}

/// Reject ambiguous thumbnail values rather than picking a source row arbitrarily.
/// Từ chối thumbnail mơ hồ, không chọn ngầm meta đầu/cuối.
pub(super) fn thumbnail(values: &[Option<String>]) -> Result<Option<u64>, String> {
    let mut result = None;
    let mut seen = false;
    for value in values {
        let value = value.as_deref().ok_or("NULL thumbnail metadata")?.trim();
        let next = if value.is_empty() || value == "0" {
            None
        } else {
            Some(
                value
                    .parse::<u64>()
                    .map_err(|_| "invalid thumbnail source ID")?,
            )
        };
        if seen && next != result {
            return Err("conflicting duplicate thumbnail metadata".into());
        }
        result = next;
        seen = true;
    }
    Ok(result)
}

/// Prefer valid GMT, then local timezone, then a stable schema-safe fallback.
/// Ưu tiên GMT, local có múi giờ, sau cùng dùng mốc cố định; không lấy giờ chạy.
fn date(
    gmt: Option<&str>,
    local: Option<&str>,
    options: &BTreeMap<String, String>,
    fallback: NaiveDateTime,
) -> (NaiveDateTime, bool) {
    cms::source_timestamp(gmt, local, options)
        .or_else(|_| cms::source_timestamp(None, local, options))
        .and_then(|(d, f)| {
            if (1970..=2037).contains(&chrono::Datelike::year(&d)) {
                Ok((d, f))
            } else {
                Err("date outside destination timestamp range".into())
            }
        })
        .unwrap_or((fallback, true))
}

/// Decode one source record while keeping NULL distinct from empty content.
/// Decode từng bài độc lập, giữ NULL khác chuỗi rỗng.
fn decode(
    row: &MySqlRow,
    contract: &Contract,
    options: &BTreeMap<String, String>,
) -> Result<(CmsRow, u64), String> {
    let read = |key: &str| {
        row.try_get::<Option<String>, _>(key)
            .map_err(common::db_error)
    };
    let created = read("created_at")?;
    let modified = read("updated_at")?;
    let local_created = read("local_created_at")?;
    let local_modified = read("local_updated_at")?;
    let fallback =
        NaiveDateTime::parse_from_str("2000-01-01 00:00:00", "%Y-%m-%d %H:%M:%S").unwrap();
    let (created_date, df) = date(
        created.as_deref(),
        local_created.as_deref(),
        options,
        fallback,
    );
    let (mut modified_date, mf) = date(
        modified.as_deref(),
        local_modified.as_deref(),
        options,
        created_date,
    );
    let clamped = modified_date < created_date;
    if clamped {
        modified_date = created_date;
    }
    let post_type = read("content_type")?.ok_or("missing post_type")?;
    let id = row
        .try_get::<u64, _>("source_id")
        .map_err(common::db_error)?;
    if id == 0 {
        return Err("invalid source ID 0".into());
    }
    let author = row
        .try_get::<Option<u64>, _>("author_id")
        .map_err(common::db_error)?
        .unwrap_or(0);
    let parent = row
        .try_get::<Option<u64>, _>("parent_id")
        .map_err(common::db_error)?
        .unwrap_or(0);
    let title = read("title")?;
    let slug = read("slug")?;
    let body = read("body")?;
    let excerpt = read("excerpt")?;
    let status = read("status")?.unwrap_or_default();
    let password = read("visibility")?.unwrap_or_default();
    let source_hash = common::fingerprint(&(
        id,
        &post_type,
        author,
        parent,
        &title,
        &slug,
        &body,
        &excerpt,
        &status,
        &password,
        &created,
        &modified,
        &local_created,
        &local_modified,
        options,
    ))?;
    Ok((
        CmsRow {
            id,
            kind: contract
                .types
                .get(&post_type)
                .ok_or("unsupported post type")?
                .clone(),
            post_type,
            author,
            author_missing: false,
            parent,
            title,
            slug,
            body,
            excerpt,
            status,
            password,
            date: created_date,
            modified: modified_date,
            thumbnail: None,
            image_invalid: false,
            image_absent: false,
            terms: Vec::new(),
            source_hash,
            builder_only: false,
        },
        u64::from(df) + u64::from(mf) + u64::from(clamped),
    ))
}

/// Read all inputs in one snapshot and report malformed elements without rejecting independent rows.
/// Đọc snapshot nhất quán; lỗi một phần tử được báo riêng, không bỏ cả danh sách.
pub async fn load(
    source: &WordPressSource,
    contract: &Contract,
    report: &mut CmsReport,
) -> Result<Vec<CmsRow>, String> {
    let prefix = source.prefix();
    let mut conn = source.pool().acquire().await.map_err(common::db_error)?;
    sqlx::query("SET SESSION TRANSACTION ISOLATION LEVEL REPEATABLE READ")
        .execute(&mut *conn)
        .await
        .map_err(common::db_error)?;
    let mut tx = conn.begin().await.map_err(common::db_error)?;
    let counts: Vec<(String, i64)> = sqlx::query_as(&format!(
        "SELECT post_type,COUNT(*) FROM `{prefix}posts` GROUP BY post_type"
    ))
    .fetch_all(&mut *tx)
    .await
    .map_err(common::db_error)?;
    for (kind, n) in counts {
        if !contract.types.contains_key(&kind) {
            report.excluded_post_types.insert(kind, n as u64);
        }
    }
    let opts:Vec<(String,Option<String>)>=sqlx::query_as(&format!("SELECT option_name,option_value FROM `{prefix}options` WHERE option_name IN ('timezone_string','gmt_offset') ORDER BY option_name")).fetch_all(&mut *tx).await.map_err(common::db_error)?;
    let mut options = BTreeMap::new();
    let mut ambiguous = BTreeSet::new();
    for (k, v) in opts {
        if options.insert(k.clone(), v.unwrap_or_default()).is_some() {
            ambiguous.insert(k);
        }
    }
    for k in ambiguous {
        options.remove(&k);
        report.note(
            0,
            "",
            "source",
            "ambiguous_timezone",
            None,
            format!("Duplicate {k}; local conversion cannot use this option"),
        );
    }
    let types = contract
        .types
        .keys()
        .map(|t| format!("'{t}'"))
        .collect::<Vec<_>>()
        .join(",");
    let rows = sqlx::query(&format!(
        "SELECT {} FROM `{prefix}posts` p WHERE p.post_type IN ({types}) ORDER BY p.ID",
        contract.projection
    ))
    .fetch_all(&mut *tx)
    .await
    .map_err(common::db_error)?;
    report.checked = rows.len() as u64;
    report.orphan_relationships=sqlx::query_scalar::<_,i64>(&format!("SELECT COUNT(*) FROM `{prefix}term_relationships` r LEFT JOIN `{prefix}posts` p ON p.ID=r.object_id WHERE p.ID IS NULL")).fetch_one(&mut *tx).await.map_err(common::db_error)? as u64;
    let mut result = Vec::new();
    for row in rows {
        let source_id = row.try_get::<u64, _>("source_id").unwrap_or(0);
        let (mut item, fallbacks) = match decode(&row, contract, &options) {
            Ok(v) => v,
            Err(e) => {
                report.deferred += 1;
                report.note(source_id, "", "source", "decode_deferred", None, e);
                continue;
            }
        };
        *report.by_type.entry(item.post_type.clone()).or_default() += 1;
        report.timestamp_fallbacks += fallbacks;
        if fallbacks > 0 {
            report.note(
                item.id,
                &item.post_type,
                "source",
                "timestamp_fallback",
                None,
                "Date converted/defaulted to stable UTC timestamp",
            );
        }
        if ![
            "publish",
            "draft",
            "auto-draft",
            "pending",
            "private",
            "future",
            "trash",
        ]
        .contains(&item.status.as_str())
        {
            report.note(
                item.id,
                &item.post_type,
                "source",
                "status_defaulted",
                None,
                "Unknown status retained in source hash; destination draft/private",
            );
            report.defaulted += 1;
        }
        item.author_missing = item.author != 0
            && !sqlx::query_scalar::<_, bool>(&format!(
                "SELECT EXISTS(SELECT 1 FROM `{prefix}users` WHERE ID=?)"
            ))
            .bind(item.author)
            .fetch_one(&mut *tx)
            .await
            .map_err(common::db_error)?;
        if item.author_missing {
            report.authors_absent += 1;
            report.note(
                item.id,
                &item.post_type,
                "source",
                "source_author_absent",
                None,
                format!("Source user {} absent; author_id remains NULL", item.author),
            );
        }
        let meta: Vec<(Option<String>, Option<String>)> = sqlx::query_as(&format!(
            "SELECT meta_key,meta_value FROM `{prefix}postmeta` WHERE post_id=? ORDER BY meta_id"
        ))
        .bind(item.id)
        .fetch_all(&mut *tx)
        .await
        .map_err(common::db_error)?;
        let values = meta
            .iter()
            .filter(|(k, _)| k.as_deref() == Some("_thumbnail_id"))
            .map(|(_, v)| v.clone())
            .collect::<Vec<_>>();
        let mut builder = false;
        for (key, value) in &meta {
            if key.as_deref() != Some("_thumbnail_id") {
                *report
                    .unsupported_meta_keys
                    .entry(key.clone().unwrap_or_else(|| "<NULL>".into()))
                    .or_default() += 1;
            }
            if matches!(
                key.as_deref(),
                Some(
                    "_elementor_data"
                        | "_fl_builder_data"
                        | "_et_pb_use_builder"
                        | "_bricks_page_content_2"
                )
            ) && value
                .as_deref()
                .is_some_and(|v| !v.trim().is_empty() && v != "[]" && v != "0" && v != "off")
            {
                builder = true;
            }
        }
        item.builder_only = builder && item.body.as_deref().unwrap_or_default().trim().is_empty();
        if builder {
            report.rendering_warnings += 1;
            report.note(item.id,&item.post_type,"content",if item.builder_only{"content_requires_renderer"}else{"builder_layout_unsupported"},None,"Builder payload has no destination renderer; body is preserved without rendering builder metadata");
        }
        if item.builder_only {
            report.builder_only += 1;
        }
        if item
            .body
            .as_deref()
            .is_some_and(|b| b.contains("src=") || b.contains('['))
        {
            report.rendering_warnings += 1;
            report.note(
                item.id,
                &item.post_type,
                "content",
                "body_assets_unmodified",
                None,
                "Body URLs/shortcodes preserved; assets not rewritten or executed",
            );
        }
        match thumbnail(&values) {
            Ok(v) => item.thumbnail = v,
            Err(e) => {
                item.image_invalid = true;
                report.images_invalid += 1;
                report.note(
                    item.id,
                    &item.post_type,
                    "source",
                    "invalid_thumbnail",
                    None,
                    e,
                );
            }
        }
        if let Some(sid) = item.thumbnail {
            item.image_absent = !sqlx::query_scalar::<_, bool>(&format!(
                "SELECT EXISTS(SELECT 1 FROM `{prefix}posts` WHERE ID=? AND post_type='attachment')"
            ))
            .bind(sid)
            .fetch_one(&mut *tx)
            .await
            .map_err(common::db_error)?;
            if item.image_absent {
                report.images_absent += 1;
                report.note(
                    item.id,
                    &item.post_type,
                    "source",
                    "source_thumbnail_absent",
                    None,
                    format!("Source attachment {sid} absent; image remains NULL"),
                );
            }
        }
        // LEFT JOIN exposes orphan edges rather than silently dropping them.
        let links=sqlx::query(&format!("SELECT r.term_taxonomy_id AS taxonomy_id,tt.term_id,tt.taxonomy,r.term_order,t.term_id AS source_present FROM `{prefix}term_relationships` r LEFT JOIN `{prefix}term_taxonomy` tt ON tt.term_taxonomy_id=r.term_taxonomy_id LEFT JOIN `{prefix}terms` t ON t.term_id=tt.term_id WHERE r.object_id=? ORDER BY r.term_taxonomy_id,r.term_order")).bind(item.id).fetch_all(&mut *tx).await.map_err(common::db_error)?;
        let mut grouped = BTreeMap::<u64, Vec<(u64, String, i32)>>::new();
        for link in links {
            let tid: u64 = link.try_get("taxonomy_id").map_err(common::db_error)?;
            let taxonomy: Option<String> = link.try_get("taxonomy").map_err(common::db_error)?;
            let present: Option<u64> = link.try_get("source_present").map_err(common::db_error)?;
            if taxonomy.is_none() || present.is_none() {
                report.term_links_invalid += 1;
                report.note(
                    item.id,
                    &item.post_type,
                    "terms",
                    "orphan_relation",
                    None,
                    format!("Taxonomy {tid} or source term absent"),
                );
                continue;
            }
            let taxonomy = taxonomy.unwrap();
            if !["category", "post_tag"].contains(&taxonomy.as_str()) {
                *report.excluded_taxonomies.entry(taxonomy).or_default() += 1;
                continue;
            }
            let raw: Option<String> = link
                .try_get("term_order")
                .or_else(|_| {
                    link.try_get::<Option<i64>, _>("term_order")
                        .map(|v| v.map(|i| i.to_string()))
                })
                .map_err(common::db_error)?;
            let order = raw.as_deref().and_then(|v| v.parse::<i32>().ok());
            if order.is_none() {
                report.defaulted += 1;
                report.note(
                    item.id,
                    &item.post_type,
                    "terms",
                    "sort_defaulted",
                    None,
                    format!("Taxonomy {tid}: sort_order defaults to 0"),
                );
            }
            grouped.entry(tid).or_default().push((
                link.try_get("term_id").map_err(common::db_error)?,
                taxonomy,
                order.unwrap_or(0),
            ));
        }
        for (tid, mut values) in grouped {
            values.sort();
            values.dedup();
            if values.len() != 1 {
                report.term_links_invalid += 1;
                report.note(
                    item.id,
                    &item.post_type,
                    "terms",
                    "ambiguous_relation",
                    None,
                    format!("Taxonomy {tid}: conflicting duplicate source links"),
                );
                continue;
            }
            let (sid, kind, order) = values.pop().unwrap();
            item.terms.push((tid, sid, kind, order));
        }
        // Extra source evidence protects thumbnail conflicts and builder state independently of historical hashes.
        item.source_hash = common::fingerprint(&(item.source_hash, &meta, item.builder_only))?;
        result.push(item);
    }
    tx.rollback().await.map_err(common::db_error)?;
    Ok(result)
}

/// Mark only invalid parent edges so unrelated rows and descendants can still import.
/// Chỉ đánh dấu cạnh parent lỗi, không dừng cây hoặc bài độc lập.
pub fn invalid_parents(rows: &[CmsRow]) -> BTreeMap<u64, String> {
    let index: BTreeMap<_, _> = rows.iter().map(|r| (r.id, r)).collect();
    let mut bad = BTreeMap::new();
    for row in rows {
        if row.parent == 0 {
            continue;
        }
        match index.get(&row.parent) {
            None => {
                bad.insert(row.id, "Parent absent or outside declared CMS scope".into());
            }
            Some(p) if p.kind != row.kind => {
                bad.insert(
                    row.id,
                    "Parent has different destination content_type".into(),
                );
            }
            _ => {}
        }
        let mut cursor = row.id;
        let mut trail = Vec::new();
        let mut seen = BTreeMap::new();
        while let Some(node) = index.get(&cursor) {
            if let Some(start) = seen.insert(cursor, trail.len()) {
                for id in &trail[start..] {
                    bad.insert(*id, "Source parent cycle".into());
                }
                break;
            }
            trail.push(cursor);
            if node.parent == 0 {
                break;
            }
            cursor = node.parent;
        }
    }
    bad
}
