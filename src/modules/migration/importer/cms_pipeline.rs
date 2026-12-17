//! Coordinate per-record CMS aggregates and isolated author/parent/media/taxonomy backfills.
//! Điều phối CMS từng bản ghi và từng quan hệ; báo partial mà vẫn xử lý bài độc lập.
use super::super::{report::MigrationReport, source::WordPressSource};
use super::{cms_contract, cms_source, cms_target, common};
use serde::Serialize;
use sqlx::{Connection, MySqlPool};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Debug, Clone, Serialize)]
pub struct CmsIssue {
    pub source_id: u64,
    pub source_post_type: String,
    pub phase: String,
    pub code: String,
    pub target_id: Option<u64>,
    pub message: String,
}
#[derive(Debug, Clone, Default, Serialize)]
pub struct CmsReport {
    pub complete: bool,
    pub data_complete: bool,
    pub checked: u64,
    pub planned: u64,
    pub deferred: u64,
    pub copied: u64,
    pub defaulted: u64,
    pub by_type: BTreeMap<String, u64>,
    pub inserted_by_type: BTreeMap<String, u64>,
    pub existing_by_type: BTreeMap<String, u64>,
    pub contents_inserted: u64,
    pub contents_existing: u64,
    pub contents_planned: u64,
    pub contents_updated: u64,
    pub authors_absent: u64,
    pub authors_linked: u64,
    pub authors_pending: u64,
    pub parents_linked: u64,
    pub parents_planned: u64,
    pub parents_invalid: u64,
    pub parents_pending: u64,
    pub images_linked: u64,
    pub images_planned: u64,
    pub images_invalid: u64,
    pub images_absent: u64,
    pub images_pending: u64,
    pub term_links_inserted: u64,
    pub term_links_existing: u64,
    pub term_links_planned: u64,
    pub term_links_pending: u64,
    pub term_links_invalid: u64,
    pub timestamp_fallbacks: u64,
    pub rendering_warnings: u64,
    pub builder_only: u64,
    pub orphan_relationships: u64,
    pub excluded_post_types: BTreeMap<String, u64>,
    pub excluded_taxonomies: BTreeMap<String, u64>,
    pub unsupported_meta_keys: BTreeMap<String, u64>,
    pub issues: Vec<CmsIssue>,
}
impl CmsReport {
    /// Record a bounded diagnostic without raw body, credentials or password values.
    /// Ghi chẩn đoán từng bài, không xuất body, credential hoặc mật khẩu.
    pub fn note(
        &mut self,
        id: u64,
        kind: &str,
        phase: &str,
        code: &str,
        target: Option<u64>,
        message: impl Into<String>,
    ) {
        self.issues.push(CmsIssue {
            source_id: id,
            source_post_type: kind.into(),
            phase: phase.into(),
            code: code.into(),
            target_id: target,
            message: message.into(),
        });
    }
}

// Each attempt owns its transaction. Retry only after rollback, never after uncertain commit.
macro_rules! record {
    ($conn:expr,$confirm:expr,$tx:ident,$body:block) => {{
        let mut attempt = 0u64;
        loop {
            let result = async {
                let mut $tx = sqlx::Connection::begin(&mut $conn)
                    .await
                    .map_err(common::db_error)?;
                let value: Result<_, String> = async { $body }.await;
                match value {
                    Ok(v) => {
                        if $confirm {
                            $tx.commit().await.map_err(|_| {
                                "commit outcome uncertain; reconcile mappings before retry"
                                    .to_string()
                            })?;
                        } else {
                            $tx.rollback().await.map_err(common::db_error)?;
                        }
                        Ok(v)
                    }
                    Err(error) => {
                        $tx.rollback().await.map_err(common::db_error)?;
                        Err(error)
                    }
                }
            }
            .await;
            if result.as_ref().err().is_some_and(|e| {
                ["(code 40001)", "(code 23000)", "(code 1213)", "(code 1205)"]
                    .iter()
                    .any(|code| e.contains(code))
            }) && attempt < 2
            {
                attempt += 1;
                tokio::time::sleep(std::time::Duration::from_millis(25 * attempt)).await;
                continue;
            }
            break result;
        }
    }};
}

/// Import CMS cores atomically per entity, then independently backfill nullable FKs and term links.
/// Chuyển core CMS nguyên tử theo bài, rồi bổ sung từng FK/link độc lập; preflight không ghi.
pub async fn import_cms(
    source: &WordPressSource,
    target: &MySqlPool,
    confirm: bool,
) -> Result<MigrationReport, String> {
    let contract = cms_contract::load(source.runtime().0)?;
    let mut detail = CmsReport::default();
    let rows = cms_source::load(source, &contract, &mut detail).await?;
    if !source.runtime().0.contains_key("WP_CMS_LANGUAGE") {
        detail.note(
            0,
            "",
            "contract",
            "language_default",
            None,
            "WP_CMS_LANGUAGE not set; destination schema default vi selected",
        );
    }
    let invalid = cms_source::invalid_parents(&rows);
    detail.parents_invalid = invalid.len() as u64;
    for item in &rows {
        if let Some(reason) = invalid.get(&item.id) {
            detail.note(
                item.id,
                &item.post_type,
                "parent",
                "invalid_source_parent",
                None,
                reason,
            );
        }
    }
    let mut report = MigrationReport {
        run_id: uuid::Uuid::new_v4().to_string(),
        module: "cms".into(),
        checked: detail.checked,
        ..Default::default()
    };
    let mut conn = target.acquire().await.map_err(common::db_error)?.detach();
    let lock = format!("cms:{}", &source.identity()[..48]);
    let got: Option<i64> = sqlx::query_scalar("SELECT GET_LOCK(?,0)")
        .bind(&lock)
        .fetch_one(&mut conn)
        .await
        .map_err(common::db_error)?;
    if got != Some(1) {
        return Err("another CMS import for this source is running".into());
    }
    let collation = cms_target::collation(&mut conn).await?;
    let mut used = BTreeSet::new();
    let mut cores = BTreeMap::new();
    let mut target_ids = BTreeSet::new();
    for item in &rows {
        let result = record!(conn, confirm, tx, {
            let author = if item.author == 0 || item.author_missing {
                None
            } else {
                cms_target::dependency(
                    &mut tx,
                    source.identity(),
                    "users",
                    item.author,
                    "users",
                    None,
                )
                .await
                .ok()
            };
            let core = cms_target::core(
                &mut tx,
                source.identity(),
                item,
                &contract,
                &used,
                &collation,
                author,
                confirm,
                &report.run_id,
            )
            .await?;
            if core.id.is_some_and(|id| target_ids.contains(&id)) {
                return Err("two source posts claim the same destination".into());
            }
            Ok(core)
        });
        match result {
            Ok(core) => {
                used.insert(core.key.clone());
                if let Some(id) = core.id {
                    target_ids.insert(id);
                }
                if core.existing {
                    report.existing += 1;
                    *detail
                        .existing_by_type
                        .entry(item.post_type.clone())
                        .or_default() += 1;
                    if core.content_changed {
                        if confirm {
                            detail.contents_updated += 1;
                        } else {
                            detail.contents_planned += 1;
                        }
                    } else {
                        detail.contents_existing += 1;
                    }
                } else if confirm {
                    report.inserted += 1;
                    detail.contents_inserted += 1;
                    *detail
                        .inserted_by_type
                        .entry(item.post_type.clone())
                        .or_default() += 1;
                } else {
                    detail.planned += 1;
                    detail.contents_planned += 1;
                }
                detail.copied += u64::from(core.copied);
                detail.defaulted += core.defaulted;
                if core.copied {
                    detail.note(
                        item.id,
                        &item.post_type,
                        "core",
                        "slug_copy",
                        core.id,
                        format!("Destination copy slug: {}", core.slug),
                    );
                }
                if core.defaulted > 0 {
                    detail.note(
                        item.id,
                        &item.post_type,
                        "core",
                        "labels_defaulted",
                        core.id,
                        "Missing/oversized title or slug replaced with stable defaults",
                    );
                }
                cores.insert(item.id, core);
            }
            Err(error) => {
                detail.deferred += 1;
                detail.note(
                    item.id,
                    &item.post_type,
                    "core",
                    "core_deferred",
                    None,
                    error,
                );
            }
        }
    }
    for item in &rows {
        let Some(core) = cores.get(&item.id) else {
            continue;
        };
        // Every FK is independent, so an unmapped author cannot suppress an image or term link.
        for field in ["author_id", "parent_id", "featured_image_id"] {
            if field == "featured_image_id" && item.image_invalid {
                continue;
            }
            let mut expected = None;
            let mut virtual_parent = false;
            let mut pending = None;
            if field == "parent_id" && item.parent != 0 && !invalid.contains_key(&item.id) {
                match cores.get(&item.parent) {
                    Some(parent) => {
                        expected = parent.id;
                        virtual_parent = parent.id.is_none();
                    }
                    None => pending = Some("Source parent exists but core is deferred".to_string()),
                }
            }
            let result = if let Some(error) = pending {
                Err(error)
            } else {
                record!(conn, confirm, tx, {
                    if field == "author_id" && item.author != 0 && !item.author_missing {
                        expected = Some(
                            cms_target::dependency(
                                &mut tx,
                                source.identity(),
                                "users",
                                item.author,
                                "users",
                                None,
                            )
                            .await?,
                        );
                    }
                    if field == "featured_image_id" && !item.image_absent {
                        if let Some(sid) = item.thumbnail {
                            expected = Some(
                                cms_target::dependency(
                                    &mut tx,
                                    source.identity(),
                                    "attachments",
                                    sid,
                                    "media_files",
                                    None,
                                )
                                .await?,
                            );
                        }
                    }
                    if field == "parent_id" {
                        if let Some(parent) = expected {
                            let (kind,owner,sid):(String,Option<String>,Option<String>)=sqlx::query_as("SELECT content_type,source_system,source_id FROM posts WHERE id=? FOR UPDATE").bind(parent).fetch_one(&mut *tx).await.map_err(common::db_error)?;
                            if kind != item.kind
                                || owner.as_deref() != Some(source.identity())
                                || sid != Some(item.parent.to_string())
                            {
                                return Err("parent mapping provenance differs".into());
                            }
                        }
                    }
                    cms_target::relation(
                        &mut tx,
                        source.identity(),
                        item,
                        core.id,
                        field,
                        expected,
                        virtual_parent,
                        confirm,
                        &report.run_id,
                    )
                    .await
                })
            };
            match result {
                Ok(_) => match field {
                    "author_id" => {
                        if expected.is_some() {
                            detail.authors_linked += 1;
                        }
                    }
                    "parent_id" => {
                        if expected.is_some() || virtual_parent {
                            if confirm {
                                detail.parents_linked += 1;
                            } else {
                                detail.parents_planned += 1;
                            }
                        }
                    }
                    _ => {
                        if expected.is_some() {
                            if confirm {
                                detail.images_linked += 1;
                            } else {
                                detail.images_planned += 1;
                            }
                        }
                    }
                },
                Err(error) => {
                    match field {
                        "author_id" => detail.authors_pending += 1,
                        "parent_id" => detail.parents_pending += 1,
                        _ => detail.images_pending += 1,
                    }
                    detail.note(
                        item.id,
                        &item.post_type,
                        field,
                        "relation_pending_or_conflict",
                        core.id,
                        error,
                    );
                }
            }
        }
        for link in &item.terms {
            let result = record!(conn, confirm, tx, {
                cms_target::term_link(&mut tx, source.identity(), item, core.id, link, confirm)
                    .await
            });
            match result {
                Ok(true) => {
                    if confirm {
                        detail.term_links_inserted += 1;
                    } else {
                        detail.term_links_planned += 1;
                    }
                }
                Ok(false) => detail.term_links_existing += 1,
                Err(error) => {
                    detail.term_links_pending += 1;
                    detail.note(
                        item.id,
                        &item.post_type,
                        "term_assignments",
                        "term_pending_or_conflict",
                        core.id,
                        format!("Source taxonomy {}: {error}", link.0),
                    );
                }
            }
        }
    }
    let released = sqlx::query("SELECT RELEASE_LOCK(?)")
        .bind(lock)
        .execute(&mut conn)
        .await;
    let closed = conn.close().await;
    if released.is_err() || closed.is_err() {
        detail.deferred += 1;
        detail.note(
            0,
            "",
            "infrastructure",
            "connection_ended",
            None,
            "Connection ended abnormally; reconcile committed mappings before retry",
        );
    }
    report.errors = detail.deferred
        + detail.authors_pending
        + detail.parents_invalid
        + detail.parents_pending
        + detail.images_invalid
        + detail.images_pending
        + detail.term_links_invalid
        + detail.term_links_pending;
    detail.data_complete = report.errors == 0;
    detail.complete = detail.data_complete && detail.builder_only == 0;
    report.cms_missing_authors = Some(detail.authors_absent);
    report.cms_generated_slugs = Some(detail.copied);
    report.cms_timestamp_fallbacks = Some(detail.timestamp_fallbacks);
    report.cms_featured_images_pending = Some(detail.images_pending + detail.images_planned);
    report.cms_featured_images_updated = Some(detail.images_linked);
    report.cms_term_assignments_pending =
        Some(detail.term_links_pending + detail.term_links_planned);
    report.cms_term_assignments_inserted = Some(detail.term_links_inserted);
    report.cms_contents_pending = Some(detail.contents_planned);
    report.cms_contents_updated = Some(detail.contents_inserted + detail.contents_updated);
    report.cms = Some(detail);
    Ok(report)
}
