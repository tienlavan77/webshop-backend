//! Dispatch CLI commands to application services.
//! Phân phối lệnh CLI đến service của ứng dụng.

use crate::cli::command::CliCommand;

/// Dispatch CLI commands to their handlers.
/// Phân phối command CLI tới handler tương ứng.
pub async fn dispatch(command: CliCommand) {
    match command {
        CliCommand::Settings(args) => {
            if let Err(error) = crate::cli::commands::settings::execute(args).await {
                eprintln!("Settings failed: {error:?}");
                std::process::exit(1);
            }
        }
        CliCommand::Coupons(args) => {
            if let Err(error) = crate::cli::commands::coupons::execute(args).await {
                eprintln!("Coupons failed: {error:?}");
                std::process::exit(1);
            }
        }
        CliCommand::Media(args) => {
            if let Err(error) = crate::cli::commands::media::execute(args).await {
                eprintln!("Media repair failed: {error:?}");
                std::process::exit(1);
            }
        }
        CliCommand::Content(args) => {
            if let Err(error) = crate::cli::commands::content::execute(args).await {
                eprintln!("Content command failed: {error:?}");
                std::process::exit(1);
            }
        }
        CliCommand::Release(args) => {
            if let Err(error) = crate::cli::commands::release::execute(args).await {
                eprintln!("Release failed: {error:?}");
                std::process::exit(1);
            }
        }
        CliCommand::Install(args) => {
            if let Err(error) = crate::cli::commands::install::execute(args).await {
                eprintln!("Install failed: {error:?}");
                std::process::exit(1);
            }
        }
        CliCommand::Update(args) => {
            if let Err(error) = crate::cli::commands::update::execute(args).await {
                eprintln!("Update failed: {error:?}");
                std::process::exit(1);
            }
        }
        CliCommand::Server => {
            println!("Server command is not implemented yet.");
        }

        CliCommand::Migrate {
            command: Some(crate::cli::command::MigrateCommand::Mapping(args)),
        } => {
            if let Err(error) = crate::cli::commands::migration_mapping::execute(args).await {
                eprintln!("Mapping inspection failed: {error}");
                std::process::exit(1);
            }
        }
        CliCommand::Migrate {
            command: Some(crate::cli::command::MigrateCommand::Add(args)),
        } => {
            if let Err(error) = crate::cli::commands::migration_config::execute(args).await {
                eprintln!("Migration source configuration failed: {error:?}");
                std::process::exit(1);
            }
        }
        CliCommand::Migrate {
            command: Some(crate::cli::command::MigrateCommand::All(args)),
        } => {
            if let Err(error) = crate::cli::commands::migration_all::execute(args).await {
                eprintln!("Migration all failed: {error}");
                std::process::exit(1);
            }
        }
        CliCommand::Migrate { command: None } => {
            if let Err(error) = crate::cli::commands::migrate::execute().await {
                eprintln!("Migration failed: {error}");
                std::process::exit(1);
            }
        }

        CliCommand::InstallBin {
            force,
            system,
            install_root,
        } => {
            if let Err(error) =
                crate::cli::commands::install_bin::execute(force, system, install_root)
            {
                eprintln!("Binary installation failed: {error:?}");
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
        CliCommand::Wp {
            location,
            action,
            module,
            confirm,
            host,
            port,
            database,
            user,
            prefix,
        } => {
            let module = module.or(action).unwrap_or_default();
            if let Err(error) = crate::cli::commands::wordpress_migration::execute(
                location, host, port, database, user, prefix, module, confirm,
            )
            .await
            {
                eprintln!("WordPress migration preflight failed: {error}");
                std::process::exit(1);
            }
        }
    }
}
