//! Webshop CLI arguments and explicit database import selections.
//! Khai báo CLI Webshop và lựa chọn bảng nhập dữ liệu tường minh.

use clap::{Parser, Subcommand};

/// Webshop command-line interface.
#[derive(Debug, Parser)]
#[command(name = "webshop", version, about = "Webshop application CLI")]
pub struct Cli {
    #[command(subcommand)]
    pub command: Option<CliCommand>,
}

/// Supported standalone CLI commands.
#[derive(Debug, Subcommand)]
pub enum CliCommand {
    /// Read and configure reviewed shop settings in the selected database.
    Settings(crate::cli::commands::settings::SettingsArgs),
    /// Manage coupon definitions and lifecycle.
    Coupons(crate::cli::commands::coupons::CouponArgs),
    /// Download imported media files into the selected site's uploads storage.
    Media(crate::cli::commands::media::MediaArgs),
    /// Inspect B4 content design-system resources.
    Content(crate::cli::commands::content::ContentArgs),
    /// Start the HTTP server.
    Server,

    /// Run schema migrations or configure/import a WordPress source.
    Migrate {
        #[command(subcommand)]
        command: Option<MigrateCommand>,
    },

    /// Register a user binary or the production command. / Đăng ký binary user hoặc production.
    InstallBin {
        /// Replace an existing installation.
        #[arg(long, conflicts_with = "system")]
        force: bool,
        /// Register /usr/local/bin/webshop against the signed current release (sudo required).
        #[arg(long)]
        system: bool,
        /// Installation root; otherwise infer it from the running release binary.
        #[arg(long, requires = "system")]
        install_root: Option<std::path::PathBuf>,
    },

    /// Install one website and its isolated database. / Cài một website với database riêng.
    Install(crate::cli::commands::install::InstallArgs),

    /// Display application and database status.
    Status,

    /// Display application version.
    Version,

    /// Update a signed VPS release. / Cập nhật bản phát hành đã ký trên VPS.
    Update(crate::cli::commands::update::UpdateArgs),

    /// Build, sign, verify and publish a release. / Build, ký, kiểm tra và phát hành.
    Release(crate::cli::commands::release::ReleaseArgs),

    /// Run the WordPress migration commands.
    /// Chạy các lệnh migration dữ liệu WordPress.
    #[command(name = "wp")]
    Wp {
        #[command(flatten)]
        location: crate::cli::commands::migration_config::ConfigLocation,
        /// Run users, media, terms or post/page pipelines through positional shorthand.
        #[arg(value_name = "ACTION", value_parser = ["users", "media", "terms", "posts", "products", "product-terms", "product-images"])]
        action: Option<String>,
        /// Run a migration preflight for one module.
        #[arg(long, conflicts_with = "action", required_unless_present = "action")]
        module: Option<String>,
        /// Commit the selected module after all safety checks pass.
        #[arg(long)]
        confirm: bool,
        #[arg(long)]
        host: Option<String>,
        #[arg(long)]
        port: Option<u16>,
        #[arg(long)]
        database: Option<String>,
        #[arg(long)]
        user: Option<String>,
        #[arg(long)]
        prefix: Option<String>,
    },
}

/// Schema migration remains the default; subcommands configure or import WordPress data.
/// Giữ migrate tạo schema; migrate add chỉ lưu kết nối nguồn.
#[derive(Debug, Subcommand)]
pub enum MigrateCommand {
    /// Inspect release-bound WordPress mapping policies and table/column coverage.
    Mapping(crate::cli::commands::migration_mapping::MappingArgs),
    /// Inspect WordPress tables and run supported importers in dependency order.
    All(crate::cli::commands::migration_all::AllArgs),
    Add(crate::cli::commands::migration_config::AddSourceArgs),
}

/// Parse command-line arguments.
pub fn parse() -> Cli {
    Cli::parse()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Require signing paths and publication notes before starting a release pipeline.
    /// Bắt buộc đường dẫn khóa và ghi chú trước khi phát hành.
    #[test]
    fn parse_release_command() {
        let base = [
            "webshop",
            "release",
            "--key",
            "/private/key",
            "--public-key",
            "/private/key.pub",
        ];
        assert!(matches!(
            Cli::try_parse_from(base).unwrap().command,
            Some(CliCommand::Release(_))
        ));
        let mut publish = base.to_vec();
        publish.push("--publish");
        assert!(Cli::try_parse_from(&publish).is_err());
        publish.extend(["--notes", "releases/notes.md"]);
        assert!(Cli::try_parse_from(publish).is_ok());
        assert!(Cli::try_parse_from(["webshop", "release"]).is_err());
    }

    /// Parse production registration without allowing force to overwrite another installation.
    /// Phân tích đăng ký production và chặn force ghi đè bản cài khác.
    #[test]
    fn parse_system_bin_registration() {
        assert!(matches!(
            Cli::try_parse_from(["webshop", "install-bin", "--system"])
                .unwrap()
                .command,
            Some(CliCommand::InstallBin {
                system: true,
                force: false,
                ..
            })
        ));
        assert!(Cli::try_parse_from(["webshop", "install-bin", "--system", "--force"]).is_err());
        assert!(
            Cli::try_parse_from(["webshop", "install-bin", "--install-root", "/tmp/site"]).is_err()
        );
        assert!(
            Cli::try_parse_from([
                "webshop",
                "install-bin",
                "--system",
                "--install-root",
                "/tmp/site"
            ])
            .is_ok()
        );
    }

    /// Parse update modes and reject ambiguous update actions.
    /// Phân tích chế độ update và chặn thao tác cập nhật mâu thuẫn.
    #[test]
    fn parse_update_modes() {
        for flags in [
            vec![],
            vec!["--check"],
            vec!["--dry-run"],
            vec!["--rollback"],
            vec!["--version", "1.2.0"],
        ] {
            let mut args = vec!["webshop", "update"];
            args.extend(flags);
            assert!(matches!(
                Cli::try_parse_from(args).unwrap().command,
                Some(CliCommand::Update(_))
            ));
        }
        for flags in [
            ["--check", "--dry-run"],
            ["--check", "--rollback"],
            ["--dry-run", "--rollback"],
        ] {
            assert!(Cli::try_parse_from(["webshop", "update", flags[0], flags[1]]).is_err());
        }
        assert!(
            Cli::try_parse_from(["webshop", "update", "--rollback", "--version", "1.2.0"]).is_err()
        );
    }

    /// Parse the first-site installer without accepting credentials in argv.
    /// Kiểm tra installer site đầu tiên và không nhận credential qua argv.
    #[test]
    fn parse_install_command() {
        let cli =
            Cli::try_parse_from(["webshop", "install", "--site", "shop-a", "--check"]).unwrap();
        assert!(
            matches!(cli.command, Some(CliCommand::Install(args)) if args.site == "shop-a" && args.check)
        );
        assert!(
            Cli::try_parse_from([
                "webshop",
                "install",
                "--site",
                "shop-a",
                "--db-password",
                "secret"
            ])
            .is_err()
        );
    }

    /// Keep bare CLI invocation available for help output.
    #[test]
    fn parse_without_command() {
        let cli = Cli::try_parse_from(["webshop"]).unwrap();

        assert!(cli.command.is_none());
    }

    /// Parse the explicit server command.
    #[test]
    fn parse_server_command() {
        let cli = Cli::try_parse_from(["webshop", "server"]).unwrap();

        assert!(matches!(cli.command, Some(CliCommand::Server)));
    }

    /// Preserve bare schema migration syntax alongside nested data commands.
    #[test]
    fn parse_migrate_command() {
        let cli = Cli::try_parse_from(["webshop", "migrate"]).unwrap();

        assert!(matches!(
            cli.command,
            Some(CliCommand::Migrate { command: None })
        ));
    }

    /// Parse the application status command.
    #[test]
    fn parse_status_command() {
        let cli = Cli::try_parse_from(["webshop", "status"]).unwrap();

        assert!(matches!(cli.command, Some(CliCommand::Status)));
    }

    /// Parse the standalone version command.
    #[test]
    fn parse_version_command() {
        let cli = Cli::try_parse_from(["webshop", "version"]).unwrap();

        assert!(matches!(cli.command, Some(CliCommand::Version)));
    }

    /// Parse the short WordPress migration command.
    /// Kiểm tra cú pháp lệnh migration WordPress rút gọn.
    #[test]
    fn parse_wp_command() {
        let cli = Cli::try_parse_from([
            "webshop",
            "wp",
            "--module",
            "users",
            "--database",
            "wp_db",
            "--user",
            "wp_user",
        ])
        .unwrap();
        assert!(matches!(cli.command, Some(CliCommand::Wp { .. })));
    }
    /// Permit source credentials to come from dotenv without requiring CLI duplication.
    /// Cho phép lấy cấu hình nguồn từ dotenv, không bắt nhập lặp qua CLI.
    #[test]
    fn wp_source_options_are_optional() {
        let cli = Cli::try_parse_from(["webshop", "wp", "--module", "media"]).unwrap();
        assert!(matches!(
            cli.command,
            Some(CliCommand::Wp {
                host: None,
                port: None,
                database: None,
                user: None,
                prefix: None,
                confirm: false,
                ..
            })
        ));
    }

    /// Reject removed legacy commands and options before connecting to a database.
    /// Từ chối lệnh và tùy chọn legacy trước khi kết nối database.
    #[test]
    fn reject_legacy_wordpress_commands() {
        assert!(Cli::try_parse_from(["webshop", "wordpress-import"]).is_err());
        for flag in [
            "--map",
            "--role-map",
            "--source-users-table",
            "--dry-run",
            "--batch-size",
            "--source-system",
        ] {
            assert!(
                Cli::try_parse_from([
                    "webshop",
                    "wp",
                    "--module",
                    "users",
                    "--database",
                    "wp_db",
                    "--user",
                    "wp_user",
                    flag
                ])
                .is_err(),
                "legacy flag accepted: {flag}"
            );
        }
        assert!(
            Cli::try_parse_from([
                "webshop",
                "wp",
                "--module",
                "users",
                "--database",
                "wp_db",
                "--user",
                "wp_user",
                "--confirm"
            ])
            .is_ok()
        );
        assert!(
            Cli::try_parse_from(["webshop", "wp", "--database", "wp_db", "--user", "wp_user"])
                .is_err()
        );
    }
}
