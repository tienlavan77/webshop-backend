//! Recoverable site setup with private credentials and readiness-gated completion.
//! Cài site có checkpoint, credentials riêng và chỉ hoàn tất sau readiness.

pub(crate) mod database;
use super::{
    deployment::{self, Deployment, Site},
    update::{
        model::{Config, invalid},
        runtime,
    },
};
use crate::{infrastructure::database::profile::SiteProfile, shared::error::AppError};
use clap::Args;
use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
};

/// Interactive install options. / Tùy chọn install tương tác.
#[derive(Debug, Args)]
pub struct InstallArgs {
    #[arg(long)]
    pub site: String,
    /// Explicit MariaDB socket; otherwise discover the local MariaDB client socket.
    #[arg(long)]
    pub socket: Option<PathBuf>,
    #[arg(long, default_value = ".")]
    pub install_root: PathBuf,
    #[arg(long, conflicts_with = "resume")]
    pub check: bool,
    /// Continue a saved installation. / Tiếp tục lần cài đã lưu.
    #[arg(long)]
    pub resume: bool,
}

/// Validate every field used by SQL, service units and profile rows.
/// Kiểm tra dữ liệu dùng cho SQL, service và profile.
pub fn validate(site: &Site) -> Result<(), AppError> {
    deployment::validate_identifier(&site.slug, 24, true)?;
    deployment::validate_identifier(&site.database, 64, false)?;
    deployment::validate_identifier(&site.db_user, 32, false)?;
    if site.port == 0
        || site.name.trim().is_empty()
        || site.name.len() > 255
        || site.admin_username.trim().is_empty()
        || site.admin_username.len() > 100
        || site.admin_username.chars().any(char::is_control)
        || !site.admin_email.contains('@')
        || site.admin_email.len() > 191
        || site.first_name.chars().count() > 100
        || site.last_name.chars().count() > 100
    {
        return Err(invalid("Invalid port, site name or administrator details"));
    }
    let url = url::Url::parse(&site.url).map_err(|_| invalid("Invalid website URL"))?;
    if !matches!(url.scheme(), "https" | "http")
        || url.host_str().is_none()
        || !url.username().is_empty()
        || url.password().is_some()
    {
        return Err(invalid("Website URL must be HTTP(S) without credentials"));
    }
    Ok(())
}

/// Collect non-secret input before provisioning. / Hỏi thông tin không bí mật trước provisioning.
fn collect(slug: &str) -> Result<Site, AppError> {
    let default = format!("webshop_{}", slug.replace('-', "_"));
    let database = deployment::prompt("Database name", &default)?;
    let db_user = deployment::prompt("Database user", &default)?;
    let profile = match deployment::prompt("Website type (blog/shop)", "shop")?.as_str() {
        "blog" => SiteProfile::Blog,
        "shop" => SiteProfile::Shop,
        _ => return Err(invalid("Choose blog or shop")),
    };
    Ok(Site {
        slug: slug.into(),
        profile,
        database,
        db_user,
        port: deployment::prompt("Backend port", "3300")?
            .parse()
            .map_err(|_| invalid("Invalid port"))?,
        name: deployment::prompt("Website name", slug)?,
        url: deployment::prompt("Website URL", "")?,
        first_name: deployment::prompt("Admin first name", "")?,
        last_name: deployment::prompt("Admin last name", "")?,
        admin_username: deployment::prompt("Admin username", "admin")?,
        admin_email: deployment::prompt("Admin email", "")?,
        phase: "prepared".into(),
        install_id: uuid::Uuid::new_v4().to_string(),
    })
}

/// Build isolated runtime values without exposing credentials in process arguments.
/// Tạo cấu hình riêng không lộ credentials qua argv.
pub fn environment(
    root: &Path,
    site: &Site,
    password: &str,
    port: u16,
) -> Result<BTreeMap<String, String>, AppError> {
    let values = BTreeMap::from([
        ("APP_ENV".into(), "production".into()),
        ("APP_HOST".into(), "127.0.0.1".into()),
        ("APP_PORT".into(), site.port.to_string()),
        (
            "DATABASE_URL".into(),
            database::database_url(&site.database, &site.db_user, password, port)?,
        ),
        ("AUTH_JWT_SECRET".into(), deployment::secret()),
        ("AUTH_JWT_ISSUER".into(), format!("webshop:{}", site.slug)),
        (
            "AUTH_JWT_AUDIENCE".into(),
            format!("webshop:{}:api", site.slug),
        ),
        ("SITE_PROFILE".into(), site.profile.as_str().into()),
        ("WEBSHOP_INSTALL_ID".into(), site.install_id.clone()),
        (
            "UPLOADS_DIR".into(),
            root.join("sites")
                .join(&site.slug)
                .join("uploads")
                .display()
                .to_string(),
        ),
    ]);
    crate::config::Settings::from_values(&values)
        .map_err(|_| invalid("Generated settings failed validation"))?;
    Ok(values)
}

/// Save a non-secret phase only after its operation completed.
/// Lưu phase không bí mật sau khi thao tác hoàn thành.
fn phase(dir: &Path, site: &mut Site, value: &str) -> Result<(), AppError> {
    site.phase = value.into();
    deployment::checkpoint(dir, site)
}

/// Install through explicit root socket, persisted secrets, resumable phases and readiness.
/// Cài qua root socket, lưu secrets trước DDL, checkpoint tiếp tục và readiness.
pub async fn execute(mut args: InstallArgs) -> Result<(), AppError> {
    args.install_root = fs::canonicalize(&args.install_root)?;
    deployment::require_root()?;
    deployment::validate_root(&args.install_root)?;
    deployment::validate_identifier(&args.site, 24, true)?;
    let deploy = Deployment::load(&args.install_root.join("bootstrap.toml"))?;
    if deploy.install_root != args.install_root {
        return Err(invalid("Bootstrap root mismatch"));
    }
    let base = Config {
        install_root: deploy.install_root.clone(),
        env_file: PathBuf::new(),
        public_key: deploy.public_key.clone(),
        services: vec![],
        readiness_url: String::new(),
    };
    let release = runtime::release_link(&base, "current")?;
    let manifest = runtime::installed(&base, &release)?;
    if manifest.version.to_string() != env!("CARGO_PKG_VERSION") {
        if !args.resume {
            return Err(invalid("Use CLI from the current installed release"));
        }
        let executable = fs::canonicalize(std::env::current_exe()?)?;
        let helper_root = executable
            .parent()
            .and_then(Path::parent)
            .ok_or_else(|| invalid("Cannot locate signed resume helper release"))?;
        let helper = runtime::installed(&base, helper_root)?;
        if executable != helper_root.join("bin/webshop")
            || helper.version.to_string() != env!("CARGO_PKG_VERSION")
            || helper.version <= manifest.version
            || helper.version.major != manifest.version.major
            || helper.migrations != manifest.migrations
        {
            return Err(invalid(
                "Resume helper must be a newer signed release with identical migration inventory; current release remains unchanged",
            ));
        }
    }
    let _lock = if args.check {
        None
    } else {
        Some(deployment::lock(&args.install_root)?)
    };
    runtime::check_journal(&base)?;
    let dir = deploy.site_dir(&args.site)?;
    let socket = database::discover_socket(args.socket.as_deref()).await?;
    let root = database::root(&socket).await?;
    let (mut site, values) = if args.resume {
        runtime::trusted_path(&dir.join("site.toml"))?;
        let site: Site = toml::from_str(
            std::str::from_utf8(&runtime::read_bounded(&dir.join("site.toml"), 65536)?)
                .map_err(|_| invalid("Invalid checkpoint encoding"))?,
        )
        .map_err(|_| invalid("Invalid site checkpoint"))?;
        validate(&site)?;
        if site.slug != args.site {
            return Err(invalid("Site checkpoint mismatch"));
        }
        if site.phase == "complete" {
            println!("Site {} already installed.", site.slug);
            return Ok(());
        }
        runtime::trusted_path(&dir.join("webshop.env"))?;
        let values = deployment::read_env(&dir.join("webshop.env"))?;
        if values.get("WEBSHOP_INSTALL_ID") != Some(&site.install_id) {
            return Err(invalid("Saved credentials belong to another installation"));
        }
        (site, values)
    } else {
        if fs::symlink_metadata(&dir).is_ok() {
            return Err(invalid(
                "Site exists; use --resume for an interrupted install",
            ));
        }
        let site = collect(&args.site)?;
        validate(&site)?;
        database::check_available(&root, &site.database, &site.db_user).await?;
        for other in deploy.sites()? {
            if other.port == site.port
                || other.database == site.database
                || other.db_user == site.db_user
            {
                return Err(invalid(
                    "Site port/database/DB user conflicts with registry",
                ));
            }
        }
        let listener = std::net::TcpListener::bind(("127.0.0.1", site.port))
            .map_err(|_| invalid("Backend port already in use"))?;
        drop(listener);
        if args.check {
            println!(
                "Preflight passed: socket, DB/user collisions, profile and port checked. No writes."
            );
            return Ok(());
        }
        let db_port: u16 = sqlx::query_scalar("SELECT @@port").fetch_one(&root).await?;
        let values = environment(
            &args.install_root,
            &site,
            &deployment::password("Database password")?,
            db_port,
        )?;
        println!(
            "Site {} ({}) | {} | DB {} | user {} | port {}",
            site.slug,
            site.profile.as_str(),
            site.url,
            site.database,
            site.db_user,
            site.port
        );
        if deployment::prompt("Create site? type yes", "no")? != "yes" {
            return Err(invalid("Cancelled; no resources created"));
        }
        deployment::directory(&dir, 0o755)?;
        deployment::write(
            &dir.join("webshop.env"),
            deployment::encode_env(&values)?.as_bytes(),
            0o600,
        )?;
        deployment::checkpoint(&dir, &site)?;
        (site, values)
    };
    crate::config::Settings::from_values(&values)
        .map_err(|_| invalid("Invalid saved runtime settings"))?;
    let url = values
        .get("DATABASE_URL")
        .ok_or_else(|| invalid("Missing saved DATABASE_URL"))?;
    let parsed = url::Url::parse(url).map_err(|_| invalid("Invalid saved DB URL"))?;
    if parsed.host_str() != Some("127.0.0.1") || parsed.path() != format!("/{}", site.database) {
        return Err(invalid("Saved DB URL differs from checkpoint"));
    }
    let password = percent_encoding::percent_decode_str(
        parsed
            .password()
            .ok_or_else(|| invalid("Missing DB password"))?,
    )
    .decode_utf8()
    .map_err(|_| invalid("Invalid DB password encoding"))?
    .into_owned();
    if matches!(site.phase.as_str(), "prepared" | "creating_database") {
        let count: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM information_schema.schemata WHERE schema_name=?",
        )
        .bind(&site.database)
        .fetch_one(&root)
        .await?;
        if count != 0 {
            return Err(invalid(
                "CREATE DATABASE was interrupted with existing schema; ownership is ambiguous. Preserve checkpoint for manual recovery; nothing overwritten",
            ));
        }
        phase(&dir, &mut site, "creating_database")?;
        database::create_database(&root, &site).await?;
        phase(&dir, &mut site, "database_created")?;
    }
    if matches!(site.phase.as_str(), "database_created" | "creating_user") {
        let count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM mysql.user WHERE User=?")
            .bind(&site.db_user)
            .fetch_one(&root)
            .await?;
        if count != 0 {
            return Err(invalid(
                "CREATE USER was interrupted; existing account is not adopted. Preserve checkpoint for manual recovery",
            ));
        }
        phase(&dir, &mut site, "creating_user")?;
        database::create_user(&root, &site, &password).await?;
        phase(&dir, &mut site, "user_created")?;
    }
    if site.phase == "user_created" {
        database::grant(&root, &site).await?;
        phase(&dir, &mut site, "granted")?;
    }
    let pool = database::connect(url).await?;
    if site.phase == "granted" {
        database::migrate(&pool, site.profile).await?;
        phase(&dir, &mut site, "migrated")?;
    }
    if site.phase == "migrated" {
        let marker: Option<String> = sqlx::query_scalar(
            "SELECT CAST(JSON_UNQUOTE(data) AS CHAR CHARACTER SET utf8mb4) FROM settings WHERE `key`='installation.id'",
        )
        .fetch_optional(&pool)
        .await?;
        let admin_password = if marker.as_deref() == Some(&site.install_id) {
            String::new()
        } else {
            deployment::password("Admin password")?
        };
        database::create_admin(&pool, &site, &admin_password).await?;
        phase(&dir, &mut site, "admin_created")?;
    }
    if !matches!(site.phase.as_str(), "admin_created" | "service_created") {
        return Err(invalid(
            "Unknown checkpoint; automatic continuation blocked",
        ));
    }
    setup_service(&args.install_root, &dir, &site).await?;
    phase(&dir, &mut site, "service_created")?;
    let policy = deploy.policy(&site)?;
    runtime::verify_database(&policy, &manifest).await?;
    deployment::command("/usr/bin/systemctl", &["start", &policy.services[0]]).await?;
    if let Err(error) = runtime::readiness(&policy, &manifest.version).await {
        deployment::command("/usr/bin/systemctl", &["stop", &policy.services[0]]).await?;
        return Err(error);
    }
    if let Err(error) = runtime::sync_cli_alias(
        &crate::cli::commands::update::model::Config {
            install_root: args.install_root.clone(),
            env_file: dir.join("webshop.env"),
            public_key: String::new(),
            services: vec![],
            readiness_url: String::new(),
        },
        &args.install_root.join("current"),
    ) {
        // Do not leave a healthy service running when the stable CLI registration
        // could not be completed; the checkpoint remains resumable.
        let _ = deployment::command("/usr/bin/systemctl", &["stop", &policy.services[0]]).await;
        return Err(error);
    }
    deployment::command("/usr/bin/systemctl", &["enable", &policy.services[0]]).await?;
    phase(&dir, &mut site, "complete")?;
    pool.close().await;
    root.close().await;
    println!(
        "Site {} installed; readiness/version/database confirmed.",
        site.slug
    );
    Ok(())
}

/// Prepare operator-owned site files, service-group access and a root-owned systemd unit.
/// Tạo lặp an toàn site user, uploads và unit thuộc root.
async fn setup_service(root: &Path, dir: &Path, site: &Site) -> Result<(), AppError> {
    use std::os::unix::fs::MetadataExt;
    let operator = fs::metadata(root)?.uid();
    for path in [dir.to_owned(), dir.join("site.toml")] {
        deployment::inherit_owner(&path, root)?;
    }
    let user = format!("webshop-{}", site.slug);
    let result = tokio::process::Command::new("/usr/bin/getent")
        .args(["passwd", &user])
        .output()
        .await?;
    if result.status.success() {
        let text = String::from_utf8_lossy(&result.stdout);
        let fields: Vec<_> = text.trim().split(':').collect();
        if fields.len() != 7
            || fields[2] == "0"
            || fields[5] != dir.to_string_lossy()
            || fields[6] != "/usr/sbin/nologin"
        {
            return Err(invalid(
                "Existing service user has different home/shell; not adopted",
            ));
        }
    } else {
        deployment::command(
            "/usr/sbin/useradd",
            &[
                "--system",
                "--user-group",
                "--shell",
                "/usr/sbin/nologin",
                "--home-dir",
                dir.to_str().ok_or_else(|| invalid("Invalid path"))?,
                "--no-create-home",
                &user,
            ],
        )
        .await?;
    }
    deployment::directory(&dir.join("backups"), 0o700)?;
    deployment::inherit_owner(&dir.join("backups"), root)?;
    let uploads = dir.join("uploads");
    if !uploads.exists() {
        deployment::directory(&uploads, 0o750)?;
    }
    if !fs::symlink_metadata(&uploads)?.is_dir() {
        return Err(invalid("Uploads must be a real directory"));
    }
    deployment::command(
        "/usr/bin/chown",
        &[
            &format!("{operator}:{user}"),
            dir.join("webshop.env")
                .to_str()
                .ok_or_else(|| invalid("Invalid path"))?,
        ],
    )
    .await?;
    deployment::command(
        "/usr/bin/chmod",
        &[
            "0640",
            dir.join("webshop.env")
                .to_str()
                .ok_or_else(|| invalid("Invalid path"))?,
        ],
    )
    .await?;
    deployment::command(
        "/usr/bin/chown",
        &[
            &format!("{operator}:{user}"),
            uploads.to_str().ok_or_else(|| invalid("Invalid path"))?,
        ],
    )
    .await?;
    deployment::command(
        "/usr/bin/chmod",
        &[
            "2770",
            uploads.to_str().ok_or_else(|| invalid("Invalid path"))?,
        ],
    )
    .await?;
    let unit = deployment::service_unit(root, site)?;
    let path = PathBuf::from(format!("/etc/systemd/system/webshop-{}.service", site.slug));
    if fs::symlink_metadata(&path).is_ok() {
        runtime::trusted_path(&path)?;
        if fs::read_to_string(&path)? != unit {
            return Err(invalid(
                "A different systemd unit exists; refusing overwrite",
            ));
        }
    } else {
        deployment::write(&path, unit.as_bytes(), 0o644)?;
    }
    deployment::command("/usr/bin/systemctl", &["daemon-reload"]).await
}

#[cfg(test)]
mod tests {
    use super::*;
    /// A fixture never includes a real credential. / Fixture không chứa credentials thật.
    pub(crate) fn fixture() -> Site {
        Site {
            slug: "shop-a".into(),
            profile: SiteProfile::Shop,
            port: 3301,
            database: "shop_a".into(),
            db_user: "shop_a".into(),
            name: "Example".into(),
            url: "https://example.test".into(),
            first_name: "First".into(),
            last_name: "Last".into(),
            admin_username: "admin".into(),
            admin_email: "admin@example.test".into(),
            phase: "prepared".into(),
            install_id: uuid::Uuid::new_v4().to_string(),
        }
    }
    /// Validate names, URL and port before writes. / Kiểm tra tên, URL và port trước khi ghi.
    #[test]
    fn validate_rejects_injection_and_invalid_config() {
        let site = fixture();
        validate(&site).unwrap();
        for database in ["mysql;DROP DATABASE mysql", "../db", "", "db%"] {
            let mut bad = site.clone();
            bad.database = database.into();
            assert!(validate(&bad).is_err());
        }
        let mut bad = site.clone();
        bad.port = 0;
        assert!(validate(&bad).is_err());
        bad = site;
        bad.url = "https://user:pass@example.test".into();
        assert!(validate(&bad).is_err());
    }
    /// Generated dotenv isolates credentials and systemd receives only its path.
    /// Dotenv cô lập credentials; systemd chỉ nhận đường dẫn file.
    #[test]
    fn config_and_unit_preserve_site_boundaries() {
        let site = fixture();
        let root = Path::new("/home/data/webshop");
        let first = environment(root, &site, "Password$@:#%\\'\"Unicodeé", 3306).unwrap();
        let mut other = site.clone();
        other.slug = "blog-b".into();
        other.database = "blog_b".into();
        other.db_user = "blog_b".into();
        let second = environment(root, &other, "otherpassword", 3306).unwrap();
        assert_ne!(first["AUTH_JWT_SECRET"], second["AUTH_JWT_SECRET"]);
        assert_ne!(first["AUTH_JWT_AUDIENCE"], second["AUTH_JWT_AUDIENCE"]);
        let encoded = deployment::encode_env(&first).unwrap();
        let decoded: BTreeMap<_, _> = dotenvy::from_read_iter(encoded.as_bytes())
            .map(Result::unwrap)
            .collect();
        assert_eq!(decoded, first);
        let unit = deployment::service_unit(root, &site).unwrap();
        assert!(!unit.contains("EnvironmentFile="));
        assert!(!unit.contains("DATABASE_URL"));
        assert!(
            unit.contains(
                "Environment=WEBSHOP_ENV_FILE=/home/data/webshop/sites/shop-a/webshop.env"
            )
        );
        assert!(unit.contains("User=webshop-shop-a"));
        assert!(unit.contains("RequiresMountsFor=/home/data/webshop\n\n[Service]"));
    }
}
