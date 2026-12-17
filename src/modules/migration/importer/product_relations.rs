//! Import product taxonomy assignments and media links as isolated backfill modules.
//! Bổ sung term assignments và product images độc lập, không tạo lại product core.
use super::super::{report::MigrationReport, source::WordPressSource};
use super::common;
use serde::Serialize;
use sqlx::{MySqlPool, Row};

/// Per-module product relation counters and safe diagnostics.
#[derive(Debug, Default, Clone, Serialize)]
pub struct ProductRelationReport {
    pub complete: bool,
    pub checked: u64,
    pub inserted: u64,
    pub existing: u64,
    pub pending: u64,
    pub invalid: u64,
    pub conflicts: u64,
    pub issues: Vec<ProductRelationIssue>,
}
/// One bounded product relation issue without source payloads.
#[derive(Debug, Clone, Serialize)]
pub struct ProductRelationIssue {
    pub source_id: u64,
    pub phase: String,
    pub code: String,
    pub message: String,
}
fn issue(r: &mut ProductRelationReport, id: u64, phase: &str, code: &str, msg: impl Into<String>) {
    r.issues.push(ProductRelationIssue {
        source_id: id,
        phase: phase.into(),
        code: code.into(),
        message: msg.into(),
    });
}

/// Import product category/tag assignments after terms and product mappings exist.
pub async fn import_product_terms(
    source: &WordPressSource,
    target: &MySqlPool,
    confirm: bool,
) -> Result<MigrationReport, String> {
    let prefix = source.prefix();
    let mut r = ProductRelationReport::default();
    let rows=sqlx::query(&format!("SELECT r.object_id,r.term_taxonomy_id,tt.term_id,tt.taxonomy,COALESCE(r.term_order,0) sort_order FROM `{prefix}term_relationships` r LEFT JOIN `{prefix}term_taxonomy` tt ON tt.term_taxonomy_id=r.term_taxonomy_id WHERE tt.taxonomy IN ('product_cat','product_tag') OR tt.taxonomy IS NULL ORDER BY r.object_id,r.term_taxonomy_id")).fetch_all(source.pool()).await.map_err(common::db_error)?;
    r.checked = rows.len() as u64;
    for row in rows {
        let product: u64 = row.try_get("object_id").map_err(common::db_error)?;
        let taxonomy_id: u64 = row.try_get("term_taxonomy_id").map_err(common::db_error)?;
        let taxonomy: Option<String> = row.try_get("taxonomy").map_err(common::db_error)?;
        let term: Option<u64> = row.try_get("term_id").map_err(common::db_error)?;
        let order: i32 = row.try_get("sort_order").map_err(common::db_error)?;
        let Some(taxonomy) = taxonomy else {
            r.invalid += 1;
            issue(
                &mut r,
                product,
                "source",
                "orphan_taxonomy",
                format!("term_taxonomy {taxonomy_id} missing"),
            );
            continue;
        };
        let Some(term) = term else {
            r.invalid += 1;
            issue(&mut r, product, "source", "orphan_term", "term missing");
            continue;
        };
        let mut tx = target.begin().await.map_err(common::db_error)?;
        let result: Result<bool,String>=async{
            let product_id=common::resolve(&mut tx,source.identity(),"products",product,"products").await?;
            let term_id=common::resolve(&mut tx,source.identity(),"term_taxonomy",taxonomy_id,"terms").await?;
            let valid:bool=sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM terms WHERE id=? AND source_system=? AND source_id=? AND source_taxonomy=? AND term_type=?)").bind(term_id).bind(source.identity()).bind(term.to_string()).bind(&taxonomy).bind(if taxonomy=="product_cat"{"product_category"}else{"product_tag"}).fetch_one(&mut *tx).await.map_err(common::db_error)?;if !valid{return Err("term provenance/type differs".into());}
            let old:Option<(i32,Option<String>,Option<String>)>=sqlx::query_as("SELECT sort_order,source_system,source_taxonomy_id FROM term_assignments WHERE term_id=? AND entity_type='product' AND entity_id=? FOR UPDATE").bind(term_id).bind(product_id).fetch_optional(&mut *tx).await.map_err(common::db_error)?;
            let expected=(order,Some(source.identity().to_string()),Some(taxonomy_id.to_string()));
            if let Some(old)=old{if old!=(expected.0,expected.1.clone(),expected.2.clone()){return Err("target assignment provenance/sort conflict".into());}return Ok(false)}
            if confirm{sqlx::query("INSERT INTO term_assignments(term_id,entity_type,entity_id,sort_order,source_system,source_object_id,source_taxonomy_id) VALUES(?,'product',?,?,?,?,?)").bind(term_id).bind(product_id).bind(order).bind(source.identity()).bind(product.to_string()).bind(taxonomy_id.to_string()).execute(&mut *tx).await.map_err(common::db_error)?;}Ok(true)
        }.await;
        match result {
            Ok(true) => {
                if confirm {
                    r.inserted += 1
                } else {
                    r.pending += 1
                };
                tx.commit().await.map_err(common::db_error)?
            }
            Ok(false) => {
                r.existing += 1;
                tx.rollback().await.map_err(common::db_error)?
            }
            Err(e) => {
                r.pending += 1;
                issue(&mut r, product, "target", "pending_or_conflict", e);
                tx.rollback().await.map_err(common::db_error)?
            }
        }
    }
    r.complete = r.pending == 0 && r.invalid == 0 && r.conflicts == 0;
    let mut out = MigrationReport {
        run_id: uuid::Uuid::new_v4().to_string(),
        module: "product-terms".into(),
        checked: r.checked,
        inserted: r.inserted,
        existing: r.existing,
        errors: r.invalid + r.conflicts,
        product_relations: Some(r.clone()),
        ..Default::default()
    };
    if !confirm {
        out.inserted = 0;
    }
    Ok(out)
}

/// Import product and variant image links after media mappings are available.
pub async fn import_product_images(
    source: &WordPressSource,
    target: &MySqlPool,
    confirm: bool,
) -> Result<MigrationReport, String> {
    let prefix = source.prefix();
    let mut r = ProductRelationReport::default();
    let rows=sqlx::query(&format!("SELECT p.ID,p.post_type,p.post_parent,pm.meta_key,pm.meta_value FROM `{prefix}posts` p JOIN `{prefix}postmeta` pm ON pm.post_id=p.ID WHERE p.post_type IN ('product','product_variation') AND pm.meta_key IN ('_thumbnail_id','_product_image_gallery') ORDER BY p.ID,pm.meta_id")).fetch_all(source.pool()).await.map_err(common::db_error)?;
    r.checked = rows.len() as u64;
    for row in rows {
        let sid: u64 = row.try_get("ID").map_err(common::db_error)?;
        let kind: String = row.try_get("post_type").map_err(common::db_error)?;
        let parent: u64 = row.try_get("post_parent").map_err(common::db_error)?;
        let key: String = row.try_get("meta_key").map_err(common::db_error)?;
        let raw: Option<String> = row.try_get("meta_value").map_err(common::db_error)?;
        let raw = raw.unwrap_or_default();
        let mut media = Vec::new();
        if key == "_thumbnail_id" {
            if let Ok(id) = raw.trim().parse::<u64>() {
                if id > 0 {
                    media.push(id)
                }
            }
        } else {
            for x in raw.split(',') {
                if let Ok(id) = x.trim().parse::<u64>() {
                    if id > 0 && !media.contains(&id) {
                        media.push(id)
                    }
                }
            }
        }
        if media.is_empty() {
            continue;
        }
        let mut tx = target.begin().await.map_err(common::db_error)?;
        let result: Result<(),String>=async{let (product_id,variant_id) = if kind=="product"{(common::resolve(&mut tx,source.identity(),"products",sid,"products").await?,None)}else{let v=common::resolve(&mut tx,source.identity(),"product_variations",sid,"product_variants").await?;let p=common::resolve(&mut tx,source.identity(),"products",parent,"products").await?;(p,Some(v))};for (idx,source_media) in media.iter().enumerate(){let media_id=common::resolve(&mut tx,source.identity(),"attachments",*source_media,"media_files").await?;let old:Option<i32>=sqlx::query_scalar("SELECT sort_order FROM product_images WHERE product_id=? AND product_variant_id <=> ? AND media_file_id=?").bind(product_id).bind(variant_id).bind(media_id).fetch_optional(&mut *tx).await.map_err(common::db_error)?;if let Some(old)=old{if old!=idx as i32{return Err("target image sort conflict".into())}r.existing+=1}else{if confirm{sqlx::query("INSERT INTO product_images(product_id,product_variant_id,media_file_id,sort_order) VALUES(?,?,?,?)").bind(product_id).bind(variant_id).bind(media_id).bind(idx as i32).execute(&mut *tx).await.map_err(common::db_error)?;r.inserted+=1}else{r.pending+=1}}}Ok(())}.await;
        match result {
            Ok(()) => tx.commit().await.map_err(common::db_error)?,
            Err(e) => {
                r.pending += 1;
                issue(&mut r, sid, "images", "pending_or_conflict", e);
                tx.rollback().await.map_err(common::db_error)?
            }
        }
    }
    r.complete = r.pending == 0 && r.invalid == 0 && r.conflicts == 0;
    let mut out = MigrationReport {
        run_id: uuid::Uuid::new_v4().to_string(),
        module: "product-images".into(),
        checked: r.checked,
        inserted: r.inserted,
        existing: r.existing,
        errors: r.invalid + r.conflicts,
        product_relations: Some(r.clone()),
        ..Default::default()
    };
    if !confirm {
        out.inserted = 0;
    }
    Ok(out)
}
