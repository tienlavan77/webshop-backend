//! Signed release contracts and trusted local update policy.
//! Hợp đồng release đã ký và chính sách cập nhật cục bộ đáng tin cậy.

use crate::shared::error::AppError;
use semver::Version;
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
};

/// Pinned first-install release key. / Khóa release pin cho lần cài đầu.
pub const RELEASE_PUBLIC_KEY: &str = "RWQRtuPH3/VAkkQkkHE5za/VIL7y1WW9uYW6KG+NSPncwYNrfnXU81sm";
pub const REPOSITORY: &str = "tienlavan77/webshop-backend";
pub const MAX_ARCHIVE: u64 = 512 * 1024 * 1024;
pub const MAX_UNPACKED: u64 = 1536 * 1024 * 1024;

/// Bootstrap policy, stored outside writable application data.
/// Chính sách bootstrap lưu ngoài dữ liệu ứng dụng có quyền ghi.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Config {
    pub install_root: PathBuf,
    pub env_file: PathBuf,
    pub public_key: String,
    pub services: Vec<String>,
    pub readiness_url: String,
}

/// Immutable signed release metadata. / Metadata release bất biến đã ký.
#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Manifest {
    pub format: u32,
    pub repository: String,
    pub version: Version,
    pub git_sha: String,
    pub minimum_updater: Version,
    pub target: String,
    /// Linux glibc baseline. / Phiên bản glibc Linux tối thiểu.
    pub minimum_glibc: String,
    pub artifact: Artifact,
    /// SQLx version -> SHA-384 checksum (hex). / Version SQLx -> checksum SHA-384 (hex).
    pub migrations: BTreeMap<i64, String>,
    /// Exactly the two release executables. / Chính xác hai executable của release.
    pub binaries: BTreeMap<String, String>,
}

/// Size and hash of the compressed archive. / Kích thước và hash gói nén.
#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Artifact {
    pub name: String,
    pub size: u64,
    pub sha256: String,
}

/// Crash-recovery state, deliberately without credentials.
/// Trạng thái phục hồi sau crash, không chứa credentials.
#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Journal {
    pub phase: String,
    pub from: PathBuf,
    pub to: PathBuf,
    pub services: Vec<String>,
}

/// Create an operational validation error. / Tạo lỗi kiểm tra vận hành.
pub fn invalid(message: impl Into<String>) -> AppError {
    AppError::BadRequest(message.into())
}

/// Require an exact lowercase hexadecimal digest. / Bắt buộc digest hex chữ thường đúng độ dài.
pub fn hex_digest(value: &str, len: usize) -> bool {
    value.len() == len
        && value
            .bytes()
            .all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c))
}

/// Determine the supported GNU/Linux artifact target. / Xác định target GNU/Linux được hỗ trợ.
pub fn target() -> Result<&'static str, AppError> {
    if !cfg!(all(target_os = "linux", target_env = "gnu")) {
        return Err(invalid("Updater currently supports GNU/Linux only"));
    }
    match std::env::consts::ARCH {
        "x86_64" => Ok("x86_64-unknown-linux-gnu"),
        "aarch64" => Ok("aarch64-unknown-linux-gnu"),
        _ => Err(invalid("Unsupported release architecture")),
    }
}

/// Validate the signed contract before downloading or executing binaries.
/// Kiểm tra hợp đồng đã ký trước khi tải hoặc chạy binary.
pub fn validate_manifest(manifest: &Manifest) -> Result<(), AppError> {
    if manifest.format != 1
        || manifest.repository != REPOSITORY
        || manifest.target != target()?
        || !manifest.version.pre.is_empty()
        || !manifest.version.build.is_empty()
        || !hex_digest(&manifest.git_sha, 40)
        || manifest.minimum_updater > Version::parse(env!("CARGO_PKG_VERSION")).unwrap()
    {
        return Err(invalid(
            "Unsupported manifest repository, version, target or updater requirement",
        ));
    }
    let name = format!("webshop-v{}-{}.tar.gz", manifest.version, manifest.target);
    if manifest.artifact.name != name
        || manifest.artifact.size == 0
        || manifest.artifact.size > MAX_ARCHIVE
        || !hex_digest(&manifest.artifact.sha256, 64)
        || manifest.binaries.len() != 2
        || ["bin/webshop", "bin/webshop-server"].iter().any(|name| {
            !manifest
                .binaries
                .get(*name)
                .is_some_and(|h| hex_digest(h, 64))
        })
        || manifest.migrations.is_empty()
        || manifest
            .migrations
            .iter()
            .any(|(v, h)| *v <= 0 || !hex_digest(h, 96))
    {
        return Err(invalid(
            "Invalid artifact, binary inventory or migration checksums",
        ));
    }
    Ok(())
}

/// Check trusted paths, origins and service identifiers without creating files.
/// Kiểm tra đường dẫn, origin và tên service mà không tạo file.
pub fn validate_config(config: &Config) -> Result<(), AppError> {
    for path in [&config.install_root, &config.env_file] {
        if !path.is_absolute()
            || path
                .components()
                .any(|p| matches!(p, std::path::Component::ParentDir))
        {
            return Err(invalid(
                "Installation and environment paths must be absolute and normalized",
            ));
        }
    }
    if config.install_root == Path::new("/")
        || config.services.is_empty()
        || config.services.iter().any(|s| {
            !s.ends_with(".service")
                || s.starts_with('-')
                || !s
                    .bytes()
                    .all(|c| c.is_ascii_alphanumeric() || b"-_.@".contains(&c))
        })
        || config
            .services
            .iter()
            .collect::<std::collections::BTreeSet<_>>()
            .len()
            != config.services.len()
    {
        return Err(invalid("Invalid installation root or systemd service list"));
    }
    let url =
        url::Url::parse(&config.readiness_url).map_err(|_| invalid("Invalid readiness URL"))?;
    if url.scheme() != "http"
        || !matches!(url.host_str(), Some("127.0.0.1" | "[::1]"))
        || !url.username().is_empty()
        || url.password().is_some()
        || url.query().is_some()
        || url.fragment().is_some()
    {
        return Err(invalid(
            "Readiness must be a credential-free loopback HTTP URL",
        ));
    }
    Ok(())
}

/// Build valid test metadata without production keys. / Tạo metadata test hợp lệ không dùng khóa thật.
#[cfg(test)]
pub(super) fn fixture() -> Manifest {
    Manifest {
        format: 1,
        repository: REPOSITORY.into(),
        version: Version::new(1, 2, 0),
        git_sha: "a".repeat(40),
        minimum_updater: Version::new(1, 1, 0),
        target: target().unwrap().into(),
        minimum_glibc: "2.31".into(),
        artifact: Artifact {
            name: format!("webshop-v1.2.0-{}.tar.gz", target().unwrap()),
            size: 1,
            sha256: "a".repeat(64),
        },
        migrations: [(20261215003900, "b".repeat(96))].into(),
        binaries: [
            ("bin/webshop".into(), "c".repeat(64)),
            ("bin/webshop-server".into(), "d".repeat(64)),
        ]
        .into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Reject metadata that could select another repo, binary or schema contract.
    /// Chặn metadata chọn repo, binary hoặc hợp đồng schema khác.
    #[test]
    fn manifest_contract_is_strict() {
        let original = fixture();
        validate_manifest(&original).unwrap();
        let mut bad = original.clone();
        bad.repository = "someone/other".into();
        assert!(validate_manifest(&bad).is_err());
        let mut bad = original.clone();
        bad.binaries.insert("bin/other".into(), "a".repeat(64));
        assert!(validate_manifest(&bad).is_err());
        let mut bad = original.clone();
        bad.artifact.name = "../../outside".into();
        assert!(validate_manifest(&bad).is_err());
        let mut bad = original.clone();
        bad.minimum_updater = Version::new(99, 0, 0);
        assert!(validate_manifest(&bad).is_err());
        let mut bad = original;
        bad.migrations.clear();
        assert!(validate_manifest(&bad).is_err());
    }

    /// Restrict readiness and service names to their local operational boundary.
    /// Giới hạn readiness và tên service trong ranh giới vận hành cục bộ.
    #[test]
    fn local_policy_rejects_remote_readiness_and_service_options() {
        let mut config = Config {
            install_root: "/home/data/webshop".into(),
            env_file: "/etc/webshop/runtime.env".into(),
            public_key: String::new(),
            services: vec!["webshop.service".into()],
            readiness_url: "http://127.0.0.1:3300/api/health/ready".into(),
        };
        validate_config(&config).unwrap();
        config.readiness_url = "https://example.com/ready".into();
        assert!(validate_config(&config).is_err());
        config.readiness_url = "http://127.0.0.1:3300/api/health/ready".into();
        config.services = vec!["--bad.service".into()];
        assert!(validate_config(&config).is_err());
    }
}
