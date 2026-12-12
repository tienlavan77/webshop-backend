//! Build, sign, verify and optionally publish releases from a committed source checkout.
//! Build, ký, kiểm tra và tùy chọn phát hành từ checkout source đã commit.

use crate::shared::error::AppError;
use clap::Args;
use std::path::PathBuf;

/// Release maintainer options; signing keys remain outside the repository.
/// Tùy chọn phát hành; khóa ký được giữ ngoài repository.
#[derive(Debug, Args)]
pub struct ReleaseArgs {
    /// Source checkout (defaults to the current directory).
    #[arg(long, default_value = ".")]
    pub source: PathBuf,
    /// Private signing key file; never the key contents.
    #[arg(long)]
    pub key: PathBuf,
    /// Public key file matching the updater trust pin.
    #[arg(long)]
    pub public_key: PathBuf,
    /// Push commit/tag and publish verified assets to GitHub after all checks pass.
    #[arg(long, requires = "notes")]
    pub publish: bool,
    /// Markdown release notes file, required for publication.
    #[arg(long)]
    pub notes: Option<PathBuf>,
}

/// Delegate the full release gate to the repository's versioned packaging tools without a shell.
/// Chạy quy trình phát hành bằng tooling của repository, không ghép lệnh shell.
pub async fn execute(args: ReleaseArgs) -> Result<(), AppError> {
    let source = args.source.canonicalize()?;
    let key = args.key.canonicalize()?;
    let public_key = args.public_key.canonicalize()?;
    let mut command = tokio::process::Command::new("python3");
    command
        .arg(source.join("releases/release.py"))
        .arg("--key")
        .arg(key)
        .arg("--public-key")
        .arg(public_key)
        .current_dir(source)
        .kill_on_drop(true);
    if let Some(notes) = args.notes {
        command.arg("--notes").arg(notes.canonicalize()?);
    }
    if args.publish {
        command.arg("--publish");
    }
    if !command.status().await?.success() {
        return Err(super::update::model::invalid(
            "Release pipeline failed; see the failed step above. Existing releases were not overwritten",
        ));
    }
    Ok(())
}
