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
    /// Start the HTTP server.
    Server,

    /// Run pending database migrations.
    Migrate,

    /// Install this executable in the current user's ~/.local/bin.
    InstallBin {
        /// Replace an existing installation.
        #[arg(long)]
        force: bool,
    },

    /// Display application and database status.
    Status,

    /// Display application version.
    Version,

    /// Run the WordPress migration commands.
    /// Chạy các lệnh migration dữ liệu WordPress.
    #[command(name = "wp")]
    Wp {
        /// Run a migration preflight for one module.
        #[arg(long)]
        module: String,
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

/// Parse command-line arguments.
pub fn parse() -> Cli {
    Cli::parse()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_without_command() {
        let cli = Cli::try_parse_from(["webshop"]).unwrap();

        assert!(cli.command.is_none());
    }

    #[test]
    fn parse_server_command() {
        let cli = Cli::try_parse_from(["webshop", "server"]).unwrap();

        assert!(matches!(cli.command, Some(CliCommand::Server)));
    }

    #[test]
    fn parse_migrate_command() {
        let cli = Cli::try_parse_from(["webshop", "migrate"]).unwrap();

        assert!(matches!(cli.command, Some(CliCommand::Migrate)));
    }

    #[test]
    fn parse_status_command() {
        let cli = Cli::try_parse_from(["webshop", "status"]).unwrap();

        assert!(matches!(cli.command, Some(CliCommand::Status)));
    }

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
