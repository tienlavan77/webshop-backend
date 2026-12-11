//! Compatibility adapter for the complete order-history aggregate.
//! Adapter tương thích, dùng chung aggregate lịch sử đơn hàng.
use super::{
    super::{report::MigrationReport, source::WordPressSource},
    orders,
};
use sqlx::MySqlPool;

/// Import the complete aggregate so a standalone history command cannot leave partial orders.
/// Import toàn bộ aggregate để lệnh lịch sử riêng không tạo đơn thiếu thành phần.
pub async fn import_shipping(
    source: &WordPressSource,
    target: &MySqlPool,
    confirm: bool,
) -> Result<MigrationReport, String> {
    let mut report = orders::import_orders(source, target, confirm).await?;
    report.module = "shipping".into();
    Ok(report)
}
