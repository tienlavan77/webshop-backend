//! Signed first-release installer, owner-scoped deployment files and read-only verification.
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
    /// Download a signed installer helper to resume this site without switching current.
    #[arg(long, requires = "resume")]
    pub site: Option<String>,
    /// Explicit MariaDB socket for site recovery; normally discovered automatically.
    #[arg(long, requires = "site")]
    pub socket: Option<PathBuf>,
    /// Verify/install a locally packaged signed release before publishing it to GitHub.
    #[arg(long)]
    pub bundle: Option<PathBuf>,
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

/// Read one bounded regular bundle asset without relaxing signature or archive verification.
fn bundle_asset(directory: &Path, name: &str, limit: u64) -> Result<Vec<u8>, AppError> {
    if Path::new(name).file_name().and_then(|n| n.to_str()) != Some(name) {
        return Err(invalid("Invalid local bundle asset name"));
    }
    let path = directory.join(name);
    let metadata = fs::symlink_metadata(&path)?;
    if !metadata.is_file() || metadata.len() > limit {
        return Err(invalid("Local bundle asset must be a bounded regular file"));
    }
    runtime::read_bounded(&path, limit)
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

/// Normalize only known public deployment entries; never traverse sites, secrets or parents.
fn deployment_ownership(root: &Path, release: &Path) -> Result<(), AppError> {
    use std::os::unix::fs::{MetadataExt, PermissionsExt, chown, lchown};
    let owner = fs::symlink_metadata(root)?;
    let mut entries = vec![(root.to_owned(), 0o755)];
    for name in ["releases", "shared", "sites"] {
        entries.push((root.join(name), 0o755));
    }
    entries.push((root.join("backups"), 0o700));
    entries.push((release.to_owned(), 0o755));
    entries.push((release.join("bin"), 0o755));
    for (name, mode) in [
        ("bin/webshop", 0o755),
        ("bin/webshop-server", 0o755),
        ("release-manifest.json", 0o644),
        ("release-manifest.json.minisig", 0o644),
    ] {
        entries.push((release.join(name), mode));
    }
    for name in ["bootstrap.toml", "update.toml", ".operation.lock"] {
        entries.push((root.join(name), 0o644));
    }
    // Validate the complete list before changing any ownership or permissions.
    for (path, _) in &entries {
        let metadata = fs::symlink_metadata(path)?;
        if !(metadata.is_file() || metadata.is_dir()) {
            return Err(invalid(format!(
                "Deployment entry must not be a symlink: {}",
                path.display()
            )));
        }
    }
    for (path, mode) in entries {
        chown(&path, Some(owner.uid()), Some(owner.gid()))?;
        fs::set_permissions(&path, fs::Permissions::from_mode(mode))?;
    }
    for name in ["current", "webshop"] {
        let path = root.join(name);
        if !fs::symlink_metadata(&path)?.file_type().is_symlink() {
            return Err(invalid("Deployment pointer must be a symlink"));
        }
        lchown(path, Some(owner.uid()), Some(owner.gid()))?;
    }
    Ok(())
}

/// Compare parsed local policies before mutation; resume may add explicit group approval.
fn validate_existing_policy(
    path: &Path,
    deploy: &Deployment,
    resume: bool,
) -> Result<(), AppError> {
    let metadata = match fs::symlink_metadata(path) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(error) => return Err(error.into()),
    };
    if !metadata.is_file() {
        return Err(invalid("Local deployment policy must be a regular file"));
    }
    runtime::trusted_path(path)?;
    let existing: Deployment = toml::from_str(
        std::str::from_utf8(&runtime::read_bounded(path, 65536)?)
            .map_err(|_| invalid("Invalid local deployment policy encoding"))?,
    )
    .map_err(|_| {
        invalid(format!(
            "Unsupported local policy {}; preserve it and inspect before resume",
            path.display()
        ))
    })?;
    if existing.install_root != deploy.install_root || existing.public_key != deploy.public_key {
        return Err(invalid(format!(
            "Local policy {} records a different install root or signing key; chown cannot repair this mismatch",
            path.display()
        )));
    }
    if existing.accepted_shared_group != deploy.accepted_shared_group
        && !(resume && existing.accepted_shared_group.is_none())
    {
        return Err(invalid(
            "Changing saved group trust requires --resume and explicit approval; existing group approval is never replaced",
        ));
    }
    Ok(())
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
    let deploy = Deployment {
        install_root: args.install_root.clone(),
        public_key: args.public_key.clone(),
        accepted_shared_group,
    };
    if let Some(site) = &args.site {
        deployment::validate_identifier(site, 24, true)?;
        let existing = Deployment::load(&args.install_root.join("bootstrap.toml"))?;
        if existing.install_root != deploy.install_root || existing.public_key != deploy.public_key
        {
            return Err(invalid(
                "Site resume must use the existing installation root and signing key",
            ));
        }
    }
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
            if args.site.is_none() && sites.exists() && fs::read_dir(sites)?.next().is_some() {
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
        for path in [
            args.install_root.join("bootstrap.toml"),
            update_path.clone(),
        ] {
            validate_existing_policy(&path, &deploy, args.resume)?;
        }
    }
    let client = runtime::client()?;
    let name = format!("release-manifest-{}.json", model::target()?);
    let (metadata, signature, release) = if let Some(bundle) = &args.bundle {
        (
            bundle_asset(bundle, &name, 1024 * 1024)?,
            bundle_asset(bundle, &format!("{name}.minisig"), 16384)?,
            None,
        )
    } else {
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
        let release: Release = serde_json::from_slice(&bytes)
            .map_err(|_| invalid("Invalid GitHub release response"))?;
        if release.draft || release.prerelease {
            return Err(invalid("Draft or prerelease is not allowed"));
        }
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
        (metadata, signature, Some(release))
    };
    let config = Config {
        install_root: args.install_root.clone(),
        public_key: args.public_key.clone(),
        env_file: PathBuf::new(),
        services: vec![],
        readiness_url: String::new(),
    };
    let manifest = runtime::verified_manifest(&config, &metadata, &signature)?;
    if release
        .as_ref()
        .is_some_and(|release| release.tag_name != format!("v{}", manifest.version))
        || args
            .version
            .as_ref()
            .is_some_and(|v| *v != manifest.version)
    {
        return Err(invalid("Signed version does not match selected tag"));
    }
    runtime::verify_glibc(&manifest).await?;
    let _lock = if args.check || args.site.is_some() {
        None
    } else {
        use std::os::unix::fs::{MetadataExt, chown};
        let inherited_owner = if !args.install_root.exists() {
            Some(fs::metadata(
                args.install_root
                    .parent()
                    .ok_or_else(|| invalid("Missing install parent"))?,
            )?)
        } else {
            None
        };
        deployment::directory(&args.install_root, 0o755)?;
        if let Some(owner) = inherited_owner {
            chown(&args.install_root, Some(owner.uid()), Some(owner.gid()))?;
        }
        Some(deployment::lock(&args.install_root)?)
    };
    let temp = if args.check {
        tempfile::tempdir()?
    } else {
        tempfile::tempdir_in(&args.install_root)?
    };
    let archive_path = temp.path().join("release.tar.gz");
    let mut file = File::create(&archive_path)?;
    if let Some(bundle) = &args.bundle {
        let path = bundle.join(&manifest.artifact.name);
        let metadata = fs::symlink_metadata(&path)?;
        if !metadata.is_file() || metadata.len() != manifest.artifact.size {
            return Err(invalid(
                "Local bundle archive must be a regular file of the signed size",
            ));
        }
        use std::io::Read;
        std::io::copy(
            &mut File::open(path)?.take(manifest.artifact.size + 1),
            &mut file,
        )?;
    } else {
        runtime::download(
            &client,
            asset(
                release
                    .as_ref()
                    .ok_or_else(|| invalid("Missing release metadata"))?,
                &manifest.artifact.name,
            )?,
            manifest.artifact.size,
            &mut file,
        )
        .await?;
    }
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
    if let Some(site) = &args.site {
        deployment::write(&payload.join("release-manifest.json"), &metadata, 0o644)?;
        deployment::write(
            &payload.join("release-manifest.json.minisig"),
            &signature,
            0o644,
        )?;
        let mut helper = tokio::process::Command::new(payload.join("bin/webshop"));
        helper
            .arg("install")
            .arg("--site")
            .arg(site)
            .arg("--resume")
            .arg("--install-root")
            .arg(&args.install_root);
        if let Some(socket) = &args.socket {
            helper.arg("--socket").arg(socket);
        }
        let status = helper.status().await?;
        if !status.success() {
            return Err(invalid(
                "Site resume helper failed; see the specific error above. Existing release and site data were preserved.",
            ));
        }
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
    let encoded = toml::to_string_pretty(&deploy)
        .map_err(|_| invalid("Cannot encode bootstrap configuration"))?;
    let config_path = args.install_root.join("bootstrap.toml");
    validate_existing_policy(&config_path, &deploy, args.resume)?;
    deployment::write(&config_path, encoded.as_bytes(), 0o644)?;
    validate_existing_policy(&update_path, &deploy, args.resume)?;
    deployment::write(&update_path, encoded.as_bytes(), 0o644)?;
    runtime::switch(&config, "current", &destination)?;
    if fs::symlink_metadata(&cli_link).is_err() {
        std::os::unix::fs::symlink("current/bin/webshop", &cli_link)?;
        File::open(&args.install_root)?.sync_all()?;
    }
    deployment_ownership(&args.install_root, &destination)?;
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

    /// Local staging cannot read a symlink, traversal name or oversized manifest as trusted metadata.
    #[test]
    fn offline_bundle_assets_keep_file_boundaries() {
        let directory = tempfile::tempdir().unwrap();
        fs::write(directory.path().join("manifest.json"), b"signed").unwrap();
        assert_eq!(
            bundle_asset(directory.path(), "manifest.json", 6).unwrap(),
            b"signed"
        );
        assert!(bundle_asset(directory.path(), "manifest.json", 5).is_err());
        assert!(bundle_asset(directory.path(), "../manifest.json", 100).is_err());
        std::os::unix::fs::symlink("manifest.json", directory.path().join("link.json")).unwrap();
        assert!(bundle_asset(directory.path(), "link.json", 100).is_err());
    }

    /// Public-file normalization preserves secrets and rejects linked payload entries.
    #[test]
    fn ownership_is_scoped_and_does_not_follow_symlinks() {
        use std::os::unix::fs::{MetadataExt, PermissionsExt, symlink};
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        let release = root.join("releases/v1.1.5");
        fs::create_dir_all(release.join("bin")).unwrap();
        fs::create_dir_all(root.join("sites/shop-a")).unwrap();
        fs::create_dir(root.join("shared")).unwrap();
        fs::create_dir(root.join("backups")).unwrap();
        let secret = root.join("sites/shop-a/webshop.env");
        fs::write(&secret, b"secret").unwrap();
        fs::set_permissions(&secret, fs::Permissions::from_mode(0o600)).unwrap();
        for path in [
            root.join("bootstrap.toml"),
            root.join("update.toml"),
            root.join(".operation.lock"),
            release.join("bin/webshop"),
            release.join("bin/webshop-server"),
            release.join("release-manifest.json"),
            release.join("release-manifest.json.minisig"),
        ] {
            fs::write(path, b"fixture").unwrap();
        }
        symlink("releases/v1.1.5", root.join("current")).unwrap();
        symlink("current/bin/webshop", root.join("webshop")).unwrap();
        deployment_ownership(root, &release).unwrap();
        assert_eq!(
            fs::metadata(root.join("update.toml")).unwrap().uid(),
            fs::metadata(root).unwrap().uid()
        );
        assert_eq!(
            fs::metadata(root.join("update.toml")).unwrap().mode() & 0o777,
            0o644
        );
        assert_eq!(
            fs::metadata(release.join("bin/webshop")).unwrap().mode() & 0o777,
            0o755
        );
        assert_eq!(fs::metadata(&secret).unwrap().mode() & 0o777, 0o600);
        fs::remove_file(release.join("bin/webshop")).unwrap();
        symlink(&secret, release.join("bin/webshop")).unwrap();
        assert!(deployment_ownership(root, &release).is_err());
        assert_eq!(fs::read(&secret).unwrap(), b"secret");
        assert_eq!(fs::metadata(secret).unwrap().mode() & 0o777, 0o600);
    }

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
    /// Site repair is explicit, requires resume and accepts an optional socket override.
    #[test]
    fn site_resume_requires_resume_mode() {
        assert!(Cli::try_parse_from(["bootstrap", "--site", "print"]).is_err());
        let parsed = Cli::try_parse_from([
            "bootstrap",
            "--resume",
            "--site",
            "print",
            "--socket",
            "/run/mariadbd/mysqld.sock",
        ])
        .unwrap();
        assert_eq!(parsed.args.site.as_deref(), Some("print"));
        assert_eq!(
            parsed.args.socket.as_deref(),
            Some(Path::new("/run/mariadbd/mysqld.sock"))
        );
    }

    /// An unpublished local bundle uses the ordinary check path without changing the pinned key.
    #[test]
    fn local_bundle_check_parses_without_trust_override() {
        let parsed =
            Cli::try_parse_from(["bootstrap", "--bundle", "/tmp/staging", "--check"]).unwrap();
        assert_eq!(
            parsed.args.bundle.as_deref(),
            Some(Path::new("/tmp/staging"))
        );
        assert_eq!(parsed.args.public_key, model::RELEASE_PUBLIC_KEY);
        assert!(parsed.args.check);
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
