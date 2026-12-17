//! Phase-one WooCommerce product report boundary for products, variants, meta, content and images.
//! Biên báo cáo phase một, giữ category/tag, attributes và inventory cho phase sau.
use serde::Serialize;

/// Aggregate counters for the five phase-one product tables.
/// Bộ đếm cho năm bảng phase một.
#[derive(Debug, Default, Clone, Serialize)]
pub struct ProductReport {
    pub complete: bool,
    pub data_complete: bool,
    pub checked: u64,
    pub products_inserted: u64,
    pub products_existing: u64,
    pub variants_inserted: u64,
    pub variants_existing: u64,
    pub default_variants: u64,
    pub meta_inserted: u64,
    pub meta_existing: u64,
    pub contents_inserted: u64,
    pub contents_existing: u64,
    pub images_inserted: u64,
    pub images_existing: u64,
    pub pending: u64,
    pub deferred: u64,
    pub issues: Vec<ProductIssue>,
}

/// One bounded product issue without raw credentials or content bodies.
/// Một lỗi product không chứa credential hoặc body thô.
#[derive(Debug, Clone, Serialize)]
pub struct ProductIssue {
    pub source_id: u64,
    pub entity_type: String,
    pub phase: String,
    pub code: String,
    pub target_id: Option<u64>,
    pub message: String,
}

/// Record a product issue while keeping the report safe for CLI output.
pub fn issue(
    report: &mut ProductReport,
    id: u64,
    kind: &str,
    phase: &str,
    code: &str,
    target: Option<u64>,
    message: impl Into<String>,
) {
    report.issues.push(ProductIssue {
        source_id: id,
        entity_type: kind.into(),
        phase: phase.into(),
        code: code.into(),
        target_id: target,
        message: message.into(),
    });
}
