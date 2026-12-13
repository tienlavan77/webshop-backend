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
    let source = args.source.canonicalize().map_err(|error| {
        super::update::model::invalid(format!(
            "Release source path is unavailable ({}): {error}",
            args.source.display()
        ))
    })?;
    let key = args.key.canonicalize().map_err(|error| {
        super::update::model::invalid(format!(
            "Private signing key is unavailable ({}): {error}",
            args.key.display()
        ))
    })?;
    let public_key = args.public_key.canonicalize().map_err(|error| {
        super::update::model::invalid(format!(
            "Public signing key is unavailable ({}): {error}",
            args.public_key.display()
        ))
    })?;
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
        let notes = notes.canonicalize().map_err(|error| {
            super::update::model::invalid(format!(
                "Release notes file is unavailable ({}): {error}",
                notes.display()
            ))
        })?;
        command.arg("--notes").arg(notes);
    }
    if args.publish {
        command.arg("--publish");
    }
    let status = command.status().await.map_err(|error| {
        super::update::model::invalid(format!(
            "Cannot start release pipeline with python3: {error}"
        ))
    })?;
    if !status.success() {
        return Err(super::update::model::invalid(
            "Release pipeline failed; see the failed step above. Existing releases were not overwritten",
        ));
    }
    Ok(())
}
