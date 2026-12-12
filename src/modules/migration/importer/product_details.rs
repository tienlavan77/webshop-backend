//! Product metadata extraction and non-destructive reconciliation of content, media and taxonomy links.
//! Supplements legacy product mappings without replacing their original fingerprints or destination edits.

use super::{cms, common};
use crate::modules::migration::{
    source::WordPressSource,
    transformer::php_serialized::{self, Value},
};
use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};
use sqlx::{MySqlConnection, Row};
use std::collections::{BTreeMap, BTreeSet};

/// Exact source values for one product, collected inside the caller's read snapshot.
#[derive(Debug, Serialize)]
pub(super) struct Details {
    pub id: u64,
    pub excerpt: String,
    pub body: String,
    meta: Meta,
    pub upsells: Vec<u64>,
    pub crosssells: Vec<u64>,
    pub image: Option<u64>,
    pub gallery: Vec<u64>,
    pub terms: Vec<(u64, u64, String, i32)>,
}

/// One normalized row with decimal strings bound exactly, never through floating point.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub(super) struct Meta {
    tax_status: Option<String>,
    tax_class: Option<String>,
    weight: Option<String>,
    length: Option<String>,
    width: Option<String>,
    height: Option<String>,
    weight_unit: Option<String>,
    dimension_unit: Option<String>,
    upsell_product_ids: Vec<u64>,
    crosssell_product_ids: Vec<u64>,
    category_ids: Vec<u64>,
    tag_ids: Vec<u64>,
    feature_image_id: Option<u64>,
    image_library: Vec<u64>,
    legacy_average_rating: Option<String>,
    legacy_review_count: u32,
}

/// Accept repeated identical metadata but refuse conflicting duplicate rows or SQL NULL values.
fn metadata(rows: Vec<(String, Option<String>)>) -> Result<BTreeMap<String, String>, String> {
    let mut values = BTreeMap::new();
    for (key, value) in rows {
        let value = value.ok_or_else(|| format!("NULL product metadata: {key}"))?;
        if values.get(&key).is_some_and(|old| old != &value) {
            return Err(format!("conflicting duplicate product metadata: {key}"));
        }
        values.insert(key, value);
    }
    Ok(values)
}

/// Parse optional nonnegative decimals and reject truncation/overflow before binding to SQL.
fn decimal(
    value: Option<&String>,
    scale: u32,
    integer_digits: u32,
) -> Result<Option<String>, String> {
    let Some(value) = value.filter(|s| !s.trim().is_empty()) else {
        return Ok(None);
    };
    let decimal: Decimal = value
        .trim()
        .parse()
        .map_err(|_| "invalid product decimal")?;
    let decimal = decimal.normalize();
    if decimal.is_sign_negative()
        || decimal.scale() > scale
        || decimal >= Decimal::from(10u64.pow(integer_digits))
    {
        return Err("product decimal out of range or precision".into());
    }
    Ok(Some(decimal.normalize().to_string()))
}

/// Parse positive IDs without interpreting zeros or malformed text as missing references.
fn source_id(value: &str) -> Result<u64, String> {
    let id = value
        .trim()
        .parse::<u64>()
        .map_err(|_| "invalid product reference ID")?;
    if id == 0 {
        return Err("zero product reference ID".into());
    }
    Ok(id)
}

/// Preserve gallery ordering while removing duplicate references.
fn csv_ids(value: Option<&String>) -> Result<Vec<u64>, String> {
    let mut result = vec![];
    for value in value
        .filter(|s| !s.trim().is_empty())
        .into_iter()
        .flat_map(|s| s.split(','))
    {
        let id = source_id(value)?;
        if !result.contains(&id) {
            result.push(id);
        }
    }
    Ok(result)
}

/// Decode bounded PHP ID lists without executing objects or accepting associative business payloads.
fn related_ids(value: Option<&String>) -> Result<Vec<u64>, String> {
    let Some(value) = value.filter(|s| !s.trim().is_empty()) else {
        return Ok(vec![]);
    };
    let Value::Array(values) = php_serialized::parse(value)? else {
        return Err("expected related product ID array".into());
    };
    let mut ids = BTreeSet::new();
    for (key, value) in values {
        key.parse::<u32>()
            .map_err(|_| "invalid related product array index")?;
        let Value::Text(value) = value else {
            return Err("invalid related product ID value".into());
        };
        ids.insert(source_id(&value)?);
    }
    Ok(ids.into_iter().collect())
}

/// Extract only approved product metadata; inventory, attributes and editing locks stay outside this row.
pub(super) async fn extract(
    conn: &mut MySqlConnection,
    source: &WordPressSource,
    id: u64,
    excerpt: String,
    body: String,
) -> Result<Details, String> {
    let prefix = source.prefix();
    let rows = sqlx::query_as(&format!("SELECT meta_key,meta_value FROM `{prefix}postmeta` WHERE post_id=? AND meta_key IN ('_tax_status','_tax_class','_weight','_length','_width','_height','_upsell_ids','_crosssell_ids','_thumbnail_id','_product_image_gallery','_wc_average_rating','_wc_review_count') ORDER BY meta_id"))
        .bind(id).fetch_all(&mut *conn).await.map_err(common::db_error)?;
    let values = metadata(rows)?;
    let units = metadata(sqlx::query_as(&format!("SELECT option_name,option_value FROM `{prefix}options` WHERE option_name IN ('woocommerce_weight_unit','woocommerce_dimension_unit')"))
        .fetch_all(&mut *conn).await.map_err(common::db_error)?)?;
    let tax_status = values.get("_tax_status").cloned();
    if tax_status
        .as_deref()
        .is_some_and(|s| !matches!(s, "taxable" | "shipping" | "none" | ""))
    {
        return Err("unsupported tax_status".into());
    }
    for (value, limit) in [
        (values.get("_tax_class"), 100),
        (units.get("woocommerce_weight_unit"), 20),
        (units.get("woocommerce_dimension_unit"), 20),
    ] {
        if value.is_some_and(|s| s.chars().count() > limit) {
            return Err("product metadata text too long".into());
        }
    }
    let rating = decimal(values.get("_wc_average_rating"), 2, 3)?;
    if rating
        .as_ref()
        .is_some_and(|s| s.parse::<Decimal>().is_ok_and(|d| d > Decimal::from(5)))
    {
        return Err("product rating exceeds five".into());
    }
    let terms = sqlx::query_as(&format!("SELECT tt.term_id,tt.term_taxonomy_id,tt.taxonomy,r.term_order FROM `{prefix}term_relationships` r JOIN `{prefix}term_taxonomy` tt ON tt.term_taxonomy_id=r.term_taxonomy_id WHERE r.object_id=? AND tt.taxonomy IN ('product_cat','product_tag') ORDER BY tt.term_taxonomy_id"))
        .bind(id).fetch_all(conn).await.map_err(common::db_error)?;
    let image = values
        .get("_thumbnail_id")
        .filter(|v| !v.trim().is_empty() && v.trim() != "0")
        .map(|v| source_id(v))
        .transpose()?;
    Ok(Details {
        id,
        excerpt,
        body,
        upsells: related_ids(values.get("_upsell_ids"))?,
        crosssells: related_ids(values.get("_crosssell_ids"))?,
        image,
        gallery: csv_ids(values.get("_product_image_gallery"))?,
        terms,
        meta: Meta {
            tax_status,
            tax_class: values.get("_tax_class").cloned(),
            weight: decimal(values.get("_weight"), 6, 13)?,
            length: decimal(values.get("_length"), 6, 13)?,
            width: decimal(values.get("_width"), 6, 13)?,
            height: decimal(values.get("_height"), 6, 13)?,
            weight_unit: units.get("woocommerce_weight_unit").cloned(),
            dimension_unit: units.get("woocommerce_dimension_unit").cloned(),
            legacy_average_rating: rating,
            legacy_review_count: values
                .get("_wc_review_count")
                .filter(|v| !v.is_empty())
                .map(|v| v.parse())
                .transpose()
                .map_err(|_| "invalid review count")?
                .unwrap_or(0),
            ..Default::default()
        },
    })
}

/// Resolve a mapped reference and verify the destination exists rather than trusting a stale map.
async fn reference(
    conn: &mut MySqlConnection,
    source: &str,
    kind: &str,
    sid: u64,
    table: &str,
) -> Result<u64, String> {
    let id = common::resolve(conn, source, kind, sid, table).await?;
    let exists: bool =
        sqlx::query_scalar(&format!("SELECT EXISTS(SELECT 1 FROM {table} WHERE id=?)"))
            .bind(id)
            .fetch_one(conn)
            .await
            .map_err(common::db_error)?;
    if !exists {
        return Err(format!("dangling {kind} mapping for source ID {sid}"));
    }
    Ok(id)
}

/// Build destination IDs; new related products remain explicitly pending during read-only preflight.
async fn resolve_meta(
    conn: &mut MySqlConnection,
    source: &WordPressSource,
    item: &Details,
    pending: &BTreeSet<u64>,
) -> Result<(Meta, bool), String> {
    let mut meta = item.meta.clone();
    let mut complete = true;
    for (ids, target_ids) in [
        (&item.upsells, &mut meta.upsell_product_ids),
        (&item.crosssells, &mut meta.crosssell_product_ids),
    ] {
        for sid in ids {
            if pending.contains(sid) {
                complete = false;
            } else {
                target_ids
                    .push(reference(conn, source.identity(), "products", *sid, "products").await?);
            }
        }
        target_ids.sort_unstable();
        target_ids.dedup();
    }
    meta.feature_image_id = match item.image {
        Some(sid) => {
            Some(reference(conn, source.identity(), "attachments", sid, "media_files").await?)
        }
        None => None,
    };
    for sid in &item.gallery {
        meta.image_library
            .push(reference(conn, source.identity(), "attachments", *sid, "media_files").await?);
    }
    for (sid, taxonomy_id, taxonomy, _) in &item.terms {
        let id = reference(
            conn,
            source.identity(),
            "term_taxonomy",
            *taxonomy_id,
            "terms",
        )
        .await?;
        let valid: bool = sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM terms WHERE id=? AND source_system=? AND source_id=? AND source_taxonomy=?)")
            .bind(id).bind(source.identity()).bind(sid.to_string()).bind(taxonomy).fetch_one(&mut *conn).await.map_err(common::db_error)?;
        if !valid {
            return Err("product category/tag mapping conflicts".into());
        }
        if taxonomy == "product_cat" {
            meta.category_ids.push(id);
        } else {
            meta.tag_ids.push(id);
        }
    }
    meta.category_ids.sort_unstable();
    meta.category_ids.dedup();
    meta.tag_ids.sort_unstable();
    meta.tag_ids.dedup();
    Ok((meta, complete))
}

/// Compare owned metadata fields with normalized decimal and JSON types, independent of SQL formatting.
async fn current_meta(
    conn: &mut MySqlConnection,
    id: u64,
) -> Result<Option<(u64, Meta, Option<String>, Option<String>, Option<u64>)>, String> {
    let row = sqlx::query("SELECT id,tax_status,tax_class,CAST(weight AS CHAR) weight,CAST(length AS CHAR) length,CAST(width AS CHAR) width,CAST(height AS CHAR) height,weight_unit,dimension_unit,upsell_product_ids,crosssell_product_ids,category_ids,tag_ids,feature_image_id,image_library,CAST(legacy_average_rating AS CHAR) legacy_average_rating,legacy_review_count,extra_data,source_system,source_entity_type,source_entity_id FROM product_meta WHERE product_id=? FOR UPDATE")
        .bind(id).fetch_optional(conn).await.map_err(common::db_error)?;
    let Some(row) = row else { return Ok(None) };
    let number = |key| -> Result<Option<String>, String> {
        row.try_get::<Option<String>, _>(key)
            .map_err(common::db_error)?
            .map(|s| {
                s.parse::<Decimal>()
                    .map(|d| d.normalize().to_string())
                    .map_err(|_| "invalid target decimal".into())
            })
            .transpose()
    };
    let list = |key| -> Result<Vec<u64>, String> {
        let raw: Option<serde_json::Value> = row.try_get(key).map_err(common::db_error)?;
        raw.map(serde_json::from_value)
            .transpose()
            .map_err(|_| "invalid target ID list".into())
            .map(|v| v.unwrap_or_default())
    };
    let extra: Option<serde_json::Value> = row.try_get("extra_data").map_err(common::db_error)?;
    if extra.is_some() {
        return Err("existing product_meta.extra_data requires review; refusing adoption".into());
    }
    Ok(Some((
        row.try_get("id").map_err(common::db_error)?,
        Meta {
            tax_status: row.try_get("tax_status").map_err(common::db_error)?,
            tax_class: row.try_get("tax_class").map_err(common::db_error)?,
            weight: number("weight")?,
            length: number("length")?,
            width: number("width")?,
            height: number("height")?,
            weight_unit: row.try_get("weight_unit").map_err(common::db_error)?,
            dimension_unit: row.try_get("dimension_unit").map_err(common::db_error)?,
            upsell_product_ids: list("upsell_product_ids")?,
            crosssell_product_ids: list("crosssell_product_ids")?,
            category_ids: list("category_ids")?,
            tag_ids: list("tag_ids")?,
            feature_image_id: row.try_get("feature_image_id").map_err(common::db_error)?,
            image_library: list("image_library")?,
            legacy_average_rating: number("legacy_average_rating")?,
            legacy_review_count: row
                .try_get("legacy_review_count")
                .map_err(common::db_error)?,
        },
        row.try_get("source_system").map_err(common::db_error)?,
        row.try_get("source_entity_type")
            .map_err(common::db_error)?,
        row.try_get("source_entity_id").map_err(common::db_error)?,
    )))
}

/// Reconcile exact body/excerpt while preserving every destination-owned content version.
async fn content(
    conn: &mut MySqlConnection,
    id: u64,
    item: &Details,
    confirm: bool,
) -> Result<bool, String> {
    let (hash, words, seconds) = cms::content_metrics(&item.excerpt, &item.body)?;
    if item.excerpt.len() > 65_535 {
        return Err("product excerpt exceeds TEXT byte limit".into());
    }
    let rows = sqlx::query("SELECT id,excerpt,body,body_format,content_hash,word_count,reading_time_seconds,is_current FROM contents WHERE entity_type='product' AND relation_id=? AND language_code='vi' FOR UPDATE")
        .bind(id).fetch_all(&mut *conn).await.map_err(common::db_error)?;
    if !rows.is_empty() {
        let row = rows
            .iter()
            .find(|r| r.try_get::<bool, _>("is_current").unwrap_or(false))
            .ok_or("product content has history but no current version")?;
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
            return Err("target product content differs; refusing overwrite".into());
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
            return Err("product content metrics conflict".into());
        }
        let missing = old_hash.is_none() || old_words.is_none() || old_seconds.is_none();
        if missing && confirm {
            sqlx::query("UPDATE contents SET content_hash=?,word_count=?,reading_time_seconds=?,updated_at=updated_at WHERE id=?")
                .bind(hash).bind(words).bind(seconds).bind(row.try_get::<u64,_>("id").map_err(common::db_error)?).execute(conn).await.map_err(common::db_error)?;
        }
        return Ok(missing);
    }
    if confirm {
        sqlx::query("INSERT INTO contents (entity_type,relation_id,excerpt,body,body_format,content_hash,word_count,reading_time_seconds) VALUES ('product',?,?,?,'html',?,?,?)")
            .bind(id).bind(&item.excerpt).bind(&item.body).bind(hash).bind(words).bind(seconds).execute(conn).await.map_err(common::db_error)?;
    }
    Ok(true)
}

/// Check supplemental schema contracts even when every product is new and preflight cannot allocate IDs.
pub(super) async fn validate_target(conn: &mut MySqlConnection) -> Result<(), String> {
    for query in [
        "SELECT product_id,product_variant_id,tax_status,tax_class,weight,length,width,height,weight_unit,dimension_unit,upsell_product_ids,crosssell_product_ids,category_ids,tag_ids,feature_image_id,image_library,legacy_average_rating,legacy_review_count,extra_data,source_system,source_entity_type,source_entity_id FROM product_meta WHERE 1=0",
        "SELECT entity_type,relation_id,language_code,excerpt,body,body_format,content_hash,word_count,reading_time_seconds,is_current,version FROM contents WHERE 1=0",
        "SELECT term_id,entity_type,entity_id,sort_order,source_system,source_object_id,source_taxonomy_id FROM term_assignments WHERE 1=0",
        "SELECT product_id,product_variant_id,media_file_id,sort_order FROM product_images WHERE 1=0",
    ] {
        sqlx::query(query).fetch_all(&mut *conn).await.map_err(|_|"product supplemental schema is missing or outdated; run schema migrations before import".to_string())?;
    }
    Ok(())
}

/// Supplement one mapped product without overwriting metadata or silently ignoring changed source.
/// Returns pending/written metadata and content counts plus unresolved in-batch product dependencies.
pub(super) async fn reconcile(
    conn: &mut MySqlConnection,
    source: &WordPressSource,
    item: &Details,
    id: Option<u64>,
    pending: &BTreeSet<u64>,
    confirm: bool,
    run: &str,
) -> Result<(bool, bool, bool), String> {
    let hash = common::fingerprint(item)?;
    let tracked = common::existing(
        conn,
        source.identity(),
        "product_details_v1",
        item.id,
        "products",
        &hash,
    )
    .await?;
    if tracked.is_some() && tracked != id {
        return Err("product detail mapping target conflicts".into());
    }
    let (meta, complete) = resolve_meta(conn, source, item, pending).await?;
    if item.excerpt.len() > 65_535 {
        return Err("product excerpt exceeds TEXT byte limit".into());
    }
    let Some(id) = id else {
        return Ok((true, true, !complete));
    };
    let old = current_meta(conn, id).await?;
    let mut meta_pending = false;
    if let Some((_, old, system, kind, sid)) = old {
        if system.as_deref() != Some(source.identity())
            || kind.as_deref() != Some("product")
            || sid != Some(item.id)
        {
            return Err("existing product metadata ownership conflicts".into());
        }
        let mut expected = meta.clone();
        if !complete {
            expected.upsell_product_ids = old.upsell_product_ids.clone();
            expected.crosssell_product_ids = old.crosssell_product_ids.clone();
        }
        if old != expected {
            return Err("existing product metadata differs; refusing overwrite".into());
        }
    } else {
        if tracked.is_some() {
            return Err("previously imported product metadata is missing".into());
        }
        meta_pending = true;
        if confirm {
            sqlx::query("INSERT INTO product_meta (product_id,tax_status,tax_class,weight,length,width,height,weight_unit,dimension_unit,upsell_product_ids,crosssell_product_ids,category_ids,tag_ids,feature_image_id,image_library,legacy_average_rating,legacy_review_count,source_system,source_entity_type,source_entity_id) VALUES (?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,'product',?)")
                .bind(id).bind(&meta.tax_status).bind(&meta.tax_class).bind(&meta.weight).bind(&meta.length).bind(&meta.width).bind(&meta.height)
                .bind(&meta.weight_unit).bind(&meta.dimension_unit).bind(serde_json::json!(meta.upsell_product_ids)).bind(serde_json::json!(meta.crosssell_product_ids))
                .bind(serde_json::json!(meta.category_ids)).bind(serde_json::json!(meta.tag_ids)).bind(meta.feature_image_id).bind(serde_json::json!(meta.image_library))
                .bind(&meta.legacy_average_rating).bind(meta.legacy_review_count).bind(source.identity()).bind(item.id)
                .execute(&mut *conn).await.map_err(common::db_error)?;
        }
    }
    if tracked.is_some() {
        let exists: bool = sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM contents WHERE entity_type='product' AND relation_id=? AND language_code='vi' AND is_current=TRUE)")
            .bind(id).fetch_one(&mut *conn).await.map_err(common::db_error)?;
        if !exists {
            return Err("previously imported product content is missing".into());
        }
    }
    let content_pending = content(conn, id, item, confirm).await?;
    // Add only missing links; existing conflicting business links are never replaced.
    for (_, taxonomy_id, taxonomy, order) in &item.terms {
        let term = reference(
            conn,
            source.identity(),
            "term_taxonomy",
            *taxonomy_id,
            "terms",
        )
        .await?;
        let old: Option<(i32,Option<String>,Option<String>,Option<String>)> = sqlx::query_as("SELECT sort_order,source_system,source_object_id,source_taxonomy_id FROM term_assignments WHERE term_id=? AND entity_type='product' AND entity_id=? FOR UPDATE")
            .bind(term).bind(id).fetch_optional(&mut *conn).await.map_err(common::db_error)?;
        let expected = (
            *order,
            Some(source.identity().into()),
            Some(item.id.to_string()),
            Some(taxonomy_id.to_string()),
        );
        if old.as_ref().is_some_and(|old| old != &expected) {
            return Err(format!("{taxonomy} assignment conflicts"));
        }
        if old.is_none() && confirm {
            sqlx::query("INSERT INTO term_assignments (term_id,entity_type,entity_id,sort_order,source_system,source_object_id,source_taxonomy_id) VALUES (?,'product',?,?,?,?,?)")
                .bind(term).bind(id).bind(order).bind(source.identity()).bind(item.id.to_string()).bind(taxonomy_id.to_string()).execute(&mut *conn).await.map_err(common::db_error)?;
        }
    }
    let mut images = vec![];
    for image in meta
        .feature_image_id
        .iter()
        .chain(meta.image_library.iter())
    {
        if !images.contains(image) {
            images.push(*image);
        }
    }
    for (order, image) in images.into_iter().enumerate() {
        let old: Vec<i32> = sqlx::query_scalar("SELECT sort_order FROM product_images WHERE product_id=? AND product_variant_id IS NULL AND media_file_id=? FOR UPDATE")
            .bind(id).bind(image).fetch_all(&mut *conn).await.map_err(common::db_error)?;
        if old.len() > 1 || old.first().is_some_and(|v| *v != order as i32) {
            return Err("product image link conflicts".into());
        }
        if old.is_empty() && confirm {
            sqlx::query(
                "INSERT INTO product_images (product_id,media_file_id,sort_order) VALUES (?,?,?)",
            )
            .bind(id)
            .bind(image)
            .bind(order as i32)
            .execute(&mut *conn)
            .await
            .map_err(common::db_error)?;
        }
    }
    if tracked.is_none() && confirm {
        common::save(
            conn,
            source.identity(),
            "product_details_v1",
            item.id,
            "products",
            id,
            &hash,
            run,
        )
        .await?;
    }
    Ok((meta_pending, content_pending, !complete))
}

#[cfg(test)]
mod tests {
    use super::*;
    /// Reject unrepresentable decimals rather than rounding metadata to fit the schema.
    #[test]
    fn decimal_precision_and_zero() {
        assert_eq!(decimal(Some(&"0".into()), 6, 13).unwrap(), Some("0".into()));
        assert_eq!(
            decimal(Some(&"2.500".into()), 6, 13).unwrap(),
            Some("2.5".into())
        );
        for bad in ["-1", "NaN", "10000000000000", "0.0000001"] {
            assert!(decimal(Some(&bad.into()), 6, 13).is_err());
        }
    }
    /// Reject PHP objects, booleans and malformed IDs and preserve gallery order.
    #[test]
    fn parses_lists_without_executing_php() {
        assert_eq!(
            related_ids(Some(&"a:3:{i:0;i:4;i:1;s:1:\"2\";i:2;i:4;}".into())).unwrap(),
            vec![2, 4]
        );
        assert_eq!(csv_ids(Some(&"3,1,3".into())).unwrap(), vec![3, 1]);
        for bad in ["O:1:\"X\":0:{}", "a:1:{i:0;b:1;}", "a:1:{i:0;i:0;}"] {
            assert!(related_ids(Some(&bad.into())).is_err());
        }
    }
    /// Identical duplicate source keys are accepted; contradictory values and NULL are errors.
    #[test]
    fn duplicate_metadata_policy() {
        assert!(
            metadata(vec![
                ("x".into(), Some("1".into())),
                ("x".into(), Some("1".into()))
            ])
            .is_ok()
        );
        assert!(
            metadata(vec![
                ("x".into(), Some("1".into())),
                ("x".into(), Some("2".into()))
            ])
            .is_err()
        );
        assert!(metadata(vec![("x".into(), None)]).is_err());
    }
}
