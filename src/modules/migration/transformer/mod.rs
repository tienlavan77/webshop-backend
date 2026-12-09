//! Pure transformation contracts shared by migration extractors and importers.
//! Hợp đồng transform thuần dùng chung cho extractor và importer.

pub mod php_serialized;

use serde::{Deserialize, Serialize};

/// Normalized content status used by the target CMS.
/// Trạng thái nội dung chuẩn hóa cho CMS đích.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum ContentStatus {
    Published,
    Draft,
    Pending,
    Private,
    Scheduled,
    Archived,
}

/// Map a WordPress status without silently publishing unknown values.
/// Ánh xạ status WordPress mà không tự động publish giá trị lạ.
pub fn map_content_status(status: &str) -> Result<ContentStatus, String> {
    match status {
        "publish" => Ok(ContentStatus::Published),
        "draft" => Ok(ContentStatus::Draft),
        "pending" => Ok(ContentStatus::Pending),
        "private" => Ok(ContentStatus::Private),
        "future" => Ok(ContentStatus::Scheduled),
        "trash" => Ok(ContentStatus::Archived),
        other => Err(format!("unsupported WordPress post status: {other}")),
    }
}
