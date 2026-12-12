//! Update CLI adapter; validates mutually exclusive modes before touching a release.
//! Adapter cập nhật CLI; kiểm tra chế độ trước khi thao tác bản phát hành.

pub mod archive;
pub mod model;
pub mod runtime;

use std::path::PathBuf;

use crate::shared::error::AppError;
use clap::Args;

/// Signed release update options. / Tùy chọn cập nhật bản phát hành đã ký.
#[derive(Debug, Args)]
pub struct UpdateArgs {
    /// Trusted bootstrap configuration. / Cấu hình bootstrap đáng tin cậy.
    #[arg(long, default_value = "update.toml")]
    pub config: PathBuf,
    /// Check signed metadata only. / Chỉ kiểm tra metadata đã ký.
    #[arg(long, conflicts_with_all = ["dry_run", "rollback"])]
    pub check: bool,
    /// Verify and stage in a temporary directory without switching services.
    /// Xác minh gói trong thư mục tạm, không đổi service.
    #[arg(long, conflicts_with = "rollback")]
    pub dry_run: bool,
    /// Select an exact stable version. / Chọn phiên bản stable cụ thể.
    #[arg(long, conflicts_with = "rollback")]
    pub version: Option<semver::Version>,
    /// Restore the previous release if the database schema is unchanged.
    /// Khôi phục bản trước nếu schema database chưa thay đổi.
    #[arg(long)]
    pub rollback: bool,
}

/// Run the updater with shared application errors. / Chạy updater dùng AppError chung.
pub async fn execute(mut args: UpdateArgs) -> Result<(), AppError> {
    if args.config == std::path::Path::new("update.toml") && !args.config.exists() {
        if let Some(root) =
            super::install_bin::release_install_root(&std::env::current_exe()?.canonicalize()?)
        {
            args.config = root.join("update.toml");
        }
    }
    runtime::execute(args).await
}
