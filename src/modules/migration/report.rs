//! Migration reporting and redacted error summaries.
//! Báo cáo migration và tóm tắt lỗi đã che dữ liệu nhạy cảm.

use serde::Serialize;

/// Counters emitted by every migration module.
/// Bộ đếm được xuất bởi từng module migration.
#[derive(Debug, Default, Clone, Serialize)]
pub struct MigrationReport {
    pub run_id: String,
    pub module: String,
    pub checked: u64,
    pub inserted: u64,
    pub existing: u64,
    pub skipped: u64,
    pub errors: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub media: Option<super::importer::media::MediaReport>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub terms: Option<super::importer::taxonomy::TermsReport>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cms: Option<super::importer::cms::CmsReport>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub user_warnings: Option<Vec<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub products_pending: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub product_warnings: Option<Vec<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub product_meta_checked: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub product_meta_pending: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub product_meta_inserted: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub product_contents_pending: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub product_contents_written: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub product_dependencies_pending: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub product: Option<super::importer::product_phase::ProductReport>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub product_relations: Option<super::importer::product_relations::ProductRelationReport>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub seo: Option<super::importer::seo::SeoReport>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub order_warnings: Option<Vec<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub order_failures: Option<Vec<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub attributes: Option<super::importer::attributes::AttributeReport>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cms_timestamp_fallbacks: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cms_generated_slugs: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cms_missing_authors: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub variants_generated_skus: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub variants_orphaned: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cms_featured_images_pending: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cms_featured_images_updated: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cms_term_assignments_pending: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cms_term_assignments_inserted: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cms_contents_pending: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cms_contents_updated: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub media_metadata_checked: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub media_metadata_inserted: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub media_metadata_existing: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub media_metadata_pending: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub taxonomy_parent_links: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub taxonomy_parents_pending: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub taxonomy_parents_updated: Option<u64>,
}

/// A safe migration error entry without source values or credentials.
/// Một lỗi migration an toàn không chứa giá trị nguồn hoặc credential.
#[derive(Debug, Clone, Serialize)]
pub struct MigrationErrorEntry {
    pub run_id: String,
    pub module: String,
    pub source_id: Option<String>,
    pub message: String,
}
