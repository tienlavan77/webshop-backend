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
