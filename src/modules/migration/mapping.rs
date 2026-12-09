//! Source-to-target mapping and checkpoint data contracts.
//! Hợp đồng dữ liệu mapping nguồn-đích và checkpoint.

use serde::{Deserialize, Serialize};

/// A stable source entity identity.
/// Định danh ổn định của entity nguồn.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SourceEntity {
    pub source_system: String,
    pub entity_type: String,
    pub source_id: String,
}

/// Mapping from one source entity to one target entity.
/// Mapping một entity nguồn sang một entity đích.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EntityMapping {
    pub source: SourceEntity,
    pub target_type: String,
    pub target_id: u64,
    pub fingerprint: String,
}

/// Durable progress marker for a migration module.
/// Mốc tiến độ bền vững của một module migration.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Checkpoint {
    pub run_id: String,
    pub module: String,
    pub cursor: String,
    pub processed: u64,
}
