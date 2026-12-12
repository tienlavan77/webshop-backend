//! Migration source configuration: select site dotenv, test read-only WordPress access and save secrets atomically.
//! Cấu hình nguồn migration: chọn env của site, kiểm tra WordPress và lưu password nguyên tử.
use super::{deployment, update::model::invalid};
use crate::{
    config::environment::Environment,
    modules::migration::source::{WordPressSource, WordPressSourceConfig},
    shared::error::AppError,
};
use clap::Args;
use fs2::FileExt;
use std::{
    collections::{BTreeMap, BTreeSet},
    fs::{self, File},
    io::Write,
    path::{Path, PathBuf},
};

/// Select exactly one runtime configuration file instead of mixing another site's environment.
/// Chọn đúng file env; không ghép cấu hình giữa nhiều site.
#[derive(Debug, Args, Default)]
pub struct ConfigLocation {
    #[arg(long, conflicts_with = "site")]
    pub env_file: Option<PathBuf>,
    #[arg(long)]
    pub site: Option<String>,
}
impl ConfigLocation {
    /// Resolve explicit env, site `.env` (legacy `webshop.env` fallback), process selector, then project `.env`.
    /// Resolve đường dẫn trước khi đọc/ghi; không đổi file cấu hình hệ thống khác.
    pub fn resolve(&self) -> Result<PathBuf, AppError> {
        let path = if let Some(path) = &self.env_file {
            path.clone()
        } else if let Some(site) = &self.site {
            deployment::validate_identifier(site, 24, true)?;
            let directory = std::env::current_dir()?.join("sites").join(site);
            let dot_env = directory.join(".env");
            let legacy = directory.join("webshop.env");
            if dot_env.exists() { dot_env } else { legacy }
        } else if let Some(path) = std::env::var_os("WEBSHOP_ENV_FILE") {
            PathBuf::from(path)
        } else if Path::new("webshop.env").exists() {
            PathBuf::from("webshop.env")
        } else if Path::new("sites").is_dir() {
            let mut candidates = Vec::new();
            for entry in fs::read_dir("sites")? {
                let entry = entry?;
                if entry.file_type()?.is_dir() {
                    let directory = entry.path();
                    let dot_env = directory.join(".env");
                    let legacy = directory.join("webshop.env");
                    if dot_env.is_file() {
                        candidates.push(dot_env);
                    } else if legacy.is_file() {
                        candidates.push(legacy);
                    }
                }
            }
            if candidates.len() != 1 {
                return Err(invalid(
                    "Select --site NAME or --env-file PATH; cannot choose one production site automatically",
                ));
            }
            candidates.remove(0)
        } else {
            PathBuf::from(".env")
        };
        Ok(if path.is_absolute() {
            path
        } else {
            std::env::current_dir()?.join(path)
        })
    }
}

/// Identify the selected file's environment without requiring a site for development.
/// Reject missing runtime files and ambiguous production fallback before collecting credentials.
fn selected_environment(
    path: &Path,
    location: &ConfigLocation,
    values: &BTreeMap<String, String>,
) -> Result<Environment, AppError> {
    if !path.is_file() {
        return Err(invalid(
            "Selected runtime environment file does not exist; development uses the project .env, installed sites use their existing webshop.env",
        ));
    }
    let installed = location.site.is_some()
        || path.file_name().is_some_and(|name| name == "webshop.env")
        || values.contains_key("WEBSHOP_INSTALL_ID");
    let environment = match values.get("APP_ENV") {
        Some(value) => Environment::parse(value)
            .map_err(|_| invalid("Invalid APP_ENV in selected environment file; expected development, production or test"))?,
        None if installed => return Err(invalid("Installed runtime configuration must declare APP_ENV; environment unchanged")),
        None => Environment::Development,
    };
    if environment == Environment::Production
        && path.file_name().is_some_and(|name| name == ".env")
        && location.env_file.is_none()
        && location.site.is_none()
        && std::env::var_os("WEBSHOP_ENV_FILE").is_none()
    {
        return Err(invalid(
            "Production .env requires explicit --env-file PATH; installed sites use --site NAME or webshop.env",
        ));
    }
    if !values
        .get("DATABASE_URL")
        .is_some_and(|value| !value.trim().is_empty())
    {
        return Err(invalid(
            "Selected runtime configuration is missing target DATABASE_URL; no source settings saved",
        ));
    }
    Ok(environment)
}

/// Source configuration wizard; passwords are never accepted through command-line arguments.
/// Wizard nhập nguồn; password nhập ẩn, không ghi vào argv/history.
#[derive(Debug, Args)]
pub struct AddSourceArgs {
    #[command(flatten)]
    pub location: ConfigLocation,
    #[arg(long,default_value="wordpress",value_parser=["wordpress","wp"])]
    pub source_type: String,
    #[arg(long)]
    pub host: Option<String>,
    #[arg(long)]
    pub port: Option<u16>,
    #[arg(long)]
    pub database: Option<String>,
    #[arg(long)]
    pub user: Option<String>,
    #[arg(long)]
    pub prefix: Option<String>,
}

/// Parse dotenv without exporting credentials or allowing duplicate-key ambiguity.
/// Đọc dotenv độc lập; chặn key trùng và không in secret trong lỗi parser.
pub fn read(path: &Path) -> Result<BTreeMap<String, String>, AppError> {
    if !path.exists() {
        return Ok(BTreeMap::new());
    }
    let mut values = BTreeMap::new();
    for item in dotenvy::from_path_iter(path)
        .map_err(|_| invalid("Cannot read selected environment file"))?
    {
        let (key, value) = item
            .map_err(|_| invalid("Invalid dotenv syntax in selected file; credentials redacted"))?;
        if values.insert(key, value).is_some() {
            return Err(invalid(
                "Duplicate environment key; resolve duplicates before configuring migration",
            ));
        }
    }
    Ok(values)
}

/// Merge only source keys while retaining all unrelated lines, comments, target settings and literal secrets.
/// Chỉ sửa WP_*; giữ dòng env khác nguyên vẹn và escape dollar bằng encoder đã kiểm thử.
fn merge(original: &str, source: &BTreeMap<String, String>) -> Result<String, AppError> {
    let parsed = dotenvy::from_read_iter(original.as_bytes());
    let mut seen = BTreeSet::new();
    for item in parsed {
        let (key, _) =
            item.map_err(|_| invalid("Invalid dotenv syntax; configuration unchanged"))?;
        if !seen.insert(key) {
            return Err(invalid(
                "Duplicate environment key; configuration unchanged",
            ));
        }
    }
    let mut output = String::new();
    for line in original.lines() {
        let trimmed = line
            .trim_start()
            .strip_prefix("export ")
            .unwrap_or(line.trim_start());
        let key = trimmed.split_once('=').map(|(key, _)| key.trim());
        if key.is_some_and(|key| source.contains_key(key)) {
            continue;
        }
        output.push_str(line);
        output.push('\n');
    }
    let encoded = deployment::encode_env(source)?;
    output.push_str("\n# WordPress migration source. Do not source this file as a shell script.\n");
    for line in encoded.lines().filter(|line| !line.starts_with('#')) {
        output.push_str(line);
        output.push('\n');
    }
    // Reparse to catch multiline edits or expansion altering unrelated dotenv values before saving.
    let before: BTreeMap<_, _> = dotenvy::from_read_iter(original.as_bytes())
        .collect::<Result<_, _>>()
        .map_err(|_| invalid("Invalid original dotenv"))?;
    let after: BTreeMap<_, _> = dotenvy::from_read_iter(output.as_bytes())
        .collect::<Result<_, _>>()
        .map_err(|_| invalid("Cannot safely encode source configuration"))?;
    if before
        .iter()
        .any(|(key, value)| !source.contains_key(key) && after.get(key) != Some(value))
        || source
            .iter()
            .any(|(key, value)| after.get(key) != Some(value))
    {
        return Err(invalid(
            "Dotenv round-trip changed a value; configuration unchanged",
        ));
    }
    Ok(output)
}

/// Atomically persist validated credentials under an exclusive directory-scoped lock, preserving service read access.
/// Ghi file mode 0600/0640; giữ owner/group để service production tiếp tục đọc được.
fn save(path: &Path, original: &[u8], source: &BTreeMap<String, String>) -> Result<(), AppError> {
    use std::os::unix::fs::{MetadataExt, PermissionsExt, chown};
    let parent = path.parent().ok_or_else(|| invalid("Missing env parent"))?;
    let metadata = fs::symlink_metadata(path).ok();
    if metadata.as_ref().is_some_and(|m| !m.is_file()) {
        return Err(invalid(
            "Environment path must be a regular file, not a symlink",
        ));
    }
    let current = if metadata.is_some() {
        fs::read(path)?
    } else {
        Vec::new()
    };
    if current != original {
        return Err(invalid(
            "Environment changed while configuring source; retry without overwriting it",
        ));
    }
    let text = std::str::from_utf8(original).map_err(|_| invalid("Environment must be UTF-8"))?;
    let merged = merge(text, source)?;
    let mut temp = tempfile::NamedTempFile::new_in(parent)?;
    let mode = if metadata.as_ref().is_some_and(|m| m.mode() & 0o040 != 0) {
        0o640
    } else {
        0o600
    };
    temp.as_file()
        .set_permissions(fs::Permissions::from_mode(mode))?;
    if let Some(metadata) = metadata {
        let current = fs::metadata("/proc/self")?.uid();
        let staged = temp.as_file().metadata()?;
        if current != 0 && current != metadata.uid() {
            return Err(invalid("Run as the environment file owner or use sudo"));
        }
        // Avoid a redundant chown; unprivileged operators may not belong to
        // the service group even though they own the environment file.
        if staged.uid() != metadata.uid() || staged.gid() != metadata.gid() {
            chown(temp.path(), Some(metadata.uid()), Some(metadata.gid())).map_err(|error| {
                invalid(format!(
                    "Cannot preserve environment owner/group for {}: {error}. Run sudo with the production CLI and the same --site or --env-file. Original configuration preserved; no rows imported",
                    path.display()
                ))
            })?;
        }
    }
    temp.write_all(merged.as_bytes())?;
    temp.as_file().sync_all()?;
    temp.persist(path).map_err(|e| AppError::from(e.error))?;
    File::open(parent)?.sync_all()?;
    Ok(())
}

/// Collect one field with an existing/default value; CLI options bypass only nonsecret prompts.
/// Nhập trường không bí mật; mặc định dùng cấu hình nguồn hiện có.
fn field(
    option: Option<String>,
    values: &BTreeMap<String, String>,
    key: &str,
    label: &str,
    default: &str,
) -> Result<String, AppError> {
    let value = if let Some(value) = option {
        value
    } else {
        deployment::prompt(
            label,
            values.get(key).map(String::as_str).unwrap_or(default),
        )?
    };
    if value.is_empty() || value.chars().any(char::is_control) {
        return Err(invalid(format!("Invalid {label}")));
    }
    Ok(value)
}

/// Verify read-only WordPress source tables before saving; never run target migrations or import rows.
/// Chỉ lưu khi kết nối và schema nguồn hợp lệ; không ghi dữ liệu vào nguồn/đích.
pub async fn execute(args: AddSourceArgs) -> Result<(), AppError> {
    let path = args.location.resolve()?;
    if args.location.site.is_some() && !path.is_file() {
        return Err(invalid(
            "Site environment does not exist; install the site before adding its migration source",
        ));
    }
    let parent = path
        .parent()
        .ok_or_else(|| invalid("Missing environment parent"))?;
    if !parent.is_dir() {
        return Err(invalid(
            "Environment directory does not exist; select an existing site or project root",
        ));
    }
    let lock_path = parent.join(".migration-source.lock");
    if fs::symlink_metadata(&lock_path).is_ok_and(|m| !m.is_file()) {
        return Err(invalid("Unsafe migration source lock"));
    }
    let lock = fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(lock_path)?;
    lock.try_lock_exclusive()
        .map_err(|_| invalid("Another source configuration is running"))?;
    if fs::symlink_metadata(&path).is_ok_and(|m| !m.is_file()) {
        return Err(invalid("Environment must be a regular file"));
    }
    let original = if path.exists() {
        fs::read(&path)?
    } else {
        Vec::new()
    };
    let values = read(&path)?;
    let environment = selected_environment(&path, &args.location, &values)?;
    println!(
        "Source type: WordPress. Runtime: {environment}. Config: {}",
        path.display()
    );
    let host = field(args.host, &values, "WP_HOST", "Source host", "127.0.0.1")?;
    let port = field(
        args.port.map(|v| v.to_string()),
        &values,
        "WP_PORT",
        "Source port",
        "3306",
    )?
    .parse::<u16>()
    .ok()
    .filter(|p| *p > 0)
    .ok_or_else(|| invalid("Source port must be 1..65535"))?;
    let database = field(args.database, &values, "WP_DATABASE", "Source database", "")?;
    let user = field(args.user, &values, "WP_USER", "Source database user", "")?;
    let prefix = field(
        args.prefix,
        &values,
        "WP_TABLE_PREFIX",
        "WordPress table prefix",
        "wp_",
    )?;
    let entered = rpassword::prompt_password(if values.contains_key("WP_PASSWORD") {
        "Source password (Enter keeps saved password): "
    } else {
        "Source password: "
    })?;
    let password = if entered.is_empty() {
        values.get("WP_PASSWORD").cloned().unwrap_or_default()
    } else {
        entered
    };
    if password.contains(['\n', '\r', '\0']) {
        return Err(invalid("Password cannot contain newline or NUL"));
    }
    let source = WordPressSource::connect(WordPressSourceConfig {
        host: host.clone(),
        port,
        database: database.clone(),
        user: user.clone(),
        password: password.clone(),
        prefix: prefix.clone(),
    })
    .await
    .map_err(|_| {
        invalid("Source connection failed (credentials redacted); environment unchanged")
    })?;
    let valid = async {
        for table in ["users", "usermeta", "posts", "postmeta", "options"] {
            if !source.table_exists(table).await? {
                return Ok::<bool, sqlx::Error>(false);
            }
        }
        Ok(true)
    }
    .await;
    source.pool().close().await;
    if !valid
        .map_err(|_| invalid("Cannot inspect WordPress source schema; environment unchanged"))?
    {
        return Err(invalid(
            "Required WordPress tables are missing; check database/prefix. Environment unchanged",
        ));
    }
    let settings = BTreeMap::from([
        ("WP_HOST".into(), host),
        ("WP_PORT".into(), port.to_string()),
        ("WP_DATABASE".into(), database),
        ("WP_USER".into(), user),
        ("WP_TABLE_PREFIX".into(), prefix),
        ("WP_PASSWORD".into(), password),
    ]);
    save(&path, &original, &settings)?;
    println!(
        "Source connection verified and saved to {}. No rows imported. Run webshop wp --module users with the same --site/--env-file selection for preflight.",
        path.display()
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    /// New nested CLI action preserves bare migrate and prevents passwords leaking through argv.
    /// Kiểm tra cú pháp migrate add và wp dùng chung selector production.
    #[test]
    fn source_cli_contract() {
        use crate::cli::command::{Cli, CliCommand, MigrateCommand};
        use clap::Parser;
        assert!(matches!(
            Cli::try_parse_from(["webshop", "migrate"]).unwrap().command,
            Some(CliCommand::Migrate { command: None })
        ));
        assert!(matches!(
            Cli::try_parse_from(["webshop", "migrate", "add", "--site", "print"])
                .unwrap()
                .command,
            Some(CliCommand::Migrate {
                command: Some(MigrateCommand::Add(_))
            })
        ));
        assert!(
            Cli::try_parse_from(["webshop", "migrate", "add", "--password", "secret"]).is_err()
        );
        assert!(
            Cli::try_parse_from([
                "webshop",
                "migrate",
                "add",
                "--site",
                "print",
                "--env-file",
                "other.env"
            ])
            .is_err()
        );
        assert!(
            Cli::try_parse_from(["webshop", "wp", "--module", "users", "--site", "print"]).is_ok()
        );
    }
    /// Preserve unrelated target secrets/comments and source dollars/quotes through real dotenv parsing.
    /// Kiểm thử round-trip không thay mật khẩu hoặc database đích.
    #[test]
    fn source_env_round_trip() {
        let original = "# target\nDATABASE_URL='mysql://target:secret@localhost/shop'\nAUTH_JWT_SECRET='unchanged'\nWP_PASSWORD='old'\n";
        let values = BTreeMap::from([
            ("WP_PASSWORD".into(), "$Special\\quote'\"#pass$".into()),
            ("WP_DATABASE".into(), "source".into()),
        ]);
        let text = merge(original, &values).unwrap();
        assert!(text.contains("# target\nDATABASE_URL='mysql://target:secret@localhost/shop'"));
        let parsed: BTreeMap<_, _> = dotenvy::from_read_iter(text.as_bytes())
            .collect::<Result<_, _>>()
            .unwrap();
        assert_eq!(parsed["WP_PASSWORD"], values["WP_PASSWORD"]);
        assert!(merge("WP_USER=a\nWP_USER=b\n", &values).is_err());
    }
    /// Save atomically retains service-readable permissions and rejects races/symlinks.
    /// Không ghi đè file đã đổi trong lúc wizard chờ người dùng.
    #[test]
    fn atomic_secret_save() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("webshop.env");
        fs::write(&path, "DATABASE_URL='target'\n").unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o640)).unwrap();
        let original = fs::read(&path).unwrap();
        let values = BTreeMap::from([("WP_PASSWORD".into(), "$source-secret$".into())]);
        save(&path, &original, &values).unwrap();
        assert_eq!(
            fs::metadata(&path).unwrap().permissions().mode() & 0o777,
            0o640
        );
        assert!(save(&path, &original, &values).is_err());
        let link = dir.path().join("linked.env");
        std::os::unix::fs::symlink(&path, &link).unwrap();
        assert!(save(&link, &fs::read(&path).unwrap(), &values).is_err());
    }
    /// Development uses the existing project dotenv and never needs an installed site.
    #[test]
    fn development_environment_without_site() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(".env");
        fs::write(&path, "DATABASE_URL=target\n").unwrap();
        let values = read(&path).unwrap();
        assert_eq!(
            selected_environment(&path, &ConfigLocation::default(), &values).unwrap(),
            Environment::Development
        );
        assert!(
            selected_environment(
                &dir.path().join("missing.env"),
                &ConfigLocation::default(),
                &values
            )
            .is_err()
        );
    }

    /// Site configs declare their environment explicitly; development and production use the same layout.
    #[test]
    fn installed_environment_is_validated() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("webshop.env");
        fs::write(&path, "APP_ENV=production\nDATABASE_URL=target\n").unwrap();
        let location = ConfigLocation {
            site: Some("print".into()),
            env_file: None,
        };
        let mut values = read(&path).unwrap();
        assert_eq!(
            selected_environment(&path, &location, &values).unwrap(),
            Environment::Production
        );
        values.insert("APP_ENV".into(), "development".into());
        assert_eq!(
            selected_environment(&path, &location, &values).unwrap(),
            Environment::Development
        );
        values.remove("APP_ENV");
        assert!(selected_environment(&path, &location, &values).is_err());
        values.insert("APP_ENV".into(), "invalid".into());
        assert!(selected_environment(&path, &location, &values).is_err());
    }

    /// Explicit environment files support production layouts without silently creating empty target config.
    #[test]
    fn explicit_environment_needs_target_database() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(".env");
        fs::write(&path, "APP_ENV=production\nDATABASE_URL=target\n").unwrap();
        let location = ConfigLocation {
            site: None,
            env_file: Some(path.clone()),
        };
        let mut values = read(&path).unwrap();
        assert_eq!(
            selected_environment(&path, &location, &values).unwrap(),
            Environment::Production
        );
        values.remove("DATABASE_URL");
        assert!(selected_environment(&path, &location, &values).is_err());
    }
}
