//! Trusted deployment registry, owner-inheriting files and local service operations.
//! Registry triển khai đáng tin cậy, ghi file an toàn và thao tác service local.

use super::update::{
    model::{Config, invalid},
    runtime,
};
use crate::{infrastructure::database::profile::SiteProfile, shared::error::AppError};
use fs2::FileExt;
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    fs::{self, File, OpenOptions},
    io::{self, Write},
    path::{Path, PathBuf},
    time::Duration,
};

/// Installation-wide trust and release root. / Root và khóa tin cậy toàn bản cài.
#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Deployment {
    pub install_root: PathBuf,
    pub public_key: String,
    /// Group explicitly trusted by the operator. / Group được operator chấp nhận rõ ràng.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub accepted_shared_group: Option<u32>,
}

/// Non-secret registry record; secrets remain in the site's env file.
/// Registry không bí mật; secrets nằm trong env riêng của site.
#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Site {
    pub slug: String,
    pub profile: SiteProfile,
    pub port: u16,
    pub database: String,
    pub db_user: String,
    pub name: String,
    pub url: String,
    pub first_name: String,
    pub last_name: String,
    pub admin_username: String,
    pub admin_email: String,
    pub phase: String,
    pub install_id: String,
}

impl Deployment {
    /// Validate and read bootstrap configuration owned by root or the invoking operator.
    /// Kiểm tra và đọc cấu hình bootstrap thuộc root hoặc user vận hành.
    pub fn load(path: &Path) -> Result<Self, AppError> {
        let result: Self = toml::from_str(
            std::str::from_utf8(&runtime::read_bounded(path, 65536)?)
                .map_err(|_| invalid("Invalid deployment encoding"))?,
        )
        .map_err(|_| invalid("Invalid deployment configuration"))?;
        runtime::load_group_policy(path, result.accepted_shared_group)?;
        validate_root(&result.install_root)?;
        runtime::trusted_path(&result.install_root)?;
        minisign_verify::PublicKey::from_base64(&result.public_key)
            .map_err(|_| invalid("Invalid pinned public key"))?;
        Ok(result)
    }
    /// Derive a fixed site directory from a validated slug. / Tạo đường dẫn site từ slug hợp lệ.
    pub fn site_dir(&self, slug: &str) -> Result<PathBuf, AppError> {
        validate_identifier(slug, 24, true)?;
        Ok(self.install_root.join("sites").join(slug))
    }
    /// Convert one registry entry to an operational update policy.
    /// Chuyển registry thành cấu hình update vận hành.
    pub fn policy(&self, site: &Site) -> Result<Config, AppError> {
        Ok(Config {
            install_root: self.install_root.clone(),
            public_key: self.public_key.clone(),
            env_file: self.site_dir(&site.slug)?.join("webshop.env"),
            services: vec![format!("webshop-{}.service", site.slug)],
            readiness_url: format!("http://127.0.0.1:{}/api/health/ready", site.port),
        })
    }
    /// Load every registered site; malformed/incomplete records block fleet updates.
    /// Đọc mọi site; record lỗi hoặc chưa hoàn tất chặn update chung.
    pub fn sites(&self) -> Result<Vec<Site>, AppError> {
        let mut sites = Vec::new();
        for entry in fs::read_dir(self.install_root.join("sites"))? {
            let entry = entry?;
            if !entry.file_type()?.is_dir() {
                return Err(invalid("Unexpected entry in site registry"));
            }
            let slug = entry
                .file_name()
                .into_string()
                .map_err(|_| invalid("Invalid site directory"))?;
            validate_identifier(&slug, 24, true)?;
            let path = entry.path().join("site.toml");
            runtime::trusted_path(&path)?;
            let site: Site = toml::from_str(
                std::str::from_utf8(&runtime::read_bounded(&path, 65536)?)
                    .map_err(|_| invalid("Invalid site record encoding"))?,
            )
            .map_err(|_| invalid("Invalid site registry record"))?;
            if site.slug != slug || site.port == 0 || site.phase != "complete" {
                return Err(invalid(format!(
                    "Site {slug} is incomplete; finish install before updating"
                )));
            }
            sites.push(site);
        }
        sites.sort_by(|a, b| a.slug.cmp(&b.slug));
        let mut ports = std::collections::BTreeSet::new();
        let mut dbs = std::collections::BTreeSet::new();
        for site in &sites {
            if !ports.insert(site.port) || !dbs.insert(site.database.clone()) {
                return Err(invalid("Duplicate site port/database"));
            }
        }
        Ok(sites)
    }
}

/// Require local Linux root without trusting environment variables.
/// Bắt buộc Linux root, không tin biến môi trường.
pub fn require_root() -> Result<(), AppError> {
    #[cfg(target_os = "linux")]
    {
        use std::os::unix::fs::MetadataExt;
        if fs::metadata("/proc/self")?.uid() == 0 {
            return Ok(());
        }
    }
    Err(invalid("Run this operation as root (sudo) on Linux"))
}

/// Constrain identifiers used in SQL, paths, users and systemd units.
/// Giới hạn identifier dùng cho SQL, đường dẫn, user và systemd.
pub fn validate_identifier(value: &str, max: usize, hyphen: bool) -> Result<(), AppError> {
    if value.is_empty()
        || value.len() > max
        || !value.as_bytes()[0].is_ascii_lowercase()
        || !value.bytes().all(|b| {
            b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_' || (hyphen && b == b'-')
        })
    {
        return Err(invalid(format!(
            "Identifier must start with a-z, use lowercase letters/digits/underscore{}, max {max} bytes",
            if hyphen { "/hyphen" } else { "" }
        )));
    }
    Ok(())
}

/// Accept simple absolute deployment paths safe for systemd interpolation.
/// Nhận đường dẫn tuyệt đối đơn giản, an toàn cho nội suy systemd.
pub fn validate_root(path: &Path) -> Result<(), AppError> {
    let raw = path
        .to_str()
        .ok_or_else(|| invalid("Installation path must be UTF-8"))?;
    if !path.is_absolute()
        || path == Path::new("/")
        || raw.contains("//")
        || raw
            .bytes()
            .any(|b| !b.is_ascii_alphanumeric() && !b"/-_.".contains(&b))
        || path.components().any(|p| {
            matches!(
                p,
                std::path::Component::ParentDir | std::path::Component::CurDir
            )
        })
    {
        return Err(invalid(
            "Use an absolute installation path without whitespace, traversal or shell/systemd special characters",
        ));
    }
    Ok(())
}

/// Create a deployment directory without changing an existing owner or mode.
/// Tạo thư mục triển khai, giữ nguyên owner/quyền thư mục đã có.
pub fn directory(path: &Path, mode: u32) -> Result<(), AppError> {
    use std::os::unix::fs::PermissionsExt;
    if fs::symlink_metadata(path).is_ok() {
        if !fs::symlink_metadata(path)?.is_dir() {
            return Err(invalid("Expected directory, symlinks are not accepted"));
        }
        runtime::trusted_path(path)?;
        return Ok(());
    } else {
        let parent = path.parent().ok_or_else(|| invalid("Missing parent"))?;
        runtime::trusted_path(parent)?;
        fs::create_dir(path)?;
        inherit_owner(path, parent)?;
    }
    fs::set_permissions(path, fs::Permissions::from_mode(mode))?;
    Ok(())
}

/// Assign a newly created entry to its containing directory's owner and group.
/// System directories retain root ownership; deployment directories retain their operator.
pub(crate) fn inherit_owner(path: &Path, parent: &Path) -> Result<(), AppError> {
    use std::os::unix::fs::{MetadataExt, lchown};
    let owner = fs::metadata(parent)?;
    lchown(path, Some(owner.uid()), Some(owner.gid()))?;
    Ok(())
}

/// Write secrets/config atomically with the required mode before exposing the file.
/// Ghi secrets/config nguyên tử, đặt quyền trước khi công bố file.
pub fn write(path: &Path, bytes: &[u8], mode: u32) -> Result<(), AppError> {
    use std::os::unix::fs::PermissionsExt;
    let parent = path.parent().ok_or_else(|| invalid("Missing parent"))?;
    runtime::trusted_path(parent)?;
    let mut temp = tempfile::NamedTempFile::new_in(parent)?;
    inherit_owner(temp.path(), parent)?;
    if let Ok(existing) = fs::symlink_metadata(path) {
        use std::os::unix::fs::{MetadataExt, chown};
        if !existing.is_file() {
            return Err(invalid("Refusing to replace a non-regular deployment file"));
        }
        chown(temp.path(), Some(existing.uid()), Some(existing.gid()))?;
    }
    temp.as_file()
        .set_permissions(fs::Permissions::from_mode(mode))?;
    temp.write_all(bytes)?;
    temp.as_file().sync_all()?;
    temp.persist(path).map_err(|e| AppError::from(e.error))?;
    File::open(parent)?.sync_all()?;
    Ok(())
}

/// Hold the global operation lock throughout install or bootstrap mutations.
/// Giữ khóa thao tác chung trong toàn bộ thay đổi install/bootstrap.
pub fn lock(root: &Path) -> Result<File, AppError> {
    let path = root.join(".operation.lock");
    if fs::symlink_metadata(&path).is_ok_and(|m| !m.is_file()) {
        return Err(invalid("Unsafe operation lock"));
    }
    let file = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(&path)?;
    inherit_owner(&path, root)?;
    file.try_lock_exclusive()
        .map_err(|_| invalid("Another install/update operation is running"))?;
    Ok(file)
}

/// Prompt one non-secret field with a default. / Hỏi một trường không bí mật với mặc định.
pub fn prompt(label: &str, default: &str) -> Result<String, AppError> {
    use std::io::IsTerminal;
    if !io::stdin().is_terminal() {
        return Err(invalid("Interactive install requires a terminal"));
    }
    print!("{label} [{}]: ", default);
    io::stdout().flush()?;
    let mut line = String::new();
    if io::stdin().read_line(&mut line)? == 0 {
        return Err(invalid("Input closed"));
    }
    let value = line.trim();
    Ok(if value.is_empty() {
        default.to_string()
    } else {
        value.to_string()
    })
}

/// Confirm a password without leaking it into argv or logs.
/// Xác nhận password, không đưa vào argv hoặc log.
pub fn password(label: &str) -> Result<String, AppError> {
    let first = rpassword::prompt_password(format!("{label}: "))?;
    let second = rpassword::prompt_password("Confirm password: ")?;
    if first != second
        || first.len() < 12
        || first.len() > 255
        || first.chars().any(|c| c.is_control())
    {
        return Err(invalid(
            "Passwords must match, contain 12..255 bytes and no control characters",
        ));
    }
    Ok(first)
}

/// Generate a random hexadecimal JWT secret. / Sinh JWT secret hex ngẫu nhiên.
pub fn secret() -> String {
    use rand::RngCore;
    let mut data = [0u8; 48];
    rand::rngs::OsRng.fill_bytes(&mut data);
    data.iter().map(|v| format!("{v:02x}")).collect()
}

/// Encode dotenv using JSON double-quoted escaping plus literal dollar signs.
/// Encode dotenv với escape nháy kép và ký tự dollar nguyên văn.
pub fn encode_env(values: &BTreeMap<String, String>) -> Result<String, AppError> {
    let mut text =
        String::from("# Generated Webshop site configuration. Do not source as shell.\n");
    for (key, value) in values {
        if !key
            .bytes()
            .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == b'_')
        {
            return Err(invalid("Invalid environment key"));
        }
        // dotenvy treats `$` as interpolation syntax; escape it in generated dotenv.
        // dotenvy coi `$` là cú pháp nội suy; escape khi sinh dotenv.
        let quoted = serde_json::to_string(value)
            .map_err(|_| invalid("Cannot encode environment"))?
            .replace('$', "\\$");
        text.push_str(&format!("{key}={quoted}\n"));
    }
    Ok(text)
}

/// Load dotenv values without exporting them into the process environment.
/// Đọc dotenv độc lập, không export vào environment tiến trình.
pub fn read_env(path: &Path) -> Result<BTreeMap<String, String>, AppError> {
    let mut result = BTreeMap::new();
    for item in
        dotenvy::from_path_iter(path).map_err(|_| invalid("Cannot read site environment"))?
    {
        let (k, v) = item.map_err(|_| invalid("Invalid site environment syntax"))?;
        if result.insert(k, v).is_some() {
            return Err(invalid("Duplicate site environment key"));
        }
    }
    Ok(result)
}

/// Run a fixed executable without a shell, with bounded duration and redacted errors.
/// Chạy executable cố định không qua shell, timeout và lỗi che thông tin.
pub async fn command(program: &str, args: &[&str]) -> Result<(), AppError> {
    let output = tokio::time::timeout(
        Duration::from_secs(90),
        tokio::process::Command::new(program)
            .args(args)
            .env_clear()
            .env("PATH", "/usr/sbin:/usr/bin:/sbin:/bin")
            .kill_on_drop(true)
            .output(),
    )
    .await
    .map_err(|_| invalid("System setup command timed out"))??;
    if !output.status.success() {
        return Err(invalid(format!(
            "System setup command failed: {program}; inspect system logs"
        )));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Preserve database URL characters through dotenv serialization and parsing.
    /// Giữ nguyên ký tự URL database qua encode và parse dotenv.
    #[test]
    fn dotenv_round_trip_preserves_special_passwords() {
        let mut values = BTreeMap::new();
        values.insert(
            "DATABASE_URL".into(),
            "mysql://user:p%24@ss%40word@127.0.0.1:3306/db".into(),
        );
        values.insert("AUTH_JWT_SECRET".into(), "a$b:c#d\"e\\f".into());
        let encoded = encode_env(&values).unwrap();
        let parsed: BTreeMap<_, _> = dotenvy::from_read_iter(encoded.as_bytes())
            .map(|item| item.unwrap())
            .collect();
        assert_eq!(parsed, values);
    }

    /// Reject shell-like and traversal paths before creating deployment files.
    /// Chặn đường dẫn shell/traversal trước khi tạo file triển khai.
    #[test]
    fn deployment_path_policy_is_strict() {
        assert!(validate_root(Path::new("/home/data/webshop")).is_ok());
        assert!(validate_root(Path::new("relative/path")).is_err());
        assert!(validate_root(Path::new("/home/data/web shop")).is_err());
        assert!(validate_root(Path::new("/home/data/../webshop")).is_err());
    }
}

/// Persist a non-secret installation checkpoint. / Lưu checkpoint cài đặt không bí mật.
pub fn checkpoint(directory: &Path, site: &Site) -> Result<(), AppError> {
    write(
        &directory.join("site.toml"),
        toml::to_string_pretty(site)
            .map_err(|_| invalid("Cannot encode site record"))?
            .as_bytes(),
        0o600,
    )
}

/// Build a systemd unit loading dotenv only inside Rust. / Tạo unit systemd chỉ đọc dotenv bên trong Rust.
pub fn service_unit(root: &Path, site: &Site) -> Result<String, AppError> {
    validate_root(root)?;
    validate_identifier(&site.slug, 24, true)?;
    let directory = root.join("sites").join(&site.slug);
    Ok(format!(
        "[Unit]\nDescription=Webshop site {slug}\nAfter=network-online.target mariadb.service\nWants=network-online.target\nRequiresMountsFor={root}\n\n[Service]\nType=simple\nUser=webshop-{slug}\nGroup=webshop-{slug}\nEnvironment=WEBSHOP_ENV_FILE={directory}/webshop.env\nExecStart={root}/current/bin/webshop-server\nWorkingDirectory={directory}\nRestart=on-failure\nRestartSec=5\nTimeoutStopSec=45\nNoNewPrivileges=true\nPrivateTmp=true\nProtectSystem=strict\nReadWritePaths={directory}/uploads\nUMask=0027\n\n[Install]\nWantedBy=multi-user.target\n",
        slug = site.slug,
        root = root.display(),
        directory = directory.display()
    ))
}
