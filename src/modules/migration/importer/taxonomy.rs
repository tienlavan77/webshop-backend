//! Import category/tag definitions and safely backfill taxonomy-scoped parent links.
//! Import category/tag và bổ sung parent theo taxonomy; không ghi đè quan hệ xung đột.
use super::{
    super::{report::MigrationReport, source::WordPressSource},
    common,
};
use sqlx::{MySqlConnection, MySqlPool, Row};
use std::collections::{BTreeMap, BTreeSet};

/// One supported term-taxonomy definition; WordPress parent is a term ID.
/// Định nghĩa term-taxonomy; parent WordPress là term_id, không phải taxonomy ID.
#[derive(Debug, Clone)]
struct Term {
    taxonomy_id: u64,
    source_id: u64,
    taxonomy: String,
    name: String,
    slug: String,
    description: String,
    parent: u64,
}

impl Term {
    /// Map only the taxonomies approved for common Webshop terms.
    /// Chỉ ánh xạ taxonomy đã được duyệt cho terms dùng chung.
    fn term_type(&self) -> Result<&'static str, String> {
        match self.taxonomy.as_str() {
            "category" => Ok("category"),
            "post_tag" => Ok("tag"),
            "product_cat" => Ok("product_category"),
            "product_tag" => Ok("product_tag"),
            _ => Err("unsupported common taxonomy".into()),
        }
    }

    /// Keep the historical fingerprint compatible with already imported terms.
    /// Giữ fingerprint cũ để bổ sung parent cho dữ liệu đã import.
    fn core_hash(&self) -> Result<String, String> {
        common::fingerprint(&(
            self.source_id,
            &self.name,
            &self.slug,
            &self.taxonomy,
            &self.description,
        ))
    }

    /// Track parent-source changes separately from the historical core mapping.
    /// Theo dõi thay đổi parent nguồn riêng với mapping core cũ.
    fn parent_hash(&self) -> Result<String, String> {
        common::fingerprint(&(self.source_id, &self.taxonomy, self.parent))
    }
}

/// Validate the complete scoped hierarchy and reject missing parents/cycles before writes.
/// Kiểm tra toàn bộ cây theo taxonomy, từ chối thiếu cha/vòng lặp trước khi ghi.
fn hierarchy(terms: &[Term]) -> Result<BTreeMap<(String, u64), usize>, String> {
    let mut by_source = BTreeMap::new();
    let mut taxonomy_ids = BTreeSet::new();
    for (i, term) in terms.iter().enumerate() {
        term.term_type()?;
        if term.source_id == 0
            || term.taxonomy_id == 0
            || term.name.trim().is_empty()
            || term.slug.trim().is_empty()
            || term.name.chars().count() > 200
            || term.slug.chars().count() > 200
        {
            return Err(format!(
                "taxonomy source ID {}: invalid identity/name/slug",
                term.taxonomy_id
            ));
        }
        if !taxonomy_ids.insert(term.taxonomy_id)
            || by_source
                .insert((term.taxonomy.clone(), term.source_id), i)
                .is_some()
        {
            return Err("duplicate term-taxonomy identity".into());
        }
        if matches!(term.taxonomy.as_str(), "post_tag" | "product_tag") && term.parent != 0 {
            return Err(format!(
                "taxonomy source ID {}: tags must not have parents",
                term.taxonomy_id
            ));
        }
    }
    let mut finished = BTreeSet::new();
    for start in 0..terms.len() {
        let mut trail = BTreeSet::new();
        let mut cursor = start;
        loop {
            if finished.contains(&cursor) {
                break;
            }
            if !trail.insert(cursor) {
                return Err(format!(
                    "taxonomy source ID {}: parent cycle detected",
                    terms[cursor].taxonomy_id
                ));
            }
            let term = &terms[cursor];
            if term.parent == 0 {
                break;
            }
            cursor = *by_source
                .get(&(term.taxonomy.clone(), term.parent))
                .ok_or_else(|| {
                    format!(
                        "taxonomy source ID {}: parent term {} missing in taxonomy {}",
                        term.taxonomy_id, term.parent, term.taxonomy
                    )
                })?;
        }
        finished.extend(trail);
    }
    Ok(by_source)
}

/// Check whether a target hierarchy may be adopted or repaired without overwriting edits.
/// Kiểm tra có thể bổ sung quan hệ thiếu mà không ghi đè chỉnh sửa hay không.
fn needs_parent_update(
    current: Option<u64>,
    expected: Option<u64>,
    parent_is_new: bool,
    tracked: bool,
) -> Result<bool, String> {
    if tracked {
        if parent_is_new || current != expected {
            return Err("mapped target parent changed or is missing".into());
        }
        return Ok(false);
    }
    if current.is_some() && (parent_is_new || current != expected) {
        return Err("target parent conflicts; manual review required".into());
    }
    Ok(parent_is_new || current != expected)
}

/// Verify target identity and ownership rather than trusting a stale entity map.
/// Kiểm tra identity và nguồn của term đích thay vì chỉ tin mapping.
async fn target_parent(
    conn: &mut MySqlConnection,
    id: u64,
    term: &Term,
    source: &str,
) -> Result<Option<u64>, String> {
    let row=sqlx::query("SELECT term_type,name,slug,parent_id,source_system,source_id,source_taxonomy FROM terms WHERE id=? FOR UPDATE")
        .bind(id).fetch_optional(&mut *conn).await.map_err(common::db_error)?
        .ok_or("mapped term target is missing")?;
    if row
        .try_get::<String, _>("term_type")
        .map_err(common::db_error)?
        != term.term_type()?
        || row.try_get::<String, _>("name").map_err(common::db_error)? != term.name
        || row.try_get::<String, _>("slug").map_err(common::db_error)? != term.slug
        || row
            .try_get::<Option<String>, _>("source_system")
            .map_err(common::db_error)?
            .as_deref()
            != Some(source)
        || row
            .try_get::<Option<String>, _>("source_id")
            .map_err(common::db_error)?
            != Some(term.source_id.to_string())
        || row
            .try_get::<Option<String>, _>("source_taxonomy")
            .map_err(common::db_error)?
            .as_deref()
            != Some(term.taxonomy.as_str())
    {
        return Err(format!(
            "taxonomy source ID {}: mapped target identity differs",
            term.taxonomy_id
        ));
    }
    row.try_get("parent_id").map_err(common::db_error)
}

/// Import supported definitions in two passes; parent validation also runs in read-only preflight.
/// Import định nghĩa hai lượt; preflight cũng kiểm tra parent và không ghi database đích.
pub async fn import_taxonomy(
    source: &WordPressSource,
    target: &MySqlPool,
    confirm: bool,
) -> Result<MigrationReport, String> {
    let rows=sqlx::query(&format!(
        "SELECT tt.term_taxonomy_id,tt.term_id,tt.taxonomy,tt.description,tt.parent,t.name,t.slug FROM \x60{}term_taxonomy\x60 tt LEFT JOIN \x60{}terms\x60 t ON t.term_id=tt.term_id WHERE tt.taxonomy IN ('category','post_tag','product_cat','product_tag') ORDER BY tt.term_taxonomy_id",
        source.prefix(),source.prefix()))
        .fetch_all(source.pool()).await.map_err(common::db_error)?;
    let terms = rows
        .into_iter()
        .map(|row| {
            Ok(Term {
                taxonomy_id: row.try_get("term_taxonomy_id").map_err(common::db_error)?,
                source_id: row.try_get("term_id").map_err(common::db_error)?,
                taxonomy: row.try_get("taxonomy").map_err(common::db_error)?,
                name: row.try_get("name").map_err(common::db_error)?,
                slug: row.try_get("slug").map_err(common::db_error)?,
                description: row.try_get("description").map_err(common::db_error)?,
                parent: row.try_get("parent").map_err(common::db_error)?,
            })
        })
        .collect::<Result<Vec<_>, String>>()?;
    let by_source = hierarchy(&terms)?;
    let mut report = MigrationReport {
        run_id: uuid::Uuid::new_v4().to_string(),
        module: "taxonomy".into(),
        checked: terms.len() as u64,
        ..Default::default()
    };
    let mut tx = target.begin().await.map_err(common::db_error)?;
    let mut target_ids = BTreeMap::new();
    let mut parents = BTreeMap::new();
    let mut tracked = BTreeSet::new();
    let mut pending_core = BTreeSet::new();
    let mut seen_targets = BTreeSet::new();
    let mut slugs = BTreeSet::new();
    for term in &terms {
        // Match uniqueness using the destination collation, including case/accent equivalence.
        let slug_key: String = sqlx::query_scalar(
            "SELECT HEX(WEIGHT_STRING(CONVERT(RTRIM(?) USING utf8mb4) COLLATE utf8mb4_unicode_ci))",
        )
        .bind(&term.slug)
        .fetch_one(&mut *tx)
        .await
        .map_err(common::db_error)?;
        if !slugs.insert((term.term_type()?, slug_key)) {
            return Err("duplicate source slug under target collation".into());
        }
        let hash = term.core_hash()?;
        let canonical = common::existing(
            &mut tx,
            source.identity(),
            "term_taxonomy",
            term.taxonomy_id,
            "terms",
            &hash,
        )
        .await?;
        let id = if canonical.is_some() {
            canonical
        } else {
            // Reject dangling legacy mappings instead of silently recreating their target.
            let dangling: bool = sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM migration_entity_maps m LEFT JOIN terms t ON t.id=m.target_entity_id WHERE m.source_system=? AND m.source_entity_type='terms' AND m.source_entity_id=? AND (m.target_entity_type<>'terms' OR t.id IS NULL))")
                .bind(source.identity()).bind(term.source_id.to_string())
                .fetch_one(&mut *tx).await.map_err(common::db_error)?;
            if dangling {
                return Err(format!(
                    "taxonomy source ID {}: legacy target missing or wrong type",
                    term.taxonomy_id
                ));
            }
            // Legacy maps used term_id globally. Only adopt a legacy map owned by this taxonomy.
            let legacy:Option<(u64,String,String)>=sqlx::query_as(
                "SELECT m.target_entity_id,m.target_entity_type,m.source_fingerprint FROM migration_entity_maps m JOIN terms t ON t.id=m.target_entity_id WHERE m.source_system=? AND m.source_entity_type='terms' AND m.source_entity_id=? AND t.source_taxonomy=? FOR UPDATE")
                .bind(source.identity()).bind(term.source_id.to_string()).bind(&term.taxonomy)
                .fetch_optional(&mut *tx).await.map_err(common::db_error)?;
            match legacy {
                Some((id, kind, old)) if kind == "terms" && old == hash => Some(id),
                Some(_) => {
                    return Err(format!(
                        "taxonomy source ID {}: legacy source mapping conflicts",
                        term.taxonomy_id
                    ));
                }
                None => None,
            }
        };
        if canonical.is_none() {
            pending_core.insert(term.taxonomy_id);
        }
        if let Some(id) = id {
            if !seen_targets.insert(id) {
                return Err("multiple source taxonomies resolve to one target term".into());
            }
            let parent = target_parent(&mut tx, id, term, source.identity()).await?;
            parents.insert(term.taxonomy_id, parent);
            target_ids.insert(term.taxonomy_id, id);
            report.existing += 1;
        } else {
            let collision:bool=sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM terms WHERE (term_type=? AND slug=?) OR (source_system=? AND source_id=? AND source_taxonomy=?))")
                .bind(term.term_type()?).bind(&term.slug).bind(source.identity()).bind(term.source_id.to_string()).bind(&term.taxonomy)
                .fetch_one(&mut *tx).await.map_err(common::db_error)?;
            if collision {
                return Err(format!(
                    "taxonomy source ID {}: unmapped target collision",
                    term.taxonomy_id
                ));
            }
            parents.insert(term.taxonomy_id, None);
        }
        let parent_map = common::existing(
            &mut tx,
            source.identity(),
            "term_parent",
            term.taxonomy_id,
            "terms",
            &term.parent_hash()?,
        )
        .await?;
        if let Some(parent_map) = parent_map {
            if target_ids.get(&term.taxonomy_id) != Some(&parent_map) {
                return Err("parent mapping target is missing or conflicts".into());
            }
            tracked.insert(term.taxonomy_id);
        }
    }
    // Resolve expected target parents from the scoped source tree, never from raw WordPress IDs.
    let mut pending = 0u64;
    for term in &terms {
        let parent = if term.parent == 0 {
            None
        } else {
            Some(&terms[by_source[&(term.taxonomy.clone(), term.parent)]])
        };
        let expected = parent.and_then(|p| target_ids.get(&p.taxonomy_id).copied());
        let parent_is_new = parent.is_some() && expected.is_none();
        if needs_parent_update(
            parents[&term.taxonomy_id],
            expected,
            parent_is_new,
            tracked.contains(&term.taxonomy_id),
        )
        .map_err(|e| format!("taxonomy source ID {}: {e}", term.taxonomy_id))?
        {
            pending += 1;
        }
    }
    // Pass one: all target definitions and stable IDs exist before any parent is set.
    if confirm {
        for term in &terms {
            let id = if let Some(id) = target_ids.get(&term.taxonomy_id) {
                *id
            } else {
                let id=sqlx::query("INSERT INTO terms (term_type,name,slug,source_system,source_id,source_taxonomy) VALUES (?,?,?,?,?,?)")
                    .bind(term.term_type()?).bind(&term.name).bind(&term.slug).bind(source.identity()).bind(term.source_id.to_string()).bind(&term.taxonomy)
                    .execute(&mut *tx).await.map_err(common::db_error)?.last_insert_id();
                target_ids.insert(term.taxonomy_id, id);
                report.inserted += 1;
                id
            };
            if pending_core.contains(&term.taxonomy_id) {
                common::save(
                    &mut tx,
                    source.identity(),
                    "term_taxonomy",
                    term.taxonomy_id,
                    "terms",
                    id,
                    &term.core_hash()?,
                    &report.run_id,
                )
                .await?;
            }
        }
        // Pass two: backfill parents and persist a parent-source fingerprint for future reruns.
        for term in &terms {
            let id = target_ids[&term.taxonomy_id];
            let expected = if term.parent == 0 {
                None
            } else {
                let parent = &terms[by_source[&(term.taxonomy.clone(), term.parent)]];
                Some(target_ids[&parent.taxonomy_id])
            };
            if parents[&term.taxonomy_id] != expected {
                sqlx::query("UPDATE terms SET parent_id=? WHERE id=?")
                    .bind(expected)
                    .bind(id)
                    .execute(&mut *tx)
                    .await
                    .map_err(common::db_error)?;
            }
            if !tracked.contains(&term.taxonomy_id) {
                common::save(
                    &mut tx,
                    source.identity(),
                    "term_parent",
                    term.taxonomy_id,
                    "terms",
                    id,
                    &term.parent_hash()?,
                    &report.run_id,
                )
                .await?;
            }
            // Reconcile every edge (including roots) in the same transaction.
            if target_parent(&mut tx, id, term, source.identity()).await? != expected {
                return Err("taxonomy parent reconciliation failed".into());
            }
        }
    }
    report.taxonomy_parent_links = Some(terms.iter().filter(|t| t.parent != 0).count() as u64);
    report.taxonomy_parents_pending = Some(if confirm { 0 } else { pending });
    report.taxonomy_parents_updated = Some(if confirm { pending } else { 0 });
    if confirm {
        tx.commit().await.map_err(common::db_error)?
    } else {
        tx.rollback().await.map_err(common::db_error)?
    }
    Ok(report)
}

#[cfg(test)]
mod tests {
    use super::*;
    /// Build one scoped category fixture with independently assigned taxonomy IDs.
    /// Tạo fixture category, taxonomy ID không trùng term ID.
    fn category(id: u64, parent: u64, taxonomy: &str) -> Term {
        Term {
            taxonomy_id: 100 + id,
            source_id: id,
            parent,
            taxonomy: taxonomy.into(),
            name: format!("Category {id}"),
            slug: format!("category-{id}"),
            description: String::new(),
        }
    }
    /// Permit children before parents and preserve taxonomy-scoped identity.
    /// Chấp nhận con đứng trước cha và giữ identity theo taxonomy.
    #[test]
    fn unordered_scoped_hierarchy() {
        let terms = vec![
            category(3, 2, "product_cat"),
            category(2, 1, "product_cat"),
            category(1, 0, "product_cat"),
        ];
        let index = hierarchy(&terms).unwrap();
        assert_eq!(index[&("product_cat".into(), 1)], 2);
        assert_eq!(terms[index[&("product_cat".into(), 2)]].source_id, 2);
    }
    /// Reject self-parenting, long cycles, cross-taxonomy parents and hierarchical tags.
    /// Từ chối tự làm cha, vòng lặp, cha khác taxonomy và tag phân cấp.
    #[test]
    fn rejects_invalid_graphs() {
        assert!(hierarchy(&[category(1, 1, "category")]).is_err());
        assert!(hierarchy(&[category(1, 2, "category"), category(2, 1, "category")]).is_err());
        assert!(hierarchy(&[category(1, 2, "category"), category(2, 0, "product_cat")]).is_err());
        assert!(hierarchy(&[category(1, 2, "post_tag"), category(2, 0, "post_tag")]).is_err());
    }
    /// Only adopt missing links once; later target/source edits must conflict.
    /// Chỉ bổ sung liên kết thiếu lần đầu; thay đổi sau đó phải báo xung đột.
    #[test]
    fn parent_backfill_policy() {
        assert_eq!(
            needs_parent_update(None, Some(800), false, false).unwrap(),
            true
        );
        assert_eq!(
            needs_parent_update(Some(800), Some(800), false, true).unwrap(),
            false
        );
        assert!(needs_parent_update(Some(900), Some(800), false, false).is_err());
        assert!(needs_parent_update(None, Some(800), false, true).is_err());
        assert!(needs_parent_update(Some(800), None, false, false).is_err());
        assert_eq!(needs_parent_update(None, None, true, false).unwrap(), true);
        assert_eq!(needs_parent_update(None, None, false, true).unwrap(), false);
    }
    /// Keep legacy fingerprints unchanged while separately tracking changed source parents.
    /// Giữ fingerprint cũ và theo dõi parent nguồn bằng fingerprint riêng.
    #[test]
    fn fingerprint_compatibility() {
        let term = category(2, 1, "category");
        let mut changed = term.clone();
        changed.parent = 3;
        assert_eq!(term.core_hash().unwrap(), changed.core_hash().unwrap());
        assert_ne!(term.parent_hash().unwrap(), changed.parent_hash().unwrap());
    }
}
