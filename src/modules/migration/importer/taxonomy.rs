//! Contract-driven terms import with isolated core and relation transactions.
//! Keeps historical taxonomy mappings, reports bad elements, and never writes term_assignments.
use super::{
    super::{report::MigrationReport, source::WordPressSource},
    common,
    terms_contract::{self, Contract},
};
use serde::Serialize;
use sqlx::{Acquire, Connection, MySqlConnection, MySqlPool, Row};
use std::collections::{BTreeMap, BTreeSet};

/// Source-scoped diagnostics; IDs distinguish term identity from term-taxonomy identity.
#[derive(Debug, Clone, Serialize)]
pub struct TermIssue {
    pub term_id: u64,
    pub taxonomy_id: u64,
    pub taxonomy: String,
    pub code: String,
    pub message: String,
}

/// Per-phase counts reflect actual committed rows or read-only plans, including incomplete relations.
#[derive(Debug, Default, Clone, Serialize)]
pub struct TermsReport {
    pub complete: bool,
    pub planned: u64,
    pub copied: u64,
    pub defaulted: u64,
    pub deferred: u64,
    pub parent_linked: u64,
    pub parent_planned: u64,
    pub parent_invalid: u64,
    pub parent_pending: u64,
    pub image_linked: u64,
    pub image_planned: u64,
    pub image_absent: u64,
    pub image_pending: u64,
    pub image_invalid: u64,
    pub orphan_taxonomies: u64,
    pub orphan_terms: u64,
    pub orphan_meta: u64,
    pub unsupported_taxonomies: BTreeMap<String, u64>,
    pub unmapped_meta_keys: BTreeMap<String, u64>,
    pub descriptions_without_target: u64,
    pub issues: Vec<TermIssue>,
}

/// Immutable source fields and optional thumbnail evidence from one source snapshot.
#[derive(Debug, Clone)]
struct Term {
    taxonomy_id: u64,
    source_id: u64,
    taxonomy: String,
    name: String,
    slug: String,
    description: String,
    parent: u64,
    image: Option<u64>,
    image_invalid: bool,
    image_absent: bool,
}

impl Term {
    /// Keep the original core fingerprint byte-compatible with existing taxonomy imports.
    fn core_hash(&self) -> Result<String, String> {
        common::fingerprint(&(
            self.source_id,
            &self.name,
            &self.slug,
            &self.taxonomy,
            &self.description,
        ))
    }
    /// Preserve the historical separate fingerprint of the source parent relationship.
    fn parent_hash(&self) -> Result<String, String> {
        common::fingerprint(&(self.source_id, &self.taxonomy, self.parent))
    }
    /// Produce source-scoped issues without leaking arbitrary source payloads.
    fn issue(&self, code: &str, message: impl Into<String>) -> TermIssue {
        TermIssue {
            term_id: self.source_id,
            taxonomy_id: self.taxonomy_id,
            taxonomy: self.taxonomy.clone(),
            code: code.into(),
            message: message.into(),
        }
    }
}

/// Normalize a missing or oversized label using the contract's stable source-identity default.
fn labels(term: &Term) -> (String, String, u64) {
    let bad_name = term.name.trim().is_empty() || term.name.chars().count() > 200;
    let bad_slug = term.slug.trim().is_empty() || term.slug.chars().count() > 200;
    (
        if bad_name {
            format!("WordPress term {}", term.taxonomy_id)
        } else {
            term.name.clone()
        },
        if bad_slug {
            format!("wp-term-{}", term.taxonomy_id)
        } else {
            term.slug.clone()
        },
        u64::from(bad_name) + u64::from(bad_slug),
    )
}

/// Verify thumbnail scalar values without silently choosing between conflicting source rows.
fn thumbnail(values: &[Option<String>]) -> Result<Option<u64>, String> {
    let mut seen = None;
    for value in values {
        let value = value.as_deref().unwrap_or("").trim();
        let parsed = if value.is_empty() || value == "0" {
            None
        } else {
            Some(
                value
                    .parse::<u64>()
                    .map_err(|_| "invalid thumbnail attachment ID")?,
            )
        };
        if seen.is_some_and(|old| old != parsed) {
            return Err("conflicting thumbnail metadata".into());
        }
        seen = Some(parsed);
    }
    Ok(seen.flatten())
}

/// Read definitions, metadata and attachment existence in a consistent read-only source snapshot.
async fn load(
    source: &WordPressSource,
    contract: &Contract,
    report: &mut TermsReport,
) -> Result<Vec<Term>, String> {
    let prefix = source.prefix();
    let mut conn = source.pool().acquire().await.map_err(common::db_error)?;
    sqlx::query("SET SESSION TRANSACTION ISOLATION LEVEL REPEATABLE READ")
        .execute(&mut *conn)
        .await
        .map_err(common::db_error)?;
    let mut tx = conn.begin().await.map_err(common::db_error)?;
    let counts: Vec<(String, i64)> = sqlx::query_as(&format!(
        "SELECT taxonomy,COUNT(*) FROM `{prefix}term_taxonomy` GROUP BY taxonomy"
    ))
    .fetch_all(&mut *tx)
    .await
    .map_err(common::db_error)?;
    for (kind, count) in counts {
        if contract.term_type(&kind).is_none() {
            report.unsupported_taxonomies.insert(kind, count as u64);
        }
    }
    report.orphan_terms=sqlx::query_scalar::<_,i64>(&format!("SELECT COUNT(*) FROM `{prefix}terms` t WHERE NOT EXISTS(SELECT 1 FROM `{prefix}term_taxonomy` tt WHERE tt.term_id=t.term_id)")).fetch_one(&mut *tx).await.map_err(common::db_error)? as u64;
    let has_meta = source
        .table_exists("termmeta")
        .await
        .map_err(common::db_error)?;
    if has_meta {
        report.orphan_meta=sqlx::query_scalar::<_,i64>(&format!("SELECT COUNT(*) FROM `{prefix}termmeta` m LEFT JOIN `{prefix}terms` t ON t.term_id=m.term_id WHERE t.term_id IS NULL")).fetch_one(&mut *tx).await.map_err(common::db_error)? as u64;
        let keys:Vec<(Option<String>,i64)>=sqlx::query_as(&format!("SELECT meta_key,COUNT(*) FROM `{prefix}termmeta` WHERE meta_key IS NULL OR meta_key<>'thumbnail_id' GROUP BY meta_key")).fetch_all(&mut *tx).await.map_err(common::db_error)?;
        for (key, count) in keys {
            report
                .unmapped_meta_keys
                .insert(key.unwrap_or_else(|| "<NULL>".into()), count as u64);
        }
    }
    let rows=sqlx::query(&format!("SELECT {} FROM `{prefix}term_taxonomy` tt LEFT JOIN `{prefix}terms` t ON t.term_id=tt.term_id WHERE tt.taxonomy IN ('category','post_tag','product_cat','product_tag') ORDER BY tt.term_taxonomy_id",contract.projection()?)).fetch_all(&mut *tx).await.map_err(common::db_error)?;
    let mut result = Vec::new();
    let mut identities = BTreeMap::<(String, u64), usize>::new();
    for row in &rows {
        let key = (
            row.try_get::<String, _>("source_taxonomy")
                .map_err(common::db_error)?,
            row.try_get::<u64, _>("source_id")
                .map_err(common::db_error)?,
        );
        *identities.entry(key).or_default() += 1;
    }
    for row in rows {
        let mut term = Term {
            taxonomy_id: row.try_get("taxonomy_id").map_err(common::db_error)?,
            source_id: row.try_get("source_id").map_err(common::db_error)?,
            taxonomy: row.try_get("source_taxonomy").map_err(common::db_error)?,
            name: row
                .try_get::<Option<String>, _>("name")
                .map_err(common::db_error)?
                .unwrap_or_default(),
            slug: row
                .try_get::<Option<String>, _>("slug")
                .map_err(common::db_error)?
                .unwrap_or_default(),
            description: row
                .try_get::<Option<String>, _>("description")
                .map_err(common::db_error)?
                .unwrap_or_default(),
            parent: row
                .try_get::<Option<u64>, _>("parent_id")
                .map_err(common::db_error)?
                .unwrap_or(0),
            image: None,
            image_invalid: false,
            image_absent: false,
        };
        if row
            .try_get::<Option<u64>, _>("source_present")
            .map_err(common::db_error)?
            .is_none()
            || term.source_id == 0
            || term.taxonomy_id == 0
            || identities.get(&(term.taxonomy.clone(), term.source_id)) != Some(&1)
        {
            report.orphan_taxonomies += 1;
            report.deferred += 1;
            report.issues.push(term.issue(
                "invalid_source_identity",
                "Missing term or ambiguous taxonomy identity; definition deferred",
            ));
            continue;
        }
        if !term.description.is_empty() {
            report.descriptions_without_target += 1;
        }
        if has_meta {
            let values:Vec<Option<String>>=sqlx::query_scalar(&format!("SELECT meta_value FROM `{prefix}termmeta` WHERE term_id=? AND meta_key='thumbnail_id' ORDER BY meta_id")).bind(term.source_id).fetch_all(&mut *tx).await.map_err(common::db_error)?;
            match thumbnail(&values) {
                Ok(image) => term.image = image,
                Err(error) => {
                    term.image_invalid = true;
                    report.image_invalid += 1;
                    report
                        .issues
                        .push(term.issue("invalid_source_thumbnail", error));
                }
            }
        }
        if let Some(image) = term.image {
            let found: bool = sqlx::query_scalar(&format!(
                "SELECT EXISTS(SELECT 1 FROM `{prefix}posts` WHERE ID=? AND post_type='attachment')"
            ))
            .bind(image)
            .fetch_one(&mut *tx)
            .await
            .map_err(common::db_error)?;
            if !found {
                term.image_absent = true;
                report.image_absent += 1;
                report.issues.push(term.issue(
                    "source_thumbnail_absent",
                    format!("Attachment {image} absent or not an attachment; image remains NULL"),
                ));
            }
        }
        result.push(term);
    }
    tx.rollback().await.map_err(common::db_error)?;
    Ok(result)
}

/// Identify invalid source parent edges without rejecting independent terms or descendants of cycles.
fn invalid_parents(terms: &[Term]) -> BTreeMap<u64, String> {
    let index: BTreeMap<_, _> = terms
        .iter()
        .map(|t| ((t.taxonomy.clone(), t.source_id), t))
        .collect();
    let mut invalid = BTreeMap::new();
    for t in terms {
        if t.parent != 0 && matches!(t.taxonomy.as_str(), "post_tag" | "product_tag") {
            invalid.insert(t.taxonomy_id, "Tag source has unexpected parent".into());
            continue;
        }
        if t.parent != 0 && !index.contains_key(&(t.taxonomy.clone(), t.parent)) {
            invalid.insert(
                t.taxonomy_id,
                "Parent missing within the same source taxonomy".into(),
            );
        }
        let mut positions = BTreeMap::new();
        let mut trail: Vec<u64> = Vec::new();
        let mut cursor = t;
        loop {
            if let Some(start) = positions.insert(cursor.taxonomy_id, trail.len()) {
                for id in &trail[start..] {
                    invalid.insert(*id, "Source parent cycle; edge left NULL".into());
                }
                break;
            }
            trail.push(cursor.taxonomy_id);
            if cursor.parent == 0 {
                break;
            }
            match index.get(&(cursor.taxonomy.clone(), cursor.parent)) {
                Some(parent) => cursor = parent,
                None => break,
            }
        }
    }
    invalid
}

/// Read target collation for unique slug planning; only schema-owned identifiers may enter SQL.
async fn collation(conn: &mut MySqlConnection) -> Result<String, String> {
    let name:String=sqlx::query_scalar("SELECT COLLATION_NAME FROM information_schema.COLUMNS WHERE TABLE_SCHEMA=DATABASE() AND TABLE_NAME='terms' AND COLUMN_NAME='slug'").fetch_one(conn).await.map_err(common::db_error)?;
    if !name.starts_with("utf8mb4_")
        || !name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
    {
        return Err("unsupported terms.slug collation".into());
    }
    Ok(name)
}

/// Match source-source duplicates using the same collation/padding semantics as the target index.
async fn slug_key(
    conn: &mut MySqlConnection,
    slug: &str,
    collation: &str,
) -> Result<String, String> {
    sqlx::query_scalar(&format!("SELECT HEX(WEIGHT_STRING(CAST(? AS CHAR CHARACTER SET utf8mb4) COLLATE {collation} AS CHAR(200)))")).bind(slug).fetch_one(conn).await.map_err(common::db_error)
}

/// Fingerprint importer-owned destination identity, including deterministic slug copies.
fn destination_hash(
    kind: &str,
    name: &str,
    slug: &str,
    term: &Term,
    source: &str,
) -> Result<String, String> {
    common::fingerprint(&(kind, name, slug, source, term.source_id, &term.taxonomy))
}

/// Core result distinguishes a virtual preflight plan from real committed target IDs.
struct Core {
    id: Option<u64>,
    slug: String,
    key: String,
    existing: bool,
    copied: bool,
    defaults: u64,
}

/// Reconcile canonical/legacy mappings or insert one term, never adopting by slug alone.
async fn core(
    conn: &mut MySqlConnection,
    source: &WordPressSource,
    term: &Term,
    contract: &Contract,
    used: &BTreeSet<(String, String)>,
    collation: &str,
    confirm: bool,
    run: &str,
) -> Result<Core, String> {
    let kind = contract
        .term_type(&term.taxonomy)
        .ok_or("unsupported taxonomy")?;
    let hash = term.core_hash()?;
    let canonical = common::existing(
        conn,
        source.identity(),
        "term_taxonomy",
        term.taxonomy_id,
        "terms",
        &hash,
    )
    .await?;
    let mut mapped = canonical;
    if mapped.is_none() {
        let legacy:Option<(u64,String,String,Option<String>)>=sqlx::query_as("SELECT m.target_entity_id,m.target_entity_type,m.source_fingerprint,t.source_taxonomy FROM migration_entity_maps m LEFT JOIN terms t ON t.id=m.target_entity_id WHERE m.source_system=? AND m.source_entity_type='terms' AND m.source_entity_id=? FOR UPDATE")
            .bind(source.identity()).bind(term.source_id.to_string()).fetch_optional(&mut *conn).await.map_err(common::db_error)?;
        if let Some((id, target, old, taxonomy)) = legacy {
            if target != "terms" || taxonomy.is_none() {
                return Err("legacy mapping target missing or wrong type".into());
            }
            if taxonomy.as_deref() == Some(&term.taxonomy) {
                if old != hash {
                    return Err("legacy source fingerprint changed".into());
                }
                mapped = Some(id);
            }
        }
    }
    let (name, base_slug, defaults) = labels(term);
    if let Some(id) = mapped {
        let row=sqlx::query("SELECT term_type,name,slug,status,source_system,source_id,source_taxonomy FROM terms WHERE id=? FOR UPDATE").bind(id).fetch_one(&mut *conn).await.map_err(common::db_error)?;
        let current_name: String = row.try_get("name").map_err(common::db_error)?;
        let slug: String = row.try_get("slug").map_err(common::db_error)?;
        if row
            .try_get::<String, _>("term_type")
            .map_err(common::db_error)?
            != kind
            || row
                .try_get::<String, _>("status")
                .map_err(common::db_error)?
                != "active"
            || row
                .try_get::<Option<String>, _>("source_system")
                .map_err(common::db_error)?
                .as_deref()
                != Some(source.identity())
            || row
                .try_get::<Option<String>, _>("source_id")
                .map_err(common::db_error)?
                != Some(term.source_id.to_string())
            || row
                .try_get::<Option<String>, _>("source_taxonomy")
                .map_err(common::db_error)?
                .as_deref()
                != Some(&term.taxonomy)
        {
            return Err("mapped target identity/ownership changed".into());
        }
        let tracked = common::existing(
            conn,
            source.identity(),
            "term_destination_v1",
            term.taxonomy_id,
            "terms",
            &destination_hash(kind, &current_name, &slug, term, source.identity())?,
        )
        .await?;
        if tracked.is_some_and(|tid| tid != id)
            || tracked.is_none() && (current_name != name || slug != base_slug)
        {
            return Err("untracked target labels differ; ownership review required".into());
        }
        if confirm && canonical.is_none() {
            common::save(
                conn,
                source.identity(),
                "term_taxonomy",
                term.taxonomy_id,
                "terms",
                id,
                &hash,
                run,
            )
            .await?;
        }
        if confirm && tracked.is_none() {
            common::save(
                conn,
                source.identity(),
                "term_destination_v1",
                term.taxonomy_id,
                "terms",
                id,
                &destination_hash(kind, &current_name, &slug, term, source.identity())?,
                run,
            )
            .await?;
        }
        return Ok(Core {
            id: Some(id),
            key: slug_key(conn, &slug, collation).await?,
            slug,
            existing: true,
            copied: false,
            defaults,
        });
    }
    let occupied:bool=sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM terms WHERE source_system=? AND source_id=? AND source_taxonomy=?)").bind(source.identity()).bind(term.source_id.to_string()).bind(&term.taxonomy).fetch_one(&mut *conn).await.map_err(common::db_error)?;
    if occupied {
        return Err(
            "source tuple already exists without a verified mapping; recovery required".into(),
        );
    }
    for ordinal in 0..100 {
        let slug = match ordinal {
            0 => base_slug.clone(),
            1 => format!("wp-term-{}", term.taxonomy_id),
            _ => format!(
                "wp-term-{}-{}-{ordinal}",
                &source.identity()[..12],
                term.taxonomy_id
            ),
        };
        let key = slug_key(conn, &slug, collation).await?;
        let collision: bool =
            sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM terms WHERE term_type=? AND slug=?)")
                .bind(kind)
                .bind(&slug)
                .fetch_one(&mut *conn)
                .await
                .map_err(common::db_error)?;
        if collision || used.contains(&(kind.into(), key.clone())) {
            continue;
        }
        let id = if confirm {
            let id=sqlx::query("INSERT INTO terms(term_type,name,slug,source_system,source_id,source_taxonomy) VALUES (?,?,?,?,?,?)").bind(kind).bind(&name).bind(&slug).bind(source.identity()).bind(term.source_id.to_string()).bind(&term.taxonomy).execute(&mut *conn).await.map_err(common::db_error)?.last_insert_id();
            common::save(
                conn,
                source.identity(),
                "term_taxonomy",
                term.taxonomy_id,
                "terms",
                id,
                &hash,
                run,
            )
            .await?;
            common::save(
                conn,
                source.identity(),
                "term_destination_v1",
                term.taxonomy_id,
                "terms",
                id,
                &destination_hash(kind, &name, &slug, term, source.identity())?,
                run,
            )
            .await?;
            Some(id)
        } else {
            None
        };
        return Ok(Core {
            id,
            slug,
            key,
            existing: false,
            copied: ordinal != 0,
            defaults,
        });
    }
    Err("no available deterministic slug after 100 candidates".into())
}

/// Detect loops against current target rows including links that predate this import.
async fn safe_target_parent(
    conn: &mut MySqlConnection,
    child: u64,
    parent: u64,
) -> Result<(), String> {
    let mut seen = BTreeSet::new();
    let mut cursor = Some(parent);
    while let Some(id) = cursor {
        if id == child || !seen.insert(id) {
            return Err("target hierarchy would contain a cycle".into());
        }
        cursor = sqlx::query_scalar::<_, Option<u64>>(
            "SELECT parent_id FROM terms WHERE id=? FOR UPDATE",
        )
        .bind(id)
        .fetch_optional(&mut *conn)
        .await
        .map_err(common::db_error)?
        .ok_or("target parent disappeared")?;
    }
    Ok(())
}

/// Verify a parent's mapped target still has the expected taxonomy and provenance.
async fn parent_target(
    conn: &mut MySqlConnection,
    source: &str,
    parent: &Term,
    id: u64,
    contract: &Contract,
) -> Result<(), String> {
    let valid:bool=sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM terms WHERE id=? AND source_system=? AND source_id=? AND source_taxonomy=? AND term_type=?)").bind(id).bind(source).bind(parent.source_id.to_string()).bind(&parent.taxonomy).bind(contract.term_type(&parent.taxonomy).ok_or("unmapped taxonomy")?).fetch_one(conn).await.map_err(common::db_error)?;
    if !valid {
        return Err("mapped parent ownership differs".into());
    }
    Ok(())
}

/// Apply one nullable relationship without overwriting edited values or saving pending fake mappings.
async fn relation(
    conn: &mut MySqlConnection,
    source: &str,
    term: &Term,
    id: Option<u64>,
    field: &str,
    namespace: &str,
    expected: Option<u64>,
    hash: &str,
    confirm: bool,
    run: &str,
) -> Result<bool, String> {
    if !["parent_id", "featured_image_id"].contains(&field) {
        return Err("unregistered relation column".into());
    }
    let tracked =
        common::existing(conn, source, namespace, term.taxonomy_id, "terms", hash).await?;
    if tracked.is_some() && tracked != id {
        return Err("relation mapping owner differs".into());
    }
    let current = if let Some(id) = id {
        sqlx::query_scalar::<_, Option<u64>>(&format!(
            "SELECT {field} FROM terms WHERE id=? FOR UPDATE"
        ))
        .bind(id)
        .fetch_one(&mut *conn)
        .await
        .map_err(common::db_error)?
    } else {
        None
    };
    if (tracked.is_some() || current.is_some()) && current != expected {
        return Err(format!("target {field} changed; preserved"));
    }
    let changed = current != expected;
    if let (Some(child), Some(parent)) = (id, expected) {
        if field == "parent_id" {
            safe_target_parent(conn, child, parent).await?;
        }
    }
    if confirm {
        let id = id.ok_or("core term pending")?;
        if changed {
            sqlx::query(&format!("UPDATE terms SET {field}=? WHERE id=?"))
                .bind(expected)
                .bind(id)
                .execute(&mut *conn)
                .await
                .map_err(common::db_error)?;
        }
        if tracked.is_none() {
            common::save(
                conn,
                source,
                namespace,
                term.taxonomy_id,
                "terms",
                id,
                hash,
                run,
            )
            .await?;
        }
    }
    Ok(changed)
}

/// Retry rolled-back lock/unique races; source and ownership conflicts require explicit review.
fn retryable(error: &str) -> bool {
    ["(code 40001)", "(code 23000)", "(code 1213)", "(code 1205)"]
        .iter()
        .any(|code| error.contains(code))
}

/// Import definitions then parent/image relations, reporting every bad term without aborting others.
pub async fn import_taxonomy(
    source: &WordPressSource,
    target: &MySqlPool,
    confirm: bool,
) -> Result<MigrationReport, String> {
    let contract = terms_contract::load()?;
    let mut detail = TermsReport::default();
    let terms = load(source, &contract, &mut detail).await?;
    let mut report = MigrationReport {
        run_id: uuid::Uuid::new_v4().to_string(),
        module: "taxonomy".into(),
        checked: (terms.len() as u64) + detail.orphan_taxonomies,
        errors: detail.deferred,
        ..Default::default()
    };
    let invalid = invalid_parents(&terms);
    detail.parent_invalid = invalid.len() as u64;
    for term in &terms {
        if let Some(message) = invalid.get(&term.taxonomy_id) {
            detail
                .issues
                .push(term.issue("invalid_source_parent", message));
        }
    }
    let index: BTreeMap<_, _> = terms
        .iter()
        .map(|t| ((t.taxonomy.clone(), t.source_id), t))
        .collect();
    let mut conn = target.acquire().await.map_err(common::db_error)?.detach();
    let lock_name = format!("terms:{}", &source.identity()[..48]);
    let got: Option<i64> = sqlx::query_scalar("SELECT GET_LOCK(?,0)")
        .bind(&lock_name)
        .fetch_one(&mut conn)
        .await
        .map_err(common::db_error)?;
    if got != Some(1) {
        return Err("another terms import for this source is running".into());
    }
    let collation = collation(&mut conn).await?;
    let mut used = BTreeSet::new();
    let mut outcomes = BTreeMap::new();
    let mut seen_targets = BTreeSet::new();
    // Pass one: persist only core terms and canonical mappings. NULL IDs exist only in preflight memory.
    for term in &terms {
        let mut attempts = 0;
        let result = loop {
            let result = async {
                let mut tx = sqlx::Connection::begin(&mut conn)
                    .await
                    .map_err(common::db_error)?;
                match core(
                    &mut tx,
                    source,
                    term,
                    &contract,
                    &used,
                    &collation,
                    confirm,
                    &report.run_id,
                )
                .await
                {
                    Ok(result) => {
                        if result.id.is_some_and(|id| seen_targets.contains(&id)) {
                            tx.rollback().await.map_err(common::db_error)?;
                            return Err("multiple taxonomy identities claim the same target".into());
                        }
                        if confirm {
                            tx.commit().await.map_err(common::db_error)?;
                        } else {
                            tx.rollback().await.map_err(common::db_error)?;
                        }
                        Ok(result)
                    }
                    Err(error) => {
                        tx.rollback().await.map_err(common::db_error)?;
                        Err(error)
                    }
                }
            }
            .await;
            if result.as_ref().err().is_some_and(|error| retryable(error)) && attempts < 2 {
                attempts += 1;
                tokio::time::sleep(std::time::Duration::from_millis(25 * attempts)).await;
                continue;
            }
            break result;
        };
        match result {
            Ok(result) => {
                used.insert((
                    contract.term_type(&term.taxonomy).unwrap().into(),
                    result.key.clone(),
                ));
                if let Some(id) = result.id {
                    seen_targets.insert(id);
                }
                if result.existing {
                    report.existing += 1;
                } else if confirm {
                    report.inserted += 1;
                } else {
                    detail.planned += 1;
                }
                detail.defaulted += result.defaults;
                detail.copied += u64::from(result.copied);
                if result.defaults > 0 {
                    detail.issues.push(term.issue(
                        "defaulted_labels",
                        "Missing/oversized name or slug replaced with stable defaults",
                    ));
                }
                if result.copied {
                    detail.issues.push(term.issue(
                        "slug_copy",
                        format!(
                            "{} slug selected: {}",
                            if confirm { "Committed" } else { "Planned" },
                            result.slug
                        ),
                    ));
                }
                outcomes.insert(term.taxonomy_id, result);
            }
            Err(error) => {
                report.errors += 1;
                detail.deferred += 1;
                detail.issues.push(term.issue("core_deferred", error));
            }
        }
    }
    // Pass two: each edge/image has its own transaction so relation errors cannot erase core terms.
    for term in &terms {
        let Some(outcome) = outcomes.get(&term.taxonomy_id) else {
            continue;
        };
        let parent = if invalid.contains_key(&term.taxonomy_id) || term.parent == 0 {
            None
        } else {
            index.get(&(term.taxonomy.clone(), term.parent)).copied()
        };
        let parent_outcome = parent.and_then(|t| outcomes.get(&t.taxonomy_id));
        if parent.is_some() && parent_outcome.is_none() {
            detail.parent_pending += 1;
            detail.issues.push(term.issue(
                "pending_parent",
                "Source parent exists but its core term did not import",
            ));
        } else {
            let expected = parent_outcome.and_then(|p| p.id);
            let virtual_parent = parent_outcome.is_some_and(|p| p.id.is_none());
            let mut attempts = 0;
            let result = loop {
                let result = async {
                    let mut tx = sqlx::Connection::begin(&mut conn)
                        .await
                        .map_err(common::db_error)?;
                    let result = async {
                        if let (Some(parent), Some(id)) = (parent, expected) {
                            parent_target(&mut tx, source.identity(), parent, id, &contract)
                                .await?;
                        }
                        if virtual_parent {
                            let tracked = common::existing(
                                &mut tx,
                                source.identity(),
                                "term_parent",
                                term.taxonomy_id,
                                "terms",
                                &term.parent_hash()?,
                            )
                            .await?;
                            if tracked.is_some() {
                                return Err(
                                    "tracked parent cannot match a pending source parent".into()
                                );
                            }
                            // A virtual plan is not a target ID and must not overwrite an existing tracked edge.
                            if let Some(id) = outcome.id {
                                let current: Option<u64> =
                                    sqlx::query_scalar("SELECT parent_id FROM terms WHERE id=?")
                                        .bind(id)
                                        .fetch_one(&mut *tx)
                                        .await
                                        .map_err(common::db_error)?;
                                if current.is_some() {
                                    return Err(
                                        "existing parent conflicts with pending source parent"
                                            .into(),
                                    );
                                }
                            }
                            return Ok(true);
                        }
                        relation(
                            &mut tx,
                            source.identity(),
                            term,
                            outcome.id,
                            "parent_id",
                            "term_parent",
                            expected,
                            &term.parent_hash()?,
                            confirm,
                            &report.run_id,
                        )
                        .await
                    }
                    .await;
                    match result {
                        Ok(changed) => {
                            if confirm {
                                tx.commit().await.map_err(common::db_error)?;
                            } else {
                                tx.rollback().await.map_err(common::db_error)?;
                            }
                            Ok(changed)
                        }
                        Err(error) => {
                            tx.rollback().await.map_err(common::db_error)?;
                            Err(error)
                        }
                    }
                }
                .await;
                if result.as_ref().err().is_some_and(|error| retryable(error)) && attempts < 2 {
                    attempts += 1;
                    tokio::time::sleep(std::time::Duration::from_millis(25 * attempts)).await;
                    continue;
                }
                break result;
            };
            match result {
                Ok(changed) => {
                    if expected.is_some() || virtual_parent {
                        if confirm {
                            detail.parent_linked += 1;
                        } else {
                            detail.parent_planned += 1;
                        }
                    }
                    if changed && confirm {
                        report.taxonomy_parents_updated =
                            Some(report.taxonomy_parents_updated.unwrap_or(0) + 1);
                    }
                }
                Err(error) => {
                    report.errors += 1;
                    detail.parent_pending += 1;
                    detail.issues.push(term.issue("parent_conflict", error));
                }
            }
        }
        if term.image_invalid {
            continue;
        }
        let mut attempts = 0;
        let result = loop {
            let result = async {
                let mut tx = sqlx::Connection::begin(&mut conn).await.map_err(common::db_error)?;
                let result: Result<bool, String> = async {
                    let expected = if term.image_absent {
                        None
                    } else if let Some(sid) = term.image {
                        let id = common::resolve(&mut tx, source.identity(), "attachments", sid, "media_files").await?;
                        let valid: bool = sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM media_files WHERE id=? AND source_system=? AND source_id=?)")
                            .bind(id).bind(source.identity()).bind(sid.to_string())
                            .fetch_one(&mut *tx).await.map_err(common::db_error)?;
                        if !valid { return Err("media mapping source ownership differs".into()); }
                        Some(id)
                    } else { None };
                    let hash = common::fingerprint(&(term.image, term.image_absent))?;
                    relation(&mut tx, source.identity(), term, outcome.id, "featured_image_id", "term_featured_image_v1", expected, &hash, confirm, &report.run_id).await?;
                    Ok(expected.is_some())
                }.await;
                match result {
                    Ok(linked) => {
                        if confirm { tx.commit().await.map_err(common::db_error)?; }
                        else { tx.rollback().await.map_err(common::db_error)?; }
                        Ok(linked)
                    }
                    Err(error) => { tx.rollback().await.map_err(common::db_error)?; Err(error) }
                }
            }.await;
            if result.as_ref().err().is_some_and(|error| retryable(error)) && attempts < 2 {
                attempts += 1;
                tokio::time::sleep(std::time::Duration::from_millis(25 * attempts)).await;
                continue;
            }
            break result;
        };
        match result {
            Ok(linked) => {
                if linked {
                    if confirm {
                        detail.image_linked += 1;
                    } else {
                        detail.image_planned += 1;
                    }
                }
            }
            Err(error) => {
                detail.image_pending += 1;
                report.errors += 1;
                detail
                    .issues
                    .push(term.issue("pending_featured_image", error));
            }
        }
    }
    let released = sqlx::query("SELECT RELEASE_LOCK(?)")
        .bind(lock_name)
        .execute(&mut conn)
        .await;
    let closed = conn.close().await;
    if released.is_err() || closed.is_err() {
        report.errors += 1;
        detail.issues.push(TermIssue {
            term_id: 0,
            taxonomy_id: 0,
            taxonomy: String::new(),
            code: "infrastructure_error".into(),
            message: "Connection ended abnormally; reconcile committed mappings before retrying"
                .into(),
        });
    }
    detail.complete = report.errors == 0
        && detail.deferred == 0
        && detail.parent_invalid == 0
        && detail.parent_pending == 0
        && detail.image_invalid == 0
        && detail.image_pending == 0;
    report.taxonomy_parent_links = Some(detail.parent_linked);
    report.taxonomy_parents_pending = Some(detail.parent_pending);
    report.terms = Some(detail);
    Ok(report)
}

#[cfg(test)]
mod tests {
    use super::*;
    /// Construct terms whose taxonomy IDs intentionally differ from their term IDs.
    fn term(id: u64, parent: u64, taxonomy: &str) -> Term {
        Term {
            taxonomy_id: 100 + id,
            source_id: id,
            taxonomy: taxonomy.into(),
            name: format!("Term {id}"),
            slug: format!("term-{id}"),
            description: String::new(),
            parent,
            image: None,
            image_invalid: false,
            image_absent: false,
        }
    }
    /// Only cycle edges and missing/cross-taxonomy parents are invalid; independent descendants survive.
    #[test]
    fn isolate_bad_edges() {
        let terms = [
            term(1, 2, "category"),
            term(2, 1, "category"),
            term(3, 1, "category"),
            term(4, 9, "category"),
            term(9, 0, "product_cat"),
            term(5, 1, "post_tag"),
        ];
        let invalid = invalid_parents(&terms);
        assert_eq!(invalid.len(), 4);
        assert!(!invalid.contains_key(&103));
        assert!(!invalid.contains_key(&109));
    }
    /// Preserve historical fingerprints while fallback labels remain stable and bounded.
    #[test]
    fn fingerprints_and_defaults() {
        let t = term(2, 1, "category");
        assert_eq!(
            t.core_hash().unwrap(),
            common::fingerprint(&(t.source_id, &t.name, &t.slug, &t.taxonomy, &t.description))
                .unwrap()
        );
        let mut next = t.clone();
        next.parent = 3;
        assert_eq!(t.core_hash().unwrap(), next.core_hash().unwrap());
        assert_ne!(t.parent_hash().unwrap(), next.parent_hash().unwrap());
        next.name = String::new();
        next.slug = "a".repeat(201);
        assert_eq!(
            labels(&next),
            ("WordPress term 102".into(), "wp-term-102".into(), 2)
        );
    }
    /// Reject ambiguous thumbnails rather than selecting the first or last row.
    #[test]
    fn thumbnail_conflicts() {
        assert_eq!(thumbnail(&[Some("0".into())]).unwrap(), None);
        assert_eq!(
            thumbnail(&[Some("7".into()), Some("7".into())]).unwrap(),
            Some(7)
        );
        assert!(thumbnail(&[Some("7".into()), Some("8".into())]).is_err());
        assert!(thumbnail(&[Some("bad".into())]).is_err());
    }
}
