//! Dispatch CLI commands to application services.
//! Phân phối lệnh CLI đến service của ứng dụng.

use crate::cli::command::CliCommand;

/// Dispatch CLI commands to their handlers.
/// Phân phối command CLI tới handler tương ứng.
pub async fn dispatch(command: CliCommand) {
    match command {
        CliCommand::Server => {
            println!("Server command is not implemented yet.");
        }

        CliCommand::Migrate => {
            if let Err(error) = crate::cli::commands::migrate::execute().await {
                eprintln!("Migration failed: {error}");
                std::process::exit(1);
            }
        }

        CliCommand::InstallBin { force } => {
            if let Err(error) = crate::cli::commands::install_bin::execute(force) {
                eprintln!("Binary installation failed: {error}");
                std::process::exit(1);
            }
        }

        CliCommand::Status => {
            if let Err(error) = crate::cli::commands::status::execute().await {
                eprintln!("Status check failed: {error}");
                std::process::exit(1);
            }
        }

        CliCommand::Version => {
            crate::cli::commands::version::execute();
        }
        CliCommand::WordpressImport {
            host,
            port,
            database,
            user,
            prefix,
            source_system,
            batch_size,
            mappings,
            role_maps,
            source_users_table,
            dry_run,
            confirm,
        } => {
            if let Err(error) = crate::cli::commands::wordpress_import::execute(
                host,
                port,
                database,
                user,
                prefix,
                source_system,
                batch_size,
                mappings,
                role_maps,
                source_users_table,
                dry_run,
                confirm,
            )
            .await
            {
                eprintln!("WordPress import failed: {error}");
                std::process::exit(1);
            }
        }
    }
}
