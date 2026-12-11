//! Signed first-release installer and non-mutating download verification.
//! Bộ cài release đầu tiên đã ký và kiểm tra tải không thay đổi hệ thống.

use super::{
    deployment::{self, Deployment},
    update::{
        archive,
        model::{self, Config, invalid},
        runtime,
    },
};
use crate::shared::error::AppError;
use clap::Args;
use serde::Deserialize;
use std::{
    fs::{self, File},
    path::{Path, PathBuf},
    time::Duration,
};

/// Bootstrap options; public trust is pinned before downloading metadata.
/// Tùy chọn bootstrap; khóa tin cậy được pin trước khi tải metadata.
#[derive(Debug, Args)]
pub struct BootstrapArgs {
    #[arg(long, default_value = ".")]
    pub install_root: PathBuf,
    #[arg(long)]
    pub version: Option<semver::Version>,
    /// Trusted Minisign key from release documentation. / Khóa tin cậy từ tài liệu release.
    #[arg(long, default_value = model::RELEASE_PUBLIC_KEY)]
    pub public_key: String,
    /// Download/verify only; never modify installation paths. / Chỉ tải/xác minh.
    #[arg(long)]
    pub check: bool,
    /// Reuse a verified release after an interrupted bootstrap. / Dùng lại release đã xác minh sau gián đoạn.
    #[arg(long)]
    pub resume: bool,
    /// Trust the invoking user's shared writable group (including all members).
    /// Tin cậy group có quyền ghi dùng chung của user gọi sudo (gồm mọi thành viên).
    #[arg(long)]
    pub allow_shared_group: bool,
}

#[derive(Deserialize)]
struct Release {
    tag_name: String,
    draft: bool,
    prerelease: bool,
    assets: Vec<Asset>,
}
#[derive(Deserialize)]
struct Asset {
    name: String,
    url: String,
}

/// Select one unambiguous asset from the release. / Chọn một asset duy nhất.
fn asset<'a>(release: &'a Release, name: &str) -> Result<&'a str, AppError> {
    let found: Vec<_> = release
        .assets
        .iter()
        .filter(|item| item.name == name)
        .collect();
    if found.len() != 1 {
        return Err(invalid(format!("Release must contain exactly one {name}")));
    }
    Ok(&found[0].url)
}

/// Probe the signed CLI without configuration or database writes.
/// Thử CLI đã ký, không cấu hình hoặc ghi database.
async fn probe(path: &Path, version: &semver::Version) -> Result<(), AppError> {
    let result = tokio::time::timeout(
        Duration::from_secs(10),
        tokio::process::Command::new(path.join("bin/webshop"))
            .arg("--version")
            .env_clear()
            .kill_on_drop(true)
            .output(),
    )
    .await
    .map_err(|_| invalid("CLI version probe timed out"))??;
    if !result.status.success()
        || String::from_utf8_lossy(&result.stdout).trim() != format!("webshop {version}")
    {
        return Err(invalid("Downloaded CLI version probe failed"));
    }
    Ok(())
}

/// Resolve the default dot or relative target against the current working directory.
/// Resolve dấu chấm mặc định hoặc đường dẫn tương đối theo thư mục đang đứng.
fn installation_root(path: &Path) -> Result<PathBuf, AppError> {
    let absolute = if path.is_absolute() {
        path.to_owned()
    } else {
        std::env::current_dir()?.join(path)
    };
    if absolute.exists() {
        Ok(fs::canonicalize(absolute)?)
    } else {
        Ok(absolute)
    }
}

/// Derive only installation-local management files, leaving system-wide installs alone.
/// Chỉ tạo đường dẫn quản trị local, không đụng bản cài toàn hệ thống.
fn management_paths(root: &Path) -> (PathBuf, PathBuf) {
    (root.join("webshop"), root.join("update.toml"))
}

/// Download, verify, then install; reject live installations and preserve shared data.
/// Tải/xác minh rồi cài; chặn bản cài đang hoạt động và giữ dữ liệu shared.
pub async fn execute(mut args: BootstrapArgs) -> Result<(), AppError> {
    args.install_root = installation_root(&args.install_root)?;
    deployment::validate_root(&args.install_root)?;
    let accepted_shared_group = if args.allow_shared_group {
        use std::os::unix::fs::MetadataExt;
        let parent = args
            .install_root
            .parent()
            .ok_or_else(|| invalid("Missing install parent"))?;
        let directory = if args.install_root.exists() {
            args.install_root.as_path()
        } else {
            parent
        };
        let gid = fs::metadata(directory)?.gid();
        eprintln!(
            "Explicitly trusting writable group GID {gid}: its members can replace deployment binaries via writable parents."
        );
        Some(gid)
    } else {
        None
    };
    runtime::accept_shared_group(accepted_shared_group);
    minisign_verify::PublicKey::from_base64(&args.public_key)
        .map_err(|_| invalid("Invalid trusted public key"))?;
    if !args.check {
        deployment::require_root()?;
    }
    if args
        .version
        .as_ref()
        .is_some_and(|v| !v.pre.is_empty() || !v.build.is_empty())
    {
        return Err(invalid("Choose an exact stable version"));
    }
    let (cli_link, update_path) = management_paths(&args.install_root);
    if !args.check {
        let parent = args
            .install_root
            .parent()
            .ok_or_else(|| invalid("Missing installation parent"))?;
        runtime::trusted_path(parent)?;
        if args.install_root.exists() {
            runtime::trusted_path(&args.install_root)?;
            if args.install_root.join("current").exists() && !args.resume {
                return Err(invalid(
                    "Existing install: use webshop update; --resume only repairs bootstrap without sites",
                ));
            }
            let sites = args.install_root.join("sites");
            if sites.exists() && fs::read_dir(sites)?.next().is_some() {
                return Err(invalid(
                    "Bootstrap cannot replace an installation containing sites; use update",
                ));
            }
        }
        if fs::symlink_metadata(&cli_link).is_ok() {
            let meta = fs::symlink_metadata(&cli_link)?;
            if !meta.file_type().is_symlink()
                || fs::read_link(&cli_link)? != PathBuf::from("current/bin/webshop")
            {
                return Err(invalid(
                    "Existing local webshop entry is not the expected current/bin/webshop symlink",
                ));
            }
        }
    }
    let client = runtime::client()?;
    let selector = args
        .version
        .as_ref()
        .map(|v| format!("tags/v{v}"))
        .unwrap_or_else(|| "latest".into());
    let mut bytes = Vec::new();
    runtime::download(
        &client,
        &format!(
            "https://api.github.com/repos/{}/releases/{selector}",
            model::REPOSITORY
        ),
        2 * 1024 * 1024,
        &mut bytes,
    )
    .await?;
    let release: Release =
        serde_json::from_slice(&bytes).map_err(|_| invalid("Invalid GitHub release response"))?;
    if release.draft || release.prerelease {
        return Err(invalid("Draft or prerelease is not allowed"));
    }
    let name = format!("release-manifest-{}.json", model::target()?);
    let mut metadata = Vec::new();
    let mut signature = Vec::new();
    runtime::download(&client, asset(&release, &name)?, 1024 * 1024, &mut metadata).await?;
    runtime::download(
        &client,
        asset(&release, &format!("{name}.minisig"))?,
        16384,
        &mut signature,
    )
    .await?;
    let config = Config {
        install_root: args.install_root.clone(),
        public_key: args.public_key.clone(),
        env_file: PathBuf::new(),
        services: vec![],
        readiness_url: String::new(),
    };
    let manifest = runtime::verified_manifest(&config, &metadata, &signature)?;
    if release.tag_name != format!("v{}", manifest.version)
        || args
            .version
            .as_ref()
            .is_some_and(|v| *v != manifest.version)
    {
        return Err(invalid("Signed version does not match selected tag"));
    }
    runtime::verify_glibc(&manifest).await?;
    let _lock = if args.check {
        None
    } else {
        deployment::directory(&args.install_root, 0o755)?;
        Some(deployment::lock(&args.install_root)?)
    };
    let temp = if args.check {
        tempfile::tempdir()?
    } else {
        tempfile::tempdir_in(&args.install_root)?
    };
    let archive_path = temp.path().join("release.tar.gz");
    let mut file = File::create(&archive_path)?;
    runtime::download(
        &client,
        asset(&release, &manifest.artifact.name)?,
        manifest.artifact.size,
        &mut file,
    )
    .await?;
    file.sync_all()?;
    let payload = temp.path().join("payload");
    fs::create_dir(&payload)?;
    use std::os::unix::fs::PermissionsExt;
    fs::set_permissions(&payload, fs::Permissions::from_mode(0o755))?;
    archive::extract(&archive_path, &payload, &manifest)?;
    probe(&payload, &manifest.version).await?;
    if args.check {
        println!(
            "Bootstrap check passed: signed manifest, archive, binaries, glibc and CLI version verified. No installation changed."
        );
        return Ok(());
    }
    for name in ["sites", "releases", "shared", "backups"] {
        deployment::directory(
            &args.install_root.join(name),
            if name == "backups" { 0o700 } else { 0o755 },
        )?;
    }
    let destination = args
        .install_root
        .join("releases")
        .join(format!("v{}", manifest.version));
    deployment::write(&payload.join("release-manifest.json"), &metadata, 0o644)?;
    deployment::write(
        &payload.join("release-manifest.json.minisig"),
        &signature,
        0o644,
    )?;
    if destination.exists() {
        if !args.resume {
            return Err(invalid(
                "Release exists; use --resume after inspecting bootstrap state",
            ));
        }
        let existing = runtime::installed(&config, &destination)?;
        if serde_json::to_vec(&existing).ok() != serde_json::to_vec(&manifest).ok() {
            return Err(invalid("Existing release differs from signed package"));
        }
    } else {
        fs::rename(&payload, &destination)?;
        File::open(args.install_root.join("releases"))?.sync_all()?;
    }
    let deploy = Deployment {
        install_root: args.install_root.clone(),
        public_key: args.public_key,
        accepted_shared_group,
    };
    let encoded = toml::to_string_pretty(&deploy)
        .map_err(|_| invalid("Cannot encode bootstrap configuration"))?;
    let config_path = args.install_root.join("bootstrap.toml");
    if config_path.exists() && fs::read_to_string(&config_path)? != encoded {
        return Err(invalid(
            "Existing bootstrap config differs; refusing trust/key replacement",
        ));
    }
    deployment::write(&config_path, encoded.as_bytes(), 0o644)?;
    if update_path.exists() && fs::read_to_string(&update_path)? != encoded {
        return Err(invalid(
            "Existing local update.toml differs; refusing configuration overwrite",
        ));
    }
    deployment::write(&update_path, encoded.as_bytes(), 0o644)?;
    runtime::switch(&config, "current", &destination)?;
    if fs::symlink_metadata(&cli_link).is_err() {
        std::os::unix::fs::symlink("current/bin/webshop", &cli_link)?;
        File::open(&args.install_root)?.sync_all()?;
    }
    println!(
        "Installed Webshop {} at {}. From that directory run: sudo ./webshop install --site shop-a",
        manifest.version,
        args.install_root.display()
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    /// Two local installations never share a CLI pointer or updater config.
    /// Hai bản cài local không chia sẻ con trỏ CLI hoặc cấu hình updater.
    #[test]
    fn management_files_stay_in_each_install_root() {
        let first = tempfile::tempdir().unwrap();
        let second = tempfile::tempdir().unwrap();
        let (cli, config) = management_paths(first.path());
        assert_eq!(cli, first.path().join("webshop"));
        assert_eq!(config, first.path().join("update.toml"));
        assert_ne!(
            management_paths(first.path()),
            management_paths(second.path())
        );
        std::os::unix::fs::symlink("current/bin/webshop", &cli).unwrap();
        assert_eq!(
            fs::read_link(cli).unwrap(),
            PathBuf::from("current/bin/webshop")
        );
    }

    /// Dot means the exact working directory, never a fixed system root.
    /// Dấu chấm là đúng thư mục đang đứng, không phải đường dẫn hệ thống cố định.
    #[test]
    fn default_root_is_current_directory() {
        assert_eq!(
            installation_root(Path::new(".")).unwrap(),
            fs::canonicalize(std::env::current_dir().unwrap()).unwrap()
        );
    }
}

#[cfg(test)]
mod cli_tests {
    use super::*;
    use clap::Parser;
    #[derive(Parser)]
    struct Cli {
        #[command(flatten)]
        args: BootstrapArgs,
    }
    /// No root argument means cwd; shared-group approval is explicit and persisted.
    /// Không truyền root nghĩa là cwd; group dùng chung phải chấp thuận rõ và lưu lại.
    #[test]
    fn cwd_default_and_group_policy_roundtrip() {
        let cli = Cli::try_parse_from(["bootstrap", "--allow-shared-group"]).unwrap();
        assert_eq!(cli.args.install_root, PathBuf::from("."));
        assert!(cli.args.allow_shared_group);
        let config = Deployment {
            install_root: PathBuf::from("/home/data/sites/rustapps/shopbackend"),
            public_key: "test".into(),
            accepted_shared_group: Some(1000),
        };
        let encoded = toml::to_string(&config).unwrap();
        let decoded: Deployment = toml::from_str(&encoded).unwrap();
        assert_eq!(decoded.accepted_shared_group, Some(1000));
        let legacy: Deployment =
            toml::from_str("install_root='/home/data/webshop'\npublic_key='test'").unwrap();
        assert_eq!(legacy.accepted_shared_group, None);
    }
}
