//! Interactive first-site installation: MariaDB provisioning, migrations and admin setup.
//! Cài website đầu tiên: tạo MariaDB, migration và quản trị viên.

mod database;

use crate::{
    cli::commands::{
        deployment::{self, Site},
        update::model::invalid,
    },
    infrastructure::database::profile::SiteProfile,
};
use clap::Args;
use std::{collections::BTreeMap, fs, path::PathBuf};

/// Site installation options. / Tùy chọn cài một website.
#[derive(Debug, Args)]
pub struct InstallArgs {
    /// Site slug used for paths and the systemd unit. / Slug site dùng cho đường dẫn và service.
    #[arg(long)]
    pub site: String,
    /// MariaDB Unix socket. / Unix socket MariaDB.
    #[arg(long, default_value = "/run/mysqld/mysqld.sock")]
    pub socket: PathBuf,
    /// Installation root. / Root cài đặt.
    #[arg(long, default_value = "/home/data/webshop")]
    pub install_root: PathBuf,
    /// Validate only; do not create database, files or service. / Chỉ kiểm tra.
    #[arg(long)]
    pub check: bool,
}

/// Execute a first-site install with root-only provisioning and an explicit confirmation.
/// Thực hiện cài site với quyền root, tạo tài nguyên và xác nhận rõ ràng.
pub async fn execute(args: InstallArgs) -> Result<(), crate::shared::error::AppError> {
    deployment::require_root()?;
    deployment::validate_root(&args.install_root)?;
    deployment::validate_identifier(&args.site, 24, true)?;
    if !args.check && !args.install_root.exists() {
        fs::create_dir_all(&args.install_root)?;
    }
    let _operation_lock = if args.check {
        None
    } else {
        Some(deployment::lock(&args.install_root)?)
    };
    if !args.check && !args.install_root.join("current").exists() {
        return Err(invalid(
            "No current verified release found; run webshop-bootstrap install first",
        ));
    }
    if args.install_root.join("sites").join(&args.site).exists() {
        return Err(invalid(
            "Site directory already exists; refusing to overwrite an existing installation",
        ));
    }
    let database = deployment::prompt("Database name", &format!("webshop_{}", args.site))?;
    let db_user = deployment::prompt("Database user", &format!("webshop_{}", args.site))?;
    let db_password = deployment::password("Database password")?;
    let profile_text = deployment::prompt("Website type (blog/shop)", "shop")?;
    let profile = match profile_text.as_str() {
        "blog" => SiteProfile::Blog,
        "shop" => SiteProfile::Shop,
        _ => return Err(invalid("Website type must be blog or shop")),
    };
    let name = deployment::prompt("Website name", &args.site)?;
    let url = deployment::prompt("Website URL", "https://example.invalid")?;
    let port: u16 = deployment::prompt("Backend port", "3300")?
        .parse()
        .map_err(|_| invalid("Backend port must be valid"))?;
    let admin_username = deployment::prompt("Admin username", "admin")?;
    let admin_email = deployment::prompt("Admin email", "admin@example.invalid")?;
    let admin_password = deployment::password("Admin password")?;
    let first_name = deployment::prompt("Admin first name", "")?;
    let last_name = deployment::prompt("Admin last name", "")?;
    deployment::validate_identifier(&admin_username, 100, false)?;
    if !admin_email.contains('@') || admin_email.len() > 191 {
        return Err(invalid("Admin email is invalid"));
    }
    let site = Site {
        slug: args.site.clone(),
        profile,
        port,
        database,
        db_user,
        name,
        url,
        first_name,
        last_name,
        admin_username,
        admin_email,
        phase: "provisioning".into(),
        install_id: uuid::Uuid::new_v4().to_string(),
    };
    if args.check {
        println!("Install preflight passed for site {}.", site.slug);
        return Ok(());
    }
    let dir = args.install_root.join("sites").join(&site.slug);
    fs::create_dir_all(args.install_root.join("sites"))?;
    fs::create_dir_all(&dir)?;
    let service_user = format!("webshop-{}", site.slug);
    deployment::command(
        "/usr/sbin/useradd",
        &[
            "--system",
            "--user-group",
            "--home-dir",
            dir.to_str().ok_or_else(|| invalid("Invalid site path"))?,
            "--no-create-home",
            &service_user,
        ],
    )
    .await
    .map_err(|_| invalid("Cannot create the site service user; no service was installed"))?;
    let root = database::root(&args.socket).await?;
    database::check_available(&root, &site.database, &site.db_user).await?;
    database::create_database(&root, &site).await?;
    database::create_user(&root, &site, &db_password).await?;
    database::grant(&root, &site).await?;
    let url_db = database::database_url(&site.database, &site.db_user, &db_password, 3306)?;
    let mut values = BTreeMap::new();
    values.insert("APP_ENV".into(), "production".into());
    values.insert("APP_HOST".into(), "127.0.0.1".into());
    values.insert("APP_PORT".into(), port.to_string());
    values.insert("DATABASE_URL".into(), url_db);
    values.insert(
        "WEBSHOP_ENV_FILE".into(),
        args.install_root
            .join("sites")
            .join(&site.slug)
            .join("webshop.env")
            .display()
            .to_string(),
    );
    values.insert("AUTH_JWT_SECRET".into(), deployment::secret());
    values.insert("AUTH_JWT_ISSUER".into(), format!("webshop:{}", site.slug));
    values.insert(
        "AUTH_JWT_AUDIENCE".into(),
        format!("webshop:{}:api", site.slug),
    );
    deployment::write(
        &dir.join("webshop.env"),
        deployment::encode_env(&values)?.as_bytes(),
        0o640,
    )?;
    let pool = database::connect(values.get("DATABASE_URL").unwrap()).await?;
    database::migrate(&pool, site.profile).await?;
    database::create_admin(&pool, &site, &admin_password).await?;
    let mut complete = site.clone();
    complete.phase = "complete".into();
    deployment::write(
        &dir.join("site.toml"),
        toml::to_string_pretty(&complete)
            .map_err(|_| invalid("Cannot encode site registry"))?
            .as_bytes(),
        0o640,
    )?;
    let uploads = dir.join("uploads");
    fs::create_dir_all(&uploads)?;
    deployment::command(
        "/usr/bin/chown",
        &[
            &format!("root:{service_user}"),
            dir.join("webshop.env")
                .to_str()
                .ok_or_else(|| invalid("Invalid environment path"))?,
        ],
    )
    .await?;
    deployment::command(
        "/usr/bin/chown",
        &[
            &format!("{service_user}:{service_user}"),
            uploads
                .to_str()
                .ok_or_else(|| invalid("Invalid uploads path"))?,
        ],
    )
    .await?;
    let unit_path = format!("/etc/systemd/system/webshop-{}.service", site.slug);
    let unit = format!(
        "[Unit]\nDescription=Webshop site {}\nAfter=network-online.target mariadb.service\nWants=network-online.target\n\n[Service]\nType=simple\nUser={}\nGroup={}\nEnvironmentFile={}\nExecStart={}/current/bin/webshop-server\nWorkingDirectory={}\nRestart=on-failure\nRestartSec=5\nRequiresMountsFor={}\nNoNewPrivileges=true\nPrivateTmp=true\n\n[Install]\nWantedBy=multi-user.target\n",
        site.slug,
        service_user,
        service_user,
        dir.join("webshop.env").display(),
        args.install_root.display(),
        dir.display(),
        args.install_root.display()
    );
    deployment::write(std::path::Path::new(&unit_path), unit.as_bytes(), 0o644)?;
    deployment::command("/usr/bin/systemctl", &["daemon-reload"]).await?;
    deployment::command(
        "/usr/bin/systemctl",
        &["enable", &format!("webshop-{}.service", site.slug)],
    )
    .await?;
    deployment::command(
        "/usr/bin/systemctl",
        &["start", &format!("webshop-{}.service", site.slug)],
    )
    .await?;
    println!("Site {} installed and service started.", site.slug);
    Ok(())
}
