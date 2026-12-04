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
    /// Manage projects.
    Project {
        #[command(subcommand)]
        command: ProjectCommand,
    },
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

    /// Import explicitly mapped tables from WordPress.
    WordpressImport {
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
        #[arg(long = "map", value_name = "SOURCE:TYPE->TARGET")]
        mappings: Vec<String>,
        #[arg(long)]
        dry_run: bool,
        #[arg(long)]
        confirm: bool,
    },
}

#[derive(Debug, Subcommand)]
pub enum ProjectCommand {
    /// Create a project and its local Webshop metadata file.
    Create {
        #[arg(long)]
        name: Option<String>,
        #[arg(long)]
        slug: Option<String>,
        #[arg(long = "root-path")]
        root_path: Option<String>,
        #[arg(long = "git-repository-url")]
        git_repository_url: Option<String>,
        #[arg(long)]
        description: Option<String>,
        #[arg(long)]
        language: Option<String>,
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

    #[test]
    fn parse_project_create_command() {
        let cli = Cli::try_parse_from([
            "webshop",
            "project",
            "create",
            "--name",
            "Demo",
            "--root-path",
            "/tmp/demo",
        ])
        .unwrap();

        assert!(matches!(cli.command, Some(CliCommand::Project { .. })));
    }
}
