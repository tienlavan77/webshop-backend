//! Customer compatibility adapter using the complete registered users pipeline.
//! Adapter customer dùng chung pipeline users.
use super::{
    super::{report::MigrationReport, source::WordPressSource},
    users,
};
use sqlx::MySqlPool;

/// Import customer profiles and addresses through the users importer.
/// Import profile và address customer qua importer users.
pub async fn import_customers(
    source: &WordPressSource,
    target: &MySqlPool,
    confirm: bool,
) -> Result<MigrationReport, String> {
    let mut report = users::import_users(source, target, confirm).await?;
    report.module = "customers".into();
    Ok(report)
}
