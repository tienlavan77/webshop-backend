//! Deployment migration profiles with immutable checksums and verified MariaDB recovery.
//! Profile migration triển khai giữ nguyên checksum SQLx đã phát hành.

use crate::shared::error::AppError;
use serde::{Deserialize, Serialize};
use sqlx::{
    MySqlPool,
    migrate::{MigrateError, Migrator},
};
use std::{borrow::Cow, collections::BTreeMap};

/// Installed website profile. / Loại website đã cài.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, clap::ValueEnum)]
#[serde(rename_all = "lowercase")]
pub enum SiteProfile {
    Blog,
    Shop,
}

impl SiteProfile {
    /// Stable configuration key. / Giá trị cấu hình ổn định.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Blog => "blog",
            Self::Shop => "shop",
        }
    }
}

/// Select commerce migrations without changing released SQL bytes.
/// Chọn migrations commerce mà không đổi bytes SQL đã phát hành.
pub fn is_commerce(version: i64) -> bool {
    matches!(version, 20261215000500..=20261215001300 | 20261215001800 | 20261215002200..=20261215003100 | 20261215003400..=20261215003700 | 20261215004500..=20261215004800)
}

/// Construct a profile migrator sharing the single SQLx history table.
/// Tạo migrator theo profile dùng chung bảng lịch sử SQLx.
pub fn migrator(profile: SiteProfile) -> Migrator {
    let all = sqlx::migrate!("./migrations");
    Migrator {
        migrations: Cow::Owned(
            all.iter()
                .filter(|m| profile == SiteProfile::Shop || !is_commerce(m.version))
                .cloned()
                .collect(),
        ),
        ..Migrator::DEFAULT
    }
}

/// Read the persisted profile, retaining legacy shop behavior only without an install marker.
/// Đọc profile đã lưu, giữ hành vi shop cũ khi chưa có marker cài đặt.
pub async fn installed_profile(pool: &MySqlPool) -> Result<SiteProfile, AppError> {
    let exists: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM information_schema.tables WHERE table_schema=DATABASE() AND table_name='settings'").fetch_one(pool).await?;
    if exists == 0 {
        return Ok(SiteProfile::Shop);
    }
    let value: Option<String> =
        sqlx::query_scalar("SELECT CAST(JSON_UNQUOTE(data) AS CHAR CHARACTER SET utf8mb4) FROM settings WHERE `key`='site.type'")
            .fetch_optional(pool)
            .await?;
    match value.as_deref() {
        None | Some("shop") => Ok(SiteProfile::Shop),
        Some("blog") => Ok(SiteProfile::Blog),
        _ => Err(AppError::BadRequest(
            "Unsupported installed site profile".into(),
        )),
    }
}

/// Apply or resume the selected immutable migration set through verified schema checkpoints.
pub async fn run_profile(pool: &MySqlPool, profile: SiteProfile) -> Result<(), MigrateError> {
    super::recovery::run(pool, &migrator(profile)).await
}

/// Filter signed migration inventories for a selected profile.
/// Lọc danh sách migration đã ký theo profile.
pub fn expected_history(
    all: &BTreeMap<i64, String>,
    profile: SiteProfile,
) -> BTreeMap<i64, String> {
    all.iter()
        .filter(|(v, _)| profile == SiteProfile::Shop || !is_commerce(**v))
        .map(|(v, c)| (*v, c.clone()))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    /// Blog excludes commerce while preserving every common checksum.
    /// Blog loại commerce nhưng giữ nguyên mọi checksum dùng chung.
    #[test]
    fn profile_checksums_are_immutable() {
        let shop = migrator(SiteProfile::Shop);
        let blog = migrator(SiteProfile::Blog);
        assert!(blog.iter().any(|m| m.version == 20261215003900));
        assert!(!blog.iter().any(|m| is_commerce(m.version)));
        for m in blog.iter() {
            assert_eq!(
                m.checksum,
                shop.iter()
                    .find(|s| s.version == m.version && s.migration_type == m.migration_type)
                    .unwrap()
                    .checksum
            );
        }
    }
}
