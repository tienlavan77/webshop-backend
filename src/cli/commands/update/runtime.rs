//! Signed GitHub release discovery, atomic activation and recoverable systemd updates.
//! Tìm release GitHub đã ký, kích hoạt nguyên tử và cập nhật systemd có thể phục hồi.

use super::{
    UpdateArgs, archive,
    model::{self, Config, Journal, Manifest, invalid},
};
use crate::shared::error::AppError;
use fs2::FileExt;
use minisign_verify::{PublicKey, Signature};
use semver::Version;
use serde::Deserialize;
use std::{
    collections::BTreeMap,
    fs::{self, File, OpenOptions},
    io::Write,
    path::{Path, PathBuf},
    time::Duration,
};
use tokio::process::Command;

/// GitHub metadata locates assets; signatures establish trust.
/// Metadata GitHub định vị asset; chữ ký xác lập độ tin cậy.
#[derive(Deserialize)]
pub(crate) struct Release {
    pub(crate) tag_name: String,
    pub(crate) draft: bool,
    pub(crate) prerelease: bool,
    assets: Vec<Asset>,
}

/// API asset descriptor; downloads use the GitHub asset API.
/// Mô tả asset API; tải bằng GitHub asset API.
#[derive(Deserialize)]
struct Asset {
    name: String,
    url: String,
}

/// Construct a bounded TLS client without forwarding credentials to redirects.
/// Tạo HTTP client TLS có giới hạn, không chuyển credentials sang host redirect khác.
pub(crate) fn client() -> Result<reqwest::Client, AppError> {
    reqwest::Client::builder()
        .user_agent(concat!("webshop-updater/", env!("CARGO_PKG_VERSION")))
        .https_only(true)
        .connect_timeout(Duration::from_secs(10))
        .timeout(Duration::from_secs(300))
        .redirect(reqwest::redirect::Policy::limited(5))
        .build()
        .map_err(|_| invalid("Cannot initialize HTTPS client"))
}

/// Select JSON metadata versus binary asset negotiation for GitHub API endpoints.
/// Chọn header JSON metadata hoặc binary asset đúng endpoint GitHub.
fn github_accept(url: &str) -> &'static str {
    if url.contains("/releases/assets/") {
        "application/octet-stream"
    } else {
        "application/vnd.github+json"
    }
}

/// Download a bounded API response; omit URLs/tokens from network errors.
/// Tải response API có giới hạn; không đưa URL/token vào lỗi mạng.
pub async fn download(
    client: &reqwest::Client,
    url: &str,
    limit: u64,
    output: &mut impl Write,
) -> Result<(), AppError> {
    let prefix = format!(
        "https://api.github.com/repos/{}/releases/",
        model::REPOSITORY
    );
    if !url.starts_with(&prefix) {
        return Err(invalid("Unexpected GitHub asset URL"));
    }
    let mut request = client.get(url).header("Accept", github_accept(url));
    if let Ok(token) = std::env::var("WEBSHOP_GITHUB_TOKEN") {
        request = request.bearer_auth(token);
    }
    let mut response = request
        .send()
        .await
        .map_err(|_| invalid("GitHub request failed (network/TLS/timeout)"))?;
    if !response.status().is_success() {
        return Err(invalid(format!(
            "GitHub returned HTTP {}; check release availability and repository access",
            response.status()
        )));
    }
    if response.content_length().is_some_and(|size| size > limit) {
        return Err(invalid("Download exceeds size limit"));
    }
    let mut total = 0u64;
    while let Some(chunk) = response
        .chunk()
        .await
        .map_err(|_| invalid("Download interrupted"))?
    {
        total = total
            .checked_add(chunk.len() as u64)
            .ok_or_else(|| invalid("Download overflow"))?;
        if total > limit {
            return Err(invalid("Download exceeds size limit"));
        }
        output.write_all(&chunk)?;
    }
    Ok(())
}

/// Locate one unique asset without trusting its unsigned contents.
/// Tìm một asset duy nhất, chưa tin nội dung chưa được ký.
pub(crate) fn asset<'a>(release: &'a Release, name: &str) -> Result<&'a str, AppError> {
    let found: Vec<_> = release.assets.iter().filter(|a| a.name == name).collect();
    if found.len() != 1 {
        return Err(invalid(format!("Release must contain exactly one {name}")));
    }
    Ok(&found[0].url)
}

/// Verify raw manifest bytes before parsing any executable metadata.
/// Xác minh bytes manifest trước khi đọc metadata executable.
pub fn verified_manifest(
    config: &Config,
    bytes: &[u8],
    signature: &[u8],
) -> Result<Manifest, AppError> {
    let key = PublicKey::from_base64(&config.public_key)
        .map_err(|_| invalid("Invalid pinned Minisign public key"))?;
    let text = std::str::from_utf8(signature).map_err(|_| invalid("Invalid signature encoding"))?;
    let sig = Signature::decode(text).map_err(|_| invalid("Invalid Minisign signature"))?;
    key.verify(bytes, &sig, false)
        .map_err(|_| invalid("Manifest signature verification failed"))?;
    let manifest: Manifest =
        serde_json::from_slice(bytes).map_err(|_| invalid("Invalid signed manifest JSON"))?;
    model::validate_manifest(&manifest)?;
    Ok(manifest)
}

/// Read a locally signed manifest and verify both installed executables.
/// Đọc manifest cục bộ đã ký và xác minh hai executable đã cài.
pub(crate) fn installed(config: &Config, directory: &Path) -> Result<Manifest, AppError> {
    for name in [
        "release-manifest.json",
        "release-manifest.json.minisig",
        "bin/webshop",
        "bin/webshop-server",
    ] {
        trusted_path(&directory.join(name))?;
    }
    let manifest = verified_manifest(
        config,
        &read_bounded(&directory.join("release-manifest.json"), 1024 * 1024)?,
        &read_bounded(&directory.join("release-manifest.json.minisig"), 16384)?,
    )?;
    archive::verify_installed(directory, &manifest)?;
    Ok(manifest)
}

/// Read small trusted metadata without permitting unbounded allocation.
/// Đọc metadata nhỏ với giới hạn cấp phát.
pub(crate) fn read_bounded(path: &Path, limit: u64) -> Result<Vec<u8>, AppError> {
    use std::io::Read;
    let mut bytes = Vec::new();
    File::open(path)?.take(limit + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > limit {
        return Err(invalid("Local metadata exceeds size limit"));
    }
    Ok(bytes)
}

/// Resolve only a direct versioned child of the trusted releases directory.
/// Chỉ resolve thư mục phiên bản con trực tiếp của releases đáng tin cậy.
pub(crate) fn release_link(config: &Config, name: &str) -> Result<PathBuf, AppError> {
    let link = config.install_root.join(name);
    if !fs::symlink_metadata(&link)?.file_type().is_symlink() {
        return Err(invalid("Release pointer must be a symlink"));
    }
    let path = fs::canonicalize(link)?;
    if path.parent() != Some(fs::canonicalize(config.install_root.join("releases"))?.as_path()) {
        return Err(invalid("Release pointer escapes the releases directory"));
    }
    Ok(path)
}

/// Check schema and checksums through an explicit dotenv file, never process cwd.
/// Kiểm tra schema/checksum qua file dotenv tường minh, không dùng cwd.
pub(crate) async fn verify_database(config: &Config, manifest: &Manifest) -> Result<(), AppError> {
    use sqlx::Row;
    let mut database_url = None;
    for item in dotenvy::from_path_iter(&config.env_file)
        .map_err(|_| invalid("Cannot read production environment file"))?
    {
        let (key, value) = item.map_err(|_| invalid("Invalid production dotenv syntax"))?;
        if key == "DATABASE_URL" {
            if database_url.replace(value).is_some() {
                return Err(invalid("Duplicate DATABASE_URL"));
            }
        }
    }
    let database_url =
        database_url.ok_or_else(|| invalid("Production config must contain DATABASE_URL"))?;
    let pool = sqlx::mysql::MySqlPoolOptions::new()
        .max_connections(1)
        .acquire_timeout(Duration::from_secs(10))
        .connect(&database_url)
        .await
        .map_err(|_| invalid("Cannot connect to production database; credentials redacted"))?;
    let rows =
        sqlx::query("SELECT version, checksum, success FROM _sqlx_migrations ORDER BY version")
            .fetch_all(&pool)
            .await;
    pool.close().await;
    let rows = rows.map_err(|_| invalid("Cannot read SQLx migration history"))?;
    let mut actual = BTreeMap::new();
    for row in rows {
        let version: i64 = row.try_get("version")?;
        let success: bool = row.try_get("success")?;
        let checksum: Vec<u8> = row.try_get("checksum")?;
        if !success {
            return Err(invalid(
                "Database contains an unfinished migration; update blocked",
            ));
        }
        actual.insert(
            version,
            checksum
                .iter()
                .map(|b| format!("{b:02x}"))
                .collect::<String>(),
        );
    }
    let values = crate::cli::commands::deployment::read_env(&config.env_file)?;
    let expected = match values.get("SITE_PROFILE").map(String::as_str) {
        Some("blog") => crate::infrastructure::database::profile::expected_history(
            &manifest.migrations,
            crate::infrastructure::database::profile::SiteProfile::Blog,
        ),
        None | Some("shop") => manifest.migrations.clone(),
        _ => return Err(invalid("Invalid SITE_PROFILE")),
    };
    if actual != expected {
        return Err(invalid(
            "Database migration history differs from signed release; update blocked (schema upgrades require the backup/migration workflow)",
        ));
    }
    Ok(())
}

/// Check glibc before executing a downloaded GNU binary.
/// Kiểm tra glibc trước khi chạy binary GNU vừa tải.
pub(crate) async fn verify_glibc(manifest: &Manifest) -> Result<(), AppError> {
    let minimum = Version::parse(&format!("{}.0", manifest.minimum_glibc))
        .map_err(|_| invalid("minimum_glibc must use MAJOR.MINOR"))?;
    let result = Command::new("/usr/bin/getconf")
        .arg("GNU_LIBC_VERSION")
        .output()
        .await?;
    let text = String::from_utf8_lossy(&result.stdout);
    let raw = text
        .trim()
        .strip_prefix("glibc ")
        .ok_or_else(|| invalid("Cannot identify glibc"))?;
    let current =
        Version::parse(&format!("{raw}.0")).map_err(|_| invalid("Invalid glibc version"))?;
    if !result.status.success() || current < minimum {
        return Err(invalid("VPS glibc is older than the release requires"));
    }
    Ok(())
}

/// Persist a file with fsync and atomic rename in its destination filesystem.
/// Lưu file bằng fsync và rename nguyên tử trong cùng filesystem.
pub(crate) fn atomic_file(path: &Path, bytes: &[u8]) -> Result<(), AppError> {
    let parent = path
        .parent()
        .ok_or_else(|| invalid("Missing parent directory"))?;
    let mut temporary = tempfile::NamedTempFile::new_in(parent)?;
    crate::cli::commands::deployment::inherit_owner(temporary.path(), parent)?;
    if let Ok(existing) = fs::symlink_metadata(path) {
        use std::os::unix::fs::{MetadataExt, chown};
        if !existing.is_file() {
            return Err(invalid(
                "Atomic metadata destination must be a regular file",
            ));
        }
        chown(temporary.path(), Some(existing.uid()), Some(existing.gid()))?;
        temporary
            .as_file()
            .set_permissions(existing.permissions())?;
    }
    temporary.write_all(bytes)?;
    temporary.as_file().sync_all()?;
    temporary
        .persist(path)
        .map_err(|e| AppError::from(e.error))?;
    File::open(parent)?.sync_all()?;
    Ok(())
}

/// Write a non-secret journal before service or release-pointer changes.
/// Ghi journal không bí mật trước khi đổi service hoặc con trỏ release.
fn journal(config: &Config, state: &Journal) -> Result<(), AppError> {
    let bytes =
        serde_json::to_vec_pretty(state).map_err(|_| invalid("Cannot encode update journal"))?;
    atomic_file(&config.install_root.join("update-state.json"), &bytes)
}

/// Atomically replace one symlink without modifying executable files in place.
/// Đổi symlink nguyên tử, không ghi đè executable tại chỗ.
pub(crate) fn switch(config: &Config, name: &str, destination: &Path) -> Result<(), AppError> {
    #[cfg(unix)]
    {
        let temporary = config
            .install_root
            .join(format!(".{name}-{}", uuid::Uuid::new_v4()));
        std::os::unix::fs::symlink(destination, &temporary)?;
        crate::cli::commands::deployment::inherit_owner(&temporary, &config.install_root)?;
        if let Err(error) = fs::rename(&temporary, config.install_root.join(name)) {
            let _ = fs::remove_file(temporary);
            return Err(error.into());
        }
        File::open(&config.install_root)?.sync_all()?;
        Ok(())
    }
    #[cfg(not(unix))]
    {
        let _ = (config, name, destination);
        Err(invalid("Unix required"))
    }
}

/// Synchronize the stable `webshop` command with the verified current release.
/// Cập nhật alias lệnh `webshop` theo release hiện hành đã xác minh.
pub(crate) fn sync_cli_alias(config: &Config, current: &Path) -> Result<(), AppError> {
    #[cfg(unix)]
    {
        let target = current.join("bin/webshop");
        let expected_root = fs::canonicalize(&config.install_root)?;
        let releases = fs::canonicalize(expected_root.join("releases"))?;
        let resolved_current = fs::canonicalize(current)?;
        if resolved_current.parent() != Some(releases.as_path()) {
            return Err(invalid(
                "CLI alias target escapes the installation releases directory",
            ));
        }
        // Unit activation fixtures model pointers only; production releases always contain the binary.
        if !target.is_file() {
            return Ok(());
        }
        trusted_path(&target)?;
        let alias = PathBuf::from("/usr/local/bin/webshop");
        let parent = alias
            .parent()
            .ok_or_else(|| invalid("Missing CLI alias parent"))?;
        if !parent.is_dir() {
            return Err(invalid(
                "/usr/local/bin is missing; cannot install webshop command",
            ));
        }
        if let Ok(metadata) = fs::symlink_metadata(&alias) {
            if metadata.file_type().is_symlink() {
                let existing = fs::canonicalize(&alias)
                    .map_err(|_| invalid("Existing webshop alias is broken"))?;
                let belongs_to_install = existing.file_name().is_some_and(|name| name == "webshop")
                    && existing
                        .parent()
                        .and_then(Path::parent)
                        .and_then(Path::parent)
                        == Some(releases.as_path());
                if !belongs_to_install {
                    return Err(invalid(
                        "Existing /usr/local/bin/webshop belongs to another installation",
                    ));
                }
            } else {
                return Err(invalid("Existing /usr/local/bin/webshop is not a symlink"));
            }
        }
        let temporary = parent.join(format!(".webshop-{}", uuid::Uuid::new_v4()));
        std::os::unix::fs::symlink(&target, &temporary)?;
        if let Err(error) = fs::rename(&temporary, &alias) {
            let _ = fs::remove_file(&temporary);
            return Err(error.into());
        }
        File::open(parent)?.sync_all()?;
        Ok(())
    }
    #[cfg(not(unix))]
    {
        let _ = (config, current);
        Err(invalid("Unix required"))
    }
}

/// Execute systemctl without a shell or an inherited search path.
/// Chạy systemctl không qua shell hoặc PATH kế thừa.
pub(crate) async fn systemctl(action: &str, service: &str) -> Result<bool, AppError> {
    let mut command = Command::new("/usr/bin/systemctl");
    command
        .env_clear()
        .env("PATH", "/usr/sbin:/usr/bin:/sbin:/bin")
        .args([action, "--", service])
        .kill_on_drop(true);
    let output = tokio::time::timeout(Duration::from_secs(90), command.output())
        .await
        .map_err(|_| invalid("systemctl timed out; consult update journal"))??;
    Ok(output.status.success())
}

/// Require all requested service transitions to succeed.
/// Bắt buộc mọi thao tác service được yêu cầu thành công.
pub(crate) async fn service_action(action: &str, services: &[String]) -> Result<(), AppError> {
    for service in services {
        if !systemctl(action, service).await? {
            return Err(invalid(format!("systemctl {action} failed for {service}")));
        }
    }
    Ok(())
}

/// Check readiness from loopback and require the selected release version and DB health.
/// Kiểm tra readiness loopback, đúng version đã chọn và database khỏe.
pub(crate) async fn readiness(config: &Config, version: &Version) -> Result<(), AppError> {
    let client = reqwest::Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(Duration::from_secs(3))
        .build()
        .map_err(|_| invalid("Cannot initialize readiness client"))?;
    let expected = version.to_string();
    let deadline = tokio::time::Instant::now() + Duration::from_secs(60);
    while tokio::time::Instant::now() < deadline {
        if let Ok(mut response) = client.get(&config.readiness_url).send().await {
            if response.status().is_success() {
                let mut bytes = Vec::new();
                while let Ok(Some(chunk)) = response.chunk().await {
                    if bytes.len() + chunk.len() > 16384 {
                        bytes.clear();
                        break;
                    }
                    bytes.extend_from_slice(&chunk);
                }
                if let Ok(value) = serde_json::from_slice::<serde_json::Value>(&bytes) {
                    if value["status"] == "ready"
                        && value["version"] == expected
                        && value["application"] == "Webshop"
                        && value["database"]["status"] == "connected"
                    {
                        return Ok(());
                    }
                }
            }
        }
        tokio::time::sleep(Duration::from_secs(1)).await;
    }
    Err(invalid(
        "Readiness did not confirm selected version and database within 60 seconds",
    ))
}

// Enabled only from an explicit bootstrap flag or a protected installation policy.
// Chỉ bật qua flag bootstrap tường minh hoặc policy cài đặt được bảo vệ.
static ACCEPTED_SHARED_GROUP: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// Set the explicitly accepted group; zero storage means no exception.
/// Đặt group được chấp nhận rõ ràng; giá trị lưu zero nghĩa là không ngoại lệ.
pub(crate) fn accept_shared_group(group: Option<u32>) {
    ACCEPTED_SHARED_GROUP.store(
        group.map(|g| u64::from(g) + 1).unwrap_or(0),
        std::sync::atomic::Ordering::SeqCst,
    );
}

/// Validate a root/operator-owned policy before enabling its saved group exception.
/// Kiểm tra file policy được bảo vệ trước khi bật ngoại lệ group đã lưu.
pub(crate) fn load_group_policy(path: &Path, group: Option<u32>) -> Result<(), AppError> {
    use std::os::unix::fs::MetadataExt;
    if group.is_some() {
        let metadata = fs::symlink_metadata(path)?;
        if !metadata.is_file()
            || (metadata.uid() != 0 && metadata.uid() != operator_uid()?)
            || metadata.mode() & 0o022 != 0
        {
            return Err(invalid(
                "Saved shared-group policy must be a root/operator-owned regular file without group/other write access",
            ));
        }
    }
    accept_shared_group(group);
    trusted_path(path)
}

/// Identify the operator account, accepting sudo identity only in a root process.
/// Xác định tài khoản vận hành; chỉ nhận danh tính sudo trong tiến trình root.
fn operator_uid() -> Result<u32, AppError> {
    use std::os::unix::fs::MetadataExt;
    let current = fs::metadata("/proc/self")?.uid();
    if current == 0 {
        match std::env::var("SUDO_UID") {
            Ok(value) => value
                .parse()
                .map_err(|_| invalid("Invalid SUDO_UID; invoke through sudo normally")),
            Err(_) => Ok(0),
        }
    } else {
        Ok(current)
    }
}

/// Permit group writes only for a local private group containing the operator alone.
/// Chỉ cho group ghi khi group local riêng chỉ chứa người vận hành.
fn private_operator_group(gid: u32, uid: u32, passwd: &str, groups: &str) -> bool {
    if uid == 0 {
        return false;
    }
    let mut operator_name = None;
    for line in passwd.lines() {
        let fields: Vec<_> = line.split(':').collect();
        if fields.len() < 4 {
            continue;
        }
        let account_uid = fields[2].parse::<u32>().ok();
        let account_gid = fields[3].parse::<u32>().ok();
        if account_uid == Some(uid) {
            operator_name = Some(fields[0]);
        }
        if account_gid == Some(gid) && account_uid != Some(uid) {
            return false;
        }
    }
    let Some(name) = operator_name else {
        return false;
    };
    let matches: Vec<_> = groups
        .lines()
        .filter_map(|line| {
            let fields: Vec<_> = line.split(':').collect();
            (fields.len() == 4 && fields[2].parse::<u32>().ok() == Some(gid)).then_some(fields)
        })
        .collect();
    matches.len() == 1
        && matches[0][3]
            .split(',')
            .all(|member| member.is_empty() || member == name)
}

/// Check one path owner and write mask against root and the invoking operator.
/// Kiểm tra owner/quyền ghi của đường dẫn theo root và user vận hành.
fn trusted_owner_mode(owner: u32, mode: u32, operator: u32, private_group: bool) -> bool {
    (owner == 0 || owner == operator)
        && mode & 0o002 == 0
        && (mode & 0o020 == 0 || (owner == operator && private_group))
}

/// Decide whether an explicit shared-group approval matches the directory GID.
/// Xác định chấp thuận group dùng chung có khớp GID thư mục không.
fn approved_group(gid: u32, accepted: u64) -> bool {
    accepted == u64::from(gid) + 1
}

/// Accept root/operator-owned paths; reject other owners and shared/world write access.
/// Nhận đường dẫn root/user vận hành sở hữu; chặn owner khác và quyền ghi công cộng.
pub(crate) fn trusted_path(path: &Path) -> Result<(), AppError> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        let operator = operator_uid()?;
        let passwd = fs::read_to_string("/etc/passwd")?;
        let groups = fs::read_to_string("/etc/group")?;
        let canonical = fs::canonicalize(path)?;
        for ancestor in canonical.ancestors() {
            let metadata = fs::metadata(ancestor)?;
            let private = metadata.uid() == operator
                && metadata.mode() & 0o020 != 0
                && (private_operator_group(metadata.gid(), operator, &passwd, &groups)
                    || approved_group(
                        metadata.gid(),
                        ACCEPTED_SHARED_GROUP.load(std::sync::atomic::Ordering::SeqCst),
                    ));
            if !trusted_owner_mode(metadata.uid(), metadata.mode(), operator, private) {
                return Err(invalid(format!(
                    "Untrusted deployment path {} (owner UID {}, group GID {}, mode {:03o}); expected root or invoking user UID {}, no world write, group write only for a private or explicitly accepted group. Run sudo as the directory owner; do not change unrelated parent directories.",
                    ancestor.display(),
                    metadata.uid(),
                    metadata.gid(),
                    metadata.mode() & 0o777,
                    operator
                )));
            }
        }
        // Check the original symlink's parent as well as its resolved target.
        // Kiểm tra cả parent symlink ban đầu và đích sau resolve.
        if let Some(parent) = path.parent() {
            let resolved = fs::canonicalize(parent)?;
            if resolved != canonical {
                trusted_path(&resolved)?;
            }
        }
        Ok(())
    }
    #[cfg(not(unix))]
    {
        let _ = path;
        Err(invalid("Unix required"))
    }
}

/// Service boundary used by activation and failure-injection tests.
/// Ranh giới service dùng cho kích hoạt và test mô phỏng lỗi.
trait ActivationOps {
    /// Read service state. / Đọc trạng thái service.
    async fn active(&self, service: &str) -> Result<bool, AppError>;
    /// Transition declared services. / Chuyển trạng thái các service đã khai báo.
    async fn action(&self, action: &str, services: &[String]) -> Result<(), AppError>;
    /// Check selected version readiness. / Kiểm tra readiness phiên bản đã chọn.
    async fn ready(&self, version: &Version) -> Result<(), AppError>;
}

/// Production systemd and HTTP adapter. / Adapter systemd và HTTP production.
struct Systemd<'a>(&'a Config, &'a [Config], std::cell::RefCell<Vec<String>>);

impl ActivationOps for Systemd<'_> {
    /// Query systemd service state. / Truy vấn trạng thái service systemd.
    async fn active(&self, service: &str) -> Result<bool, AppError> {
        let active = systemctl("is-active", service).await?;
        if active {
            self.2.borrow_mut().push(service.to_owned());
        }
        Ok(active)
    }
    /// Apply bounded systemd transitions. / Thực hiện chuyển trạng thái systemd có timeout.
    async fn action(&self, action: &str, services: &[String]) -> Result<(), AppError> {
        service_action(action, services).await
    }
    /// Verify HTTP readiness and database health. / Xác minh HTTP readiness và database.
    async fn ready(&self, version: &Version) -> Result<(), AppError> {
        if self.1.is_empty() {
            return readiness(self.0, version).await;
        }
        for policy in self.1 {
            if self.2.borrow().contains(&policy.services[0]) {
                readiness(policy, version).await?;
            }
        }
        Ok(())
    }
}

/// Activate a schema-identical release and restore the old binary if readiness fails.
/// Kích hoạt release cùng schema, phục hồi binary cũ khi readiness thất bại.
async fn activate<O: ActivationOps>(
    config: &Config,
    from: &Path,
    to: &Path,
    from_version: &Version,
    version: &Version,
    ops: &O,
) -> Result<(), AppError> {
    let mut active = Vec::new();
    for service in &config.services {
        if ops.active(service).await? {
            active.push(service.clone());
        }
    }

    let mut state = Journal {
        phase: "stopping".into(),
        from: from.into(),
        to: to.into(),
        services: active,
    };
    journal(config, &state)?;
    // Stop all declared writers, including a currently inactive unit that might be starting.
    ops.action("stop", &config.services).await?;
    switch(config, "previous", from)?;
    switch(config, "current", to)?;
    state.phase = "switched".into();
    journal(config, &state)?;
    let result = async {
        ops.action("start", &state.services).await?;
        ops.ready(version).await?;
        sync_cli_alias(config, to)
    }
    .await;
    if result.is_err() {
        // Journal remains incomplete unless the old service is confirmed healthy.
        ops.action("stop", &config.services).await?;
        switch(config, "current", from)?;
        let _ = sync_cli_alias(config, from);
        ops.action("start", &state.services).await?;
        ops.ready(from_version).await?;
        state.phase = "rolled_back".into();
        journal(config, &state)?;
        return Err(invalid(
            "New release failed readiness; previous release restored and verified",
        ));
    }
    state.phase = "complete".into();
    journal(config, &state)?;
    Ok(())
}

/// Refuse unattended continuation after a crash; preserve pointers and recovery evidence.
/// Chặn tiếp tục tự động sau crash; giữ con trỏ và bằng chứng phục hồi.
pub(crate) fn check_journal(config: &Config) -> Result<(), AppError> {
    let path = config.install_root.join("update-state.json");
    if path.exists() {
        let state: Journal = serde_json::from_slice(&read_bounded(&path, 65536)?)
            .map_err(|_| invalid("Invalid update journal; manual recovery required"))?;
        if !matches!(state.phase.as_str(), "complete" | "rolled_back") {
            return Err(invalid(format!(
                "Interrupted update in phase {}; consult install.md recovery before retrying",
                state.phase
            )));
        }
    }
    Ok(())
}

/// Validate every site's file boundary before fleet update. / Kiểm tra ranh giới file mọi site trước update chung.
fn validate_policy(config: &Config) -> Result<(), AppError> {
    model::validate_config(config)?;
    trusted_path(&config.env_file)?;
    use std::os::unix::fs::PermissionsExt;
    if fs::metadata(&config.env_file)?.permissions().mode() & 0o007 != 0 {
        return Err(invalid("Site env is world-accessible"));
    }
    Ok(())
}

/// Orchestrate read-only discovery or a locked signed binary update without DB writes.
/// Điều phối kiểm tra chỉ đọc hoặc cập nhật binary đã ký có khóa, không ghi DB.
pub async fn execute(args: UpdateArgs) -> Result<(), AppError> {
    let config_text = std::str::from_utf8(&read_bounded(&args.config, 65536)?)
        .map_err(|_| invalid("Invalid update configuration encoding"))?
        .to_owned();
    let fleet = toml::from_str::<crate::cli::commands::deployment::Deployment>(&config_text).ok();
    let policies: Vec<Config> = if let Some(deployment) = &fleet {
        load_group_policy(&args.config, deployment.accepted_shared_group)?;
        deployment
            .sites()?
            .iter()
            .map(|site| deployment.policy(site))
            .collect::<Result<_, _>>()?
    } else {
        Vec::new()
    };
    if fleet.is_some() && policies.is_empty() {
        return Err(invalid(
            "No completed sites registered; install a site first",
        ));
    }
    let config: Config = if let Some(deployment) = &fleet {
        let mut config = deployment.policy(&deployment.sites()?[0])?;
        config.services = policies.iter().flat_map(|p| p.services.clone()).collect();
        config
    } else {
        toml::from_str(
            std::str::from_utf8(&read_bounded(&args.config, 65536)?)
                .map_err(|_| invalid("Configuration is not UTF-8"))?,
        )
        .map_err(|_| invalid("Invalid update.toml"))?
    };
    model::validate_config(&config)?;
    trusted_path(&args.config)?;
    trusted_path(&config.install_root)?;
    trusted_path(&config.install_root.join("releases"))?;
    trusted_path(&config.env_file)?;
    // Secrets may be group-readable by the service, but never world-readable.
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if fs::metadata(&config.env_file)?.permissions().mode() & 0o007 != 0 {
            return Err(invalid(
                "Production environment file must not be world-accessible",
            ));
        }
    }
    let modifying = !args.check && !args.dry_run;
    let _lock = if modifying {
        let path = config.install_root.join(".operation.lock");
        if path.exists() && fs::symlink_metadata(&path)?.file_type().is_symlink() {
            return Err(invalid("Operation lock must not be a symlink"));
        }
        let file = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(&path)?;
        crate::cli::commands::deployment::inherit_owner(&path, &config.install_root)?;
        file.try_lock_exclusive()
            .map_err(|_| invalid("Another install/update operation is running"))?;
        Some(file)
    } else {
        None
    };
    if let Some(deployment) = &fleet {
        let refreshed: Vec<Config> = deployment
            .sites()?
            .iter()
            .map(|s| deployment.policy(s))
            .collect::<Result<_, _>>()?;
        if refreshed.len() != policies.len()
            || refreshed.iter().zip(&policies).any(|(a, b)| {
                a.env_file != b.env_file
                    || a.services != b.services
                    || a.readiness_url != b.readiness_url
            })
        {
            return Err(invalid(
                "Site registry changed while acquiring update lock; retry",
            ));
        }
    }
    check_journal(&config)?;
    let current_path = release_link(&config, "current")?;
    trusted_path(&current_path)?;
    let current = installed(&config, &current_path)?;
    if current.version != Version::parse(env!("CARGO_PKG_VERSION")).unwrap() {
        return Err(invalid("Run the CLI from the current installed release"));
    }
    for policy in &policies {
        validate_policy(policy)?;
        verify_database(policy, &current).await?;
    }
    if policies.is_empty() {
        verify_database(&config, &current).await?;
    }
    if args.rollback {
        let previous_path = release_link(&config, "previous")?;
        trusted_path(&previous_path)?;
        let previous = installed(&config, &previous_path)?;
        if previous.migrations != current.migrations || previous_path == current_path {
            return Err(invalid(
                "Previous release is identical or requires a different database schema",
            ));
        }
        verify_glibc(&previous).await?;
        activate(
            &config,
            &current_path,
            &previous_path,
            &current.version,
            &previous.version,
            &Systemd(&config, &policies, Default::default()),
        )
        .await?;
        println!(
            "Rolled back to Webshop {}. Database/config/uploads unchanged.",
            previous.version
        );
        return Ok(());
    }
    if args
        .version
        .as_ref()
        .is_some_and(|v| !v.pre.is_empty() || !v.build.is_empty())
    {
        return Err(invalid("Only exact stable versions are supported"));
    }
    let client = client()?;
    let selector = args
        .version
        .as_ref()
        .map(|v| format!("tags/v{v}"))
        .unwrap_or_else(|| "latest".into());
    let url = format!(
        "https://api.github.com/repos/{}/releases/{selector}",
        model::REPOSITORY
    );
    let mut bytes = Vec::new();
    download(&client, &url, 2 * 1024 * 1024, &mut bytes).await?;
    let release: Release =
        serde_json::from_slice(&bytes).map_err(|_| invalid("Invalid GitHub release response"))?;
    if release.draft || release.prerelease {
        return Err(invalid("Draft/prerelease update is not allowed"));
    }
    let manifest_name = format!("release-manifest-{}.json", model::target()?);
    let mut manifest_bytes = Vec::new();
    let mut signature_bytes = Vec::new();
    download(
        &client,
        asset(&release, &manifest_name)?,
        1024 * 1024,
        &mut manifest_bytes,
    )
    .await?;
    download(
        &client,
        asset(&release, &format!("{manifest_name}.minisig"))?,
        16384,
        &mut signature_bytes,
    )
    .await?;
    let candidate = verified_manifest(&config, &manifest_bytes, &signature_bytes)?;
    if release.tag_name != format!("v{}", candidate.version)
        || args
            .version
            .as_ref()
            .is_some_and(|v| *v != candidate.version)
    {
        return Err(invalid(
            "Signed version does not match requested GitHub tag",
        ));
    }
    if candidate.version < current.version || candidate.version.major != current.version.major {
        return Err(invalid(
            "Downgrade/major upgrade requires a separate reviewed upgrade path",
        ));
    }
    if candidate.version == current.version {
        if manifest_bytes != read_bounded(&current_path.join("release-manifest.json"), 1024 * 1024)?
        {
            return Err(invalid(
                "Published manifest changed for an installed immutable version",
            ));
        }
        println!("Webshop {} is already installed.", current.version);
        return Ok(());
    }
    if candidate.migrations != current.migrations {
        return Err(invalid(
            "Release changes database schema; automatic schema upgrades are not enabled until backup/recovery support is implemented",
        ));
    }
    verify_glibc(&candidate).await?;
    println!(
        "Verified signed release: {} -> {} ({})",
        current.version, candidate.version, candidate.target
    );
    if args.check {
        println!("Check only: no files, services or database changed.");
        return Ok(());
    }
    // Dry-run uses the OS temp directory; activation staging stays on the release filesystem.
    let temporary = if args.dry_run {
        tempfile::tempdir()?
    } else {
        tempfile::tempdir_in(config.install_root.join("releases"))?
    };
    let archive_path = temporary.path().join("release.tar.gz");
    let mut file = File::create(&archive_path)?;
    download(
        &client,
        asset(&release, &candidate.artifact.name)?,
        candidate.artifact.size,
        &mut file,
    )
    .await?;
    file.sync_all()?;
    let stage = temporary.path().join("payload");
    fs::create_dir(&stage)?;
    if modifying {
        crate::cli::commands::deployment::inherit_owner(&stage, &config.install_root)?;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&stage, fs::Permissions::from_mode(0o755))?;
    }
    archive::extract(&archive_path, &stage, &candidate)?;
    atomic_file(&stage.join("release-manifest.json"), &manifest_bytes)?;
    atomic_file(
        &stage.join("release-manifest.json.minisig"),
        &signature_bytes,
    )?;
    let mut probe = Command::new(stage.join("bin/webshop"));
    probe.arg("--version").env_clear().kill_on_drop(true);
    let result = tokio::time::timeout(Duration::from_secs(10), probe.output())
        .await
        .map_err(|_| invalid("New CLI version probe timed out"))??;
    let expected = format!("webshop {}", candidate.version);
    if !result.status.success() || String::from_utf8_lossy(&result.stdout).trim() != expected {
        return Err(invalid("New CLI failed version smoke test"));
    }
    if args.dry_run {
        println!("Dry-run passed: archive/binaries verified; no service or database changes.");
        return Ok(());
    }
    let destination = config
        .install_root
        .join("releases")
        .join(format!("v{}", candidate.version));
    if destination.exists() {
        let existing = installed(&config, &destination)?;
        if serde_json::to_vec(&existing).ok() != serde_json::to_vec(&candidate).ok() {
            return Err(invalid(
                "Release directory already exists with different signed content",
            ));
        }
    } else {
        fs::rename(&stage, &destination)?;
        File::open(config.install_root.join("releases"))?.sync_all()?;
    }
    // Revalidate immediately before stopping writers; nothing mutates the DB in this updater.
    for policy in &policies {
        verify_database(policy, &candidate).await?;
    }
    if policies.is_empty() {
        verify_database(&config, &candidate).await?;
    }
    activate(
        &config,
        &current_path,
        &destination,
        &current.version,
        &candidate.version,
        &Systemd(&config, &policies, Default::default()),
    )
    .await?;
    println!(
        "Updated Webshop {} -> {}. Readiness confirmed; database/config/uploads unchanged.",
        current.version, candidate.version
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Operator directories support private-group 775, never shared or world writable paths.
    /// Thư mục operator hỗ trợ 775 với group riêng, không cho group chung/world ghi.
    #[test]
    fn operator_owned_paths_follow_private_group_policy() {
        assert!(approved_group(1000, 1001));
        assert!(!approved_group(1000, 0));
        assert!(!approved_group(1001, 1001));
        let passwd =
            "root:x:0:0::/root:/bin/bash\ntienlavan:x:1000:1000::/home/tienlavan:/bin/bash\n";
        let groups = "root:x:0:\ntienlavan:x:1000:\n";
        assert!(private_operator_group(1000, 1000, passwd, groups));
        assert!(trusted_owner_mode(0, 0o755, 1000, false));
        assert!(trusted_owner_mode(1000, 0o755, 1000, false));
        assert!(trusted_owner_mode(1000, 0o775, 1000, true));
        assert!(!trusted_owner_mode(1000, 0o775, 1000, false));
        assert!(!trusted_owner_mode(1000, 0o777, 1000, true));
        assert!(!trusted_owner_mode(1001, 0o755, 1000, false));
        assert!(!trusted_owner_mode(1000, 0o755, 0, false));
        assert!(!private_operator_group(
            1000,
            1000,
            &format!("{passwd}other:x:1001:1000::/:/bin/false\n"),
            groups
        ));
        assert!(!private_operator_group(
            1000,
            1000,
            passwd,
            "tienlavan:x:1000:other\n"
        ));
        assert!(!private_operator_group(1000, 1000, passwd, ""));
    }

    /// Metadata endpoints require JSON; only asset endpoints accept octet-stream.
    /// Metadata cần JSON; chỉ endpoint asset nhận octet-stream.
    #[test]
    fn github_metadata_and_assets_use_different_accept_headers() {
        assert_eq!(
            github_accept(
                "https://api.github.com/repos/tienlavan77/webshop-backend/releases/latest"
            ),
            "application/vnd.github+json"
        );
        assert_eq!(
            github_accept(
                "https://api.github.com/repos/tienlavan77/webshop-backend/releases/tags/v1.1.2"
            ),
            "application/vnd.github+json"
        );
        assert_eq!(
            github_accept(
                "https://api.github.com/repos/tienlavan77/webshop-backend/releases/assets/123"
            ),
            "application/octet-stream"
        );
    }

    /// Isolated service adapter for exercising real activation and recovery paths.
    /// Adapter service độc lập để chạy luồng kích hoạt và phục hồi thật.
    struct FakeServices {
        fail_new: bool,
        fail_old: bool,
        calls: std::cell::RefCell<Vec<String>>,
    }

    impl ActivationOps for FakeServices {
        /// Model the configured primary service as running. / Mô phỏng service chính đang chạy.
        async fn active(&self, service: &str) -> Result<bool, AppError> {
            Ok(service == "webshop.service" || service == "webshop-second.service")
        }
        /// Record transitions without touching systemd. / Ghi nhận chuyển trạng thái không gọi systemd.
        async fn action(&self, action: &str, services: &[String]) -> Result<(), AppError> {
            self.calls
                .borrow_mut()
                .push(format!("{action}:{}", services.join(",")));
            Ok(())
        }
        /// Inject new-release and recovery readiness failures. / Mô phỏng lỗi readiness bản mới và phục hồi.
        async fn ready(&self, version: &Version) -> Result<(), AppError> {
            self.calls.borrow_mut().push(format!("ready:{version}"));
            if (version.minor == 2 && self.fail_new) || (version.minor == 1 && self.fail_old) {
                Err(invalid("injected readiness failure"))
            } else {
                Ok(())
            }
        }
    }

    /// Verify success, automatic rollback and failed recovery through the activation path.
    /// Kiểm tra thành công, tự rollback và phục hồi thất bại qua luồng kích hoạt.
    #[tokio::test]
    async fn activation_recovery_preserves_evidence_and_service_state() {
        for (fail_new, fail_old) in [(false, false), (true, false), (true, true)] {
            let temp = tempfile::tempdir().unwrap();
            let mut config = policy(temp.path());
            config.services.push("webshop-worker.service".into());
            let from = temp.path().join("releases/v1.1.0");
            let to = temp.path().join("releases/v1.2.0");
            fs::create_dir_all(&from).unwrap();
            fs::create_dir_all(&to).unwrap();
            switch(&config, "current", &from).unwrap();
            let ops = FakeServices {
                fail_new,
                fail_old,
                calls: Default::default(),
            };
            let result = activate(
                &config,
                &from,
                &to,
                &Version::new(1, 1, 0),
                &Version::new(1, 2, 0),
                &ops,
            )
            .await;
            assert_eq!(result.is_err(), fail_new);
            assert_eq!(
                release_link(&config, "current").unwrap(),
                if fail_new { from.clone() } else { to }
            );
            let state: Journal =
                serde_json::from_slice(&fs::read(temp.path().join("update-state.json")).unwrap())
                    .unwrap();
            assert_eq!(
                state.phase,
                if fail_old {
                    "switched"
                } else if fail_new {
                    "rolled_back"
                } else {
                    "complete"
                }
            );
            assert_eq!(check_journal(&config).is_err(), fail_old);
            let calls = ops.calls.borrow();
            assert!(calls.contains(&"stop:webshop.service,webshop-worker.service".into()));
            assert!(
                calls
                    .iter()
                    .filter(|c| c.starts_with("start:"))
                    .all(|c| c == "start:webshop.service")
            );
        }
    }

    /// Create an isolated policy for signed metadata tests.
    /// Tạo policy độc lập cho test metadata đã ký.
    fn policy(root: &Path) -> Config {
        Config {
            install_root: root.into(),
            env_file: root.join("runtime.env"),
            public_key: String::new(),
            services: vec!["webshop.service".into()],
            readiness_url: "http://127.0.0.1:3300/api/health/ready".into(),
        }
    }

    /// Apply a common pointer and rollback both active sites together on failure.
    /// Đổi con trỏ chung và rollback cả hai site đang chạy khi thất bại.
    #[tokio::test]
    async fn fleet_activation_rolls_back_all_active_sites() {
        for fail_new in [false, true] {
            let temp = tempfile::tempdir().unwrap();
            let mut config = policy(temp.path());
            config.services = vec![
                "webshop.service".into(),
                "webshop-second.service".into(),
                "webshop-worker.service".into(),
            ];
            let from = temp.path().join("releases/v1.1.0");
            let to = temp.path().join("releases/v1.1.1");
            fs::create_dir_all(&from).unwrap();
            fs::create_dir_all(&to).unwrap();
            switch(&config, "current", &from).unwrap();
            let ops = FakeServices {
                fail_new,
                fail_old: false,
                calls: Default::default(),
            };
            let result = activate(
                &config,
                &from,
                &to,
                &Version::new(1, 1, 0),
                &Version::new(1, 2, 0),
                &ops,
            )
            .await;
            assert_eq!(result.is_err(), fail_new);
            let calls = ops.calls.borrow();
            assert!(calls.contains(
                &"stop:webshop.service,webshop-second.service,webshop-worker.service".into()
            ));
            assert!(
                calls
                    .iter()
                    .filter(|s| s.starts_with("start:"))
                    .all(|s| s == "start:webshop.service,webshop-second.service")
            );
            assert_eq!(
                release_link(&config, "current").unwrap(),
                if fail_new { from } else { to }
            );
            check_journal(&config).unwrap();
        }
    }

    /// Verify real signatures; reject modified bytes, wrong keys and unsigned input.
    /// Xác minh chữ ký thật; chặn bytes bị sửa, khóa khác và dữ liệu không ký.
    #[test]
    fn signatures_pin_raw_manifest_bytes() {
        let keypair = minisign::KeyPair::generate_unencrypted_keypair().unwrap();
        let mut config = policy(Path::new("/unused"));
        config.public_key = keypair.pk.to_base64();
        let bytes = serde_json::to_vec(&model::fixture()).unwrap();
        let signature = minisign::sign(
            Some(&keypair.pk),
            &keypair.sk,
            std::io::Cursor::new(&bytes),
            Some("test"),
            Some("test"),
        )
        .unwrap()
        .to_string();
        verified_manifest(&config, &bytes, signature.as_bytes()).unwrap();
        let mut changed = bytes.clone();
        changed.push(b' ');
        assert!(verified_manifest(&config, &changed, signature.as_bytes()).is_err());
        assert!(verified_manifest(&config, &bytes, b"unsigned").is_err());
        config.public_key = minisign::KeyPair::generate_unencrypted_keypair()
            .unwrap()
            .pk
            .to_base64();
        assert!(verified_manifest(&config, &bytes, signature.as_bytes()).is_err());
    }

    /// Preserve shared files and refuse an incomplete activation journal.
    /// Giữ file shared và chặn journal kích hoạt chưa hoàn tất.
    #[test]
    fn atomic_switch_and_crash_journal() {
        let temp = tempfile::tempdir().unwrap();
        let config = policy(temp.path());
        for version in ["v1.1.0", "v1.2.0"] {
            fs::create_dir_all(temp.path().join("releases").join(version)).unwrap();
        }
        fs::create_dir(temp.path().join("shared")).unwrap();
        fs::write(temp.path().join("shared/keep"), b"persistent").unwrap();
        let from = temp.path().join("releases/v1.1.0");
        let to = temp.path().join("releases/v1.2.0");
        switch(&config, "current", &from).unwrap();
        assert_eq!(release_link(&config, "current").unwrap(), from);
        switch(&config, "current", &to).unwrap();
        assert_eq!(release_link(&config, "current").unwrap(), to);
        assert_eq!(
            fs::read(temp.path().join("shared/keep")).unwrap(),
            b"persistent"
        );
        let mut state = Journal {
            phase: "switched".into(),
            from,
            to,
            services: vec!["webshop.service".into()],
        };
        journal(&config, &state).unwrap();
        assert!(check_journal(&config).is_err());
        state.phase = "complete".into();
        journal(&config, &state).unwrap();
        check_journal(&config).unwrap();
        switch(&config, "current", &temp.path().join("shared")).unwrap();
        assert!(release_link(&config, "current").is_err());
    }

    /// Confirm the readiness contract against an isolated loopback HTTP listener.
    /// Xác minh hợp đồng readiness bằng HTTP loopback độc lập.
    #[tokio::test]
    async fn readiness_checks_version_and_database() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let mut config = policy(Path::new("/unused"));
        config.readiness_url =
            format!("http://{}/api/health/ready", listener.local_addr().unwrap());
        let server = tokio::spawn(async move {
            // A different version and a DB failure must be retried before the valid response.
            for body in [
                r#"{"status":"ready","version":"0.0.0","application":"Webshop","database":{"status":"connected"}}"#,
                r#"{"status":"ready","version":"1.2.0","application":"Webshop","database":{"status":"unavailable"}}"#,
                r#"{"status":"ready","version":"1.2.0","application":"Webshop","database":{"status":"connected"}}"#,
            ] {
                let (mut socket, _) = listener.accept().await.unwrap();
                let mut request = [0; 4096];
                let _ = socket.read(&mut request).await.unwrap();
                let response = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                    body.len(),
                    body
                );
                socket.write_all(response.as_bytes()).await.unwrap();
                socket.shutdown().await.unwrap();
            }
        });
        readiness(&config, &Version::new(1, 2, 0)).await.unwrap();
        server.await.unwrap();
    }

    /// An advisory lock blocks a second mutating operation until the first exits.
    /// Khóa advisory chặn thao tác ghi thứ hai cho đến khi thao tác đầu thoát.
    #[test]
    fn operation_lock_is_exclusive() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("lock");
        let first = File::create(&path).unwrap();
        let second = File::open(&path).unwrap();
        first.try_lock_exclusive().unwrap();
        assert!(second.try_lock_exclusive().is_err());
        FileExt::unlock(&first).unwrap();
        second.try_lock_exclusive().unwrap();
    }
}
