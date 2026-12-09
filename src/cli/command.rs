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
    #[command(name = "wp", alias = "wordpress-import")]
    Wp {
        /// Run a migration preflight for one module.
        #[arg(long)]
        module: Option<String>,
        #[arg(long, default_value = "127.0.0.1")]
        host: String,
        #[arg(long, default_value_t = 3306)]
        port: u16,
        #[arg(long)]
        database: String,
        #[arg(long)]
        user: String,
        #[arg(long, default_value = "wp_")]
        prefix: String,
        /// Stable source identifier stored in legacy mappings.
        #[arg(long, default_value = "wordpress_main")]
        source_system: String,
        /// Rows read per page; the entire import is committed atomically.
        #[arg(long, default_value_t = 500)]
        batch_size: u32,
        /// Explicit role mapping, e.g. administrator=admin or subscriber=user; '-' grants nothing.
        #[arg(long = "role-map")]
        role_maps: Vec<String>,
        /// Source users table used only for ID mapping in a metadata-only import.
        #[arg(long)]
        source_users_table: Option<String>,
        #[arg(long = "map", value_name = "SOURCE:TYPE->TARGET")]
        mappings: Vec<String>,
        #[arg(long)]
        dry_run: bool,
        #[arg(long)]
        confirm: bool,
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
        let cli =
            Cli::try_parse_from(["webshop", "wp", "--database", "wp_db", "--user", "wp_user"])
                .unwrap();
        assert!(matches!(cli.command, Some(CliCommand::Wp { .. })));
    }

    /// Preserve the previous long command as a compatibility alias.
    /// Giữ lệnh dài cũ làm alias tương thích.
    #[test]
    fn parse_wordpress_import_alias() {
        let cli = Cli::try_parse_from([
            "webshop",
            "wordpress-import",
            "--database",
            "wp_db",
            "--user",
            "wp_user",
        ])
        .unwrap();
        assert!(matches!(cli.command, Some(CliCommand::Wp { .. })));
    }
}
