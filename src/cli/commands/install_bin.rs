//! Register the production CLI through current or install a development CLI for one user.
//! Đăng ký CLI production qua current hoặc cài CLI development cho người dùng.

use super::{
    deployment,
    update::{
        model::{Config, invalid},
        runtime,
    },
};
use crate::shared::error::AppError;
use std::path::{Path, PathBuf};
use std::{env, fs, io};

use uuid::Uuid;

/// Install the running executable in the current user's bin directory.
/// Cài binary đang chạy vào thư mục bin của người dùng hiện tại.
fn install_user(force: bool) -> io::Result<()> {
    let home = env::var_os("HOME")
        .filter(|value| !value.is_empty())
        .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "HOME is not set"))?;
    let directory = std::path::PathBuf::from(home).join(".local/bin");
    let source = env::current_exe()?.canonicalize()?;
    fs::create_dir_all(&directory)?;
    let directory = directory.canonicalize()?;
    let destination = directory.join("webshop");

    if source != destination {
        let temporary = directory.join(format!(".webshop-{}.tmp", Uuid::new_v4()));
        let mut staged = fs::File::create_new(&temporary)?;
        let result = (|| {
            let mut executable = fs::File::open(&source)?;
            io::copy(&mut executable, &mut staged)?;
            staged.set_permissions(executable.metadata()?.permissions())?;
            staged.sync_all()?;
            drop(staged);
            if force {
                fs::rename(&temporary, &destination)
            } else {
                fs::hard_link(&temporary, &destination).map_err(|error| {
                    if error.kind() == io::ErrorKind::AlreadyExists {
                        io::Error::new(
                            error.kind(),
                            format!(
                                "{} already exists; use --force to replace it",
                                destination.display()
                            ),
                        )
                    } else {
                        error
                    }
                })
            }
        })();
        let cleanup = fs::remove_file(&temporary);
        result?;
        match cleanup {
            Ok(()) => {}
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => return Err(error),
        }
    }

    println!("Installed: {}", destination.display());
    // Store the repository environment file in the user's Webshop config
    // directory so the installed CLI works from any project directory.
    if let Some(source_env) = source
        .ancestors()
        .map(|path| path.join(".env"))
        .find(|path| path.is_file())
    {
        let config_dir = directory.join("../../.config/webshop");
        let config_dir = config_dir.canonicalize().unwrap_or(config_dir);
        fs::create_dir_all(&config_dir)?;
        fs::copy(&source_env, config_dir.join(".env"))?;
        println!("Configuration: {}", config_dir.join(".env").display());
    }
    if !env::var_os("PATH").is_some_and(|path| {
        env::split_paths(&path).any(|entry| {
            entry == directory
                || entry
                    .canonicalize()
                    .as_ref()
                    .is_ok_and(|path| path == &directory)
        })
    }) {
        eprintln!("Add ~/.local/bin to PATH: export PATH=\"$HOME/.local/bin:$PATH\"");
    }
    Ok(())
}

/// Register a verified production release or retain the existing per-user development install.
/// Đăng ký release production đã xác minh hoặc cài bản development cho user.
pub fn execute(force: bool, system: bool, install_root: Option<PathBuf>) -> Result<(), AppError> {
    if !system {
        return Ok(install_user(force)?);
    }
    deployment::require_root()?;
    let root = match install_root {
        Some(root) => fs::canonicalize(root)?,
        None => release_install_root(&env::current_exe()?.canonicalize()?).ok_or_else(|| {
            invalid("Cannot locate production installation; use --system --install-root PATH")
        })?,
    };
    let deploy = deployment::Deployment::load(&root.join("bootstrap.toml"))?;
    if deploy.install_root != root {
        return Err(invalid("Bootstrap root mismatch"));
    }
    runtime::load_group_policy(&root.join("bootstrap.toml"), deploy.accepted_shared_group)?;
    let _lock = deployment::lock(&root)?;
    runtime::check_journal(&Config {
        install_root: root.clone(),
        env_file: PathBuf::new(),
        public_key: deploy.public_key.clone(),
        services: vec![],
        readiness_url: String::new(),
    })?;
    let config = Config {
        install_root: root.clone(),
        env_file: PathBuf::new(),
        public_key: deploy.public_key,
        services: vec![],
        readiness_url: String::new(),
    };
    let current = runtime::release_link(&config, "current")?;
    runtime::installed(&config, &current)?;
    sync_system_alias(&root)?;
    println!(
        "Registered /usr/local/bin/webshop -> {}",
        root.join("current/bin/webshop").display()
    );
    Ok(())
}

/// Infer a deployment only from the releases/VERSION/bin/webshop layout.
/// Chỉ nhận diện bản cài từ cấu trúc releases/VERSION/bin/webshop.
pub(crate) fn release_install_root(executable: &Path) -> Option<PathBuf> {
    let bin = executable.parent()?;
    let release = bin.parent()?;
    let releases = release.parent()?;
    if executable.file_name()? != "webshop"
        || bin.file_name()? != "bin"
        || releases.file_name()? != "releases"
    {
        return None;
    }
    Some(releases.parent()?.to_path_buf())
}

/// Validate the deployment and system directory before registering its stable command.
/// Kiểm tra bản cài và thư mục hệ thống trước khi đăng ký lệnh ổn định.
pub(crate) fn sync_system_alias(root: &Path) -> Result<(), AppError> {
    runtime::trusted_path(&root.join("current/bin/webshop"))?;
    runtime::trusted_path(Path::new("/usr/local/bin"))?;
    register_alias(root, Path::new("/usr/local/bin/webshop"))
}

/// Atomically register current/bin/webshop; preserve files and aliases from other installations.
/// Đăng ký current/bin/webshop nguyên tử; giữ file và alias của bản cài khác.
fn register_alias(root: &Path, alias: &Path) -> Result<(), AppError> {
    #[cfg(unix)]
    {
        let root = fs::canonicalize(root)?;
        let target = root.join("current/bin/webshop");
        let executable = fs::canonicalize(&target)?;
        if !executable.is_file()
            || release_install_root(&executable).as_deref() != Some(root.as_path())
        {
            return Err(invalid(
                "CLI target escapes the installation release layout",
            ));
        }
        match fs::symlink_metadata(alias) {
            Ok(metadata) => {
                if !metadata.file_type().is_symlink() {
                    return Err(invalid(
                        "Existing webshop command is not a symlink; preserved",
                    ));
                }
                let existing = fs::canonicalize(alias)
                    .map_err(|_| invalid("Existing webshop alias is broken; preserved"))?;
                if release_install_root(&existing).as_deref() != Some(root.as_path()) {
                    return Err(invalid(
                        "Existing webshop command belongs to another installation; preserved",
                    ));
                }
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => return Err(error.into()),
        }
        let parent = alias
            .parent()
            .ok_or_else(|| invalid("Missing alias directory"))?;
        let temporary = parent.join(format!(".webshop-{}", Uuid::new_v4()));
        std::os::unix::fs::symlink(&target, &temporary)?;
        if let Err(error) = fs::rename(&temporary, alias) {
            let _ = fs::remove_file(temporary);
            return Err(error.into());
        }
        fs::File::open(parent)?.sync_all()?;
        Ok(())
    }
    #[cfg(not(unix))]
    {
        let _ = (root, alias);
        Err(invalid("Unix required"))
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    /// Exercise atomic registration, idempotency, update/rollback and collision protection.
    /// Kiểm tra đăng ký nguyên tử, lặp an toàn, update/rollback và giữ bản cài khác.
    #[test]
    fn alias_follows_current_and_preserves_foreign_files() {
        use std::os::unix::fs::symlink;
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("install");
        for version in ["v1", "v2"] {
            let bin = root.join("releases").join(version).join("bin");
            fs::create_dir_all(&bin).unwrap();
            fs::write(bin.join("webshop"), version).unwrap();
        }
        let current = root.join("current");
        symlink("releases/v1", &current).unwrap();
        let alias = temp.path().join("webshop");
        register_alias(&root, &alias).unwrap();
        register_alias(&root, &alias).unwrap();
        assert_eq!(
            fs::read_link(&alias).unwrap(),
            root.join("current/bin/webshop")
        );
        for version in ["v2", "v1"] {
            fs::remove_file(&current).unwrap();
            symlink(format!("releases/{version}"), &current).unwrap();
            register_alias(&root, &alias).unwrap();
            assert_eq!(fs::read_to_string(&alias).unwrap(), version);
        }
        // Migrate an older version-specific alias from this installation.
        fs::remove_file(&alias).unwrap();
        symlink(root.join("releases/v1/bin/webshop"), &alias).unwrap();
        register_alias(&root, &alias).unwrap();
        assert_eq!(
            fs::read_link(&alias).unwrap(),
            root.join("current/bin/webshop")
        );
        fs::remove_file(&alias).unwrap();
        fs::write(&alias, "unrelated executable").unwrap();
        assert!(register_alias(&root, &alias).is_err());
        assert_eq!(fs::read_to_string(&alias).unwrap(), "unrelated executable");
        fs::remove_file(&alias).unwrap();
        symlink(temp.path().join("missing"), &alias).unwrap();
        assert!(register_alias(&root, &alias).is_err());
        assert_eq!(fs::read_link(&alias).unwrap(), temp.path().join("missing"));
        fs::remove_file(&alias).unwrap();
        let other = temp.path().join("other/releases/v1/bin");
        fs::create_dir_all(&other).unwrap();
        fs::write(other.join("webshop"), "foreign").unwrap();
        symlink(other.join("webshop"), &alias).unwrap();
        assert!(register_alias(&root, &alias).is_err());
        assert_eq!(fs::read_to_string(&alias).unwrap(), "foreign");
    }
}
