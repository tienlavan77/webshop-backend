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
        CliCommand::Wp {
            module,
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
            if let Some(module) = module {
                if let Err(error) = crate::cli::commands::wordpress_migration::execute(
                    host,
                    port,
                    database,
                    user,
                    prefix,
                    source_system,
                    batch_size,
                    module,
                )
                .await
                {
                    eprintln!("WordPress migration preflight failed: {error}");
                    std::process::exit(1);
                }
                return;
            }
            if let Some((posts, postmeta)) = article_mapping_tables(&mappings) {
                let source_users = source_users_table
                    .clone()
                    .or_else(|| user_mapping_table(&mappings))
                    .ok_or("article import requires a users mapping or --source-users-table")
                    .unwrap_or_default();
                if source_users.is_empty() {
                    eprintln!("WordPress article import failed: missing source users table");
                    std::process::exit(1);
                }
                if let Err(error) = crate::cli::commands::wordpress_articles::execute(
                    host,
                    port,
                    database,
                    user,
                    prefix,
                    source_system,
                    source_users,
                    posts,
                    postmeta,
                    batch_size,
                    dry_run,
                    confirm,
                )
                .await
                {
                    eprintln!("WordPress import failed: {error}");
                    std::process::exit(1);
                }
                return;
            }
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

/// Detect content mappings and return source post/postmeta tables.
/// Nhận diện mapping nội dung và trả về bảng posts/postmeta nguồn.
fn article_mapping_tables(mappings: &[String]) -> Option<(String, Option<String>)> {
    let posts = mappings.iter().find_map(|mapping| {
        let (source, rest) = mapping.split_once(':')?;
        (rest == "posts->content_items").then(|| source.to_owned())
    })?;
    let postmeta = mappings.iter().find_map(|mapping| {
        let (source, rest) = mapping.split_once(':')?;
        (rest == "postmeta->content_metadata").then(|| source.to_owned())
    });
    Some((posts, postmeta))
}

/// Find the users source table from the unified mapping list.
/// Tìm bảng users nguồn trong danh sách mapping thống nhất.
fn user_mapping_table(mappings: &[String]) -> Option<String> {
    mappings.iter().find_map(|mapping| {
        let (source, rest) = mapping.split_once(':')?;
        (rest == "users->users").then(|| source.to_owned())
    })
}
