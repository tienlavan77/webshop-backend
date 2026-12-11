//! Bootstrap entry point for downloading and installing a signed Webshop release.
//! Điểm vào bootstrap để tải và cài bản Webshop đã xác minh.

use clap::{Parser, Subcommand};
use serde::Deserialize;
use std::{
    fs::{self, File},
    io::Write,
    path::PathBuf,
    time::Duration,
};
use webshop::cli::commands::update::{archive, model, runtime};

/// Bootstrap command line. / CLI bootstrap.
#[derive(Debug, Parser)]
#[command(name = "webshop-bootstrap", version)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

/// Supported bootstrap operations. / Các thao tác bootstrap.
#[derive(Debug, Subcommand)]
enum Command {
    /// Install the first verified release. / Cài release đầu tiên đã xác minh.
    Install {
        #[arg(long, default_value = "/home/data/webshop")]
        install_root: std::path::PathBuf,
        #[arg(long)]
        version: Option<String>,
        /// Pinned Minisign public key; never accept a key downloaded with the release.
        #[arg(long)]
        public_key: String,
    },
}

#[derive(Debug, Deserialize)]
struct Release {
    tag_name: String,
    draft: bool,
    prerelease: bool,
    assets: Vec<Asset>,
}
#[derive(Debug, Deserialize)]
struct Asset {
    name: String,
    url: String,
}

/// Download one uniquely named GitHub release asset through the verified updater transport.
/// Tải một asset GitHub duy nhất qua transport đã giới hạn của updater.
async fn asset(
    client: &reqwest::Client,
    release: &Release,
    name: &str,
    limit: u64,
) -> Result<Vec<u8>, String> {
    let found: Vec<_> = release
        .assets
        .iter()
        .filter(|item| item.name == name)
        .collect();
    if found.len() != 1 {
        return Err(format!("release must contain exactly one {name}"));
    }
    let mut output = Vec::new();
    runtime::download(client, &found[0].url, limit, &mut output)
        .await
        .map_err(|e| format!("{e:?}"))?;
    Ok(output)
}

/// Install the signed first release into an isolated release root.
/// Cài release đầu tiên đã ký vào root release cô lập.
async fn install_release(
    root: PathBuf,
    version: Option<String>,
    public_key: String,
) -> Result<(), String> {
    webshop::cli::commands::deployment::require_root().map_err(|error| format!("{error:?}"))?;
    if !root.is_absolute() || root == PathBuf::from("/") {
        return Err("install root must be a safe absolute path".into());
    }
    let client = reqwest::Client::builder()
        .user_agent("webshop-bootstrap")
        .https_only(true)
        .timeout(Duration::from_secs(300))
        .build()
        .map_err(|_| "cannot initialize HTTPS client")?;
    let selector = version
        .map(|v| format!("tags/v{v}"))
        .unwrap_or_else(|| "latest".into());
    let release_url = format!(
        "https://api.github.com/repos/{}/releases/{selector}",
        model::REPOSITORY
    );
    let mut release_bytes = Vec::new();
    runtime::download(&client, &release_url, 2 * 1024 * 1024, &mut release_bytes)
        .await
        .map_err(|e| format!("{e:?}"))?;
    let release: Release =
        serde_json::from_slice(&release_bytes).map_err(|_| "invalid GitHub release response")?;
    if release.draft || release.prerelease {
        return Err("draft/prerelease release is not allowed".into());
    }
    let target = model::target().map_err(|e| format!("{e:?}"))?;
    let manifest_name = format!("release-manifest-{target}.json");
    let manifest_bytes = asset(&client, &release, &manifest_name, 1024 * 1024).await?;
    let signature = asset(
        &client,
        &release,
        &format!("{manifest_name}.minisig"),
        16384,
    )
    .await?;
    let config = model::Config {
        install_root: root.clone(),
        env_file: root.join("shared/bootstrap.env"),
        public_key,
        services: vec!["webshop.service".into()],
        readiness_url: "http://127.0.0.1:1/api/health/ready".into(),
    };
    let manifest = runtime::verified_manifest(&config, &manifest_bytes, &signature)
        .map_err(|e| format!("{e:?}"))?;
    if release.tag_name != format!("v{}", manifest.version) {
        return Err("release tag and signed version differ".into());
    }
    let archive_bytes = asset(
        &client,
        &release,
        &manifest.artifact.name,
        manifest.artifact.size,
    )
    .await?;
    let staging = tempfile::tempdir_in(
        root.parent()
            .unwrap_or_else(|| std::path::Path::new("/tmp")),
    )
    .map_err(|_| "cannot create staging directory")?;
    let archive_path = staging.path().join("release.tar.gz");
    File::create(&archive_path)
        .and_then(|mut file| {
            file.write_all(&archive_bytes)?;
            file.sync_all()
        })
        .map_err(|_| "cannot write release archive")?;
    let payload = staging.path().join("payload");
    fs::create_dir_all(&payload).map_err(|_| "cannot create payload")?;
    archive::extract(&archive_path, &payload, &manifest).map_err(|e| format!("{e:?}"))?;
    fs::create_dir_all(root.join("releases")).map_err(|_| "cannot create releases directory")?;
    fs::create_dir_all(root.join("sites")).map_err(|_| "cannot create sites directory")?;
    fs::create_dir_all(root.join("shared")).map_err(|_| "cannot create shared directory")?;
    fs::create_dir_all(root.join("backups")).map_err(|_| "cannot create backups directory")?;
    let destination = root.join("releases").join(format!("v{}", manifest.version));
    if destination.exists() {
        return Err("release destination already exists".into());
    }
    fs::write(payload.join("release-manifest.json"), &manifest_bytes)
        .map_err(|_| "cannot store manifest")?;
    fs::write(payload.join("release-manifest.json.minisig"), &signature)
        .map_err(|_| "cannot store signature")?;
    fs::rename(&payload, &destination).map_err(|_| "cannot activate release directory")?;
    #[cfg(unix)]
    {
        let current_tmp = root.join(".current-bootstrap");
        let _ = fs::remove_file(&current_tmp);
        std::os::unix::fs::symlink(&destination, &current_tmp)
            .map_err(|_| "cannot create current symlink")?;
        fs::rename(current_tmp, root.join("current"))
            .map_err(|_| "cannot activate current symlink")?;
        let cli_link = PathBuf::from("/usr/local/bin/webshop");
        if cli_link.exists()
            && !fs::symlink_metadata(&cli_link)
                .map_err(|_| "cannot inspect CLI link")?
                .file_type()
                .is_symlink()
        {
            return Err("/usr/local/bin/webshop exists and is not a symlink".into());
        }
        let _ = fs::remove_file(&cli_link);
        std::os::unix::fs::symlink(root.join("current/bin/webshop"), cli_link)
            .map_err(|_| "cannot install webshop CLI link")?;
    }
    println!(
        "Installed signed Webshop {} at {}",
        manifest.version,
        destination.display()
    );
    Ok(())
}

/// Run bootstrap without accepting unsigned artifacts.
/// Chạy bootstrap nhưng không chấp nhận artifact chưa ký.
fn main() {
    let cli = Cli::parse();
    match cli.command {
        Command::Install {
            install_root,
            version,
            public_key,
        } => {
            if let Err(error) = tokio::runtime::Runtime::new()
                .expect("runtime")
                .block_on(install_release(install_root, version, public_key))
            {
                eprintln!("Bootstrap install failed: {error}");
                std::process::exit(1);
            }
        }
    }
}
