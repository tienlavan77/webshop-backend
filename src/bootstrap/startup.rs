//! Server startup and graceful shutdown for the installed site profile.
//! Khởi động server và dừng an toàn theo profile site đã cài.

use tokio::{
    net::TcpListener,
    sync::oneshot,
    time::{Duration, timeout},
};
use tracing_subscriber::EnvFilter;

use crate::{
    app_state::AppState,
    config::Settings,
    infrastructure::database::{create_pool, health::check_database},
    server::router::create_router_for_profile,
};

/// Khởi tạo cấu hình, logging, database và application state.
/// Initialize configuration, logging, database, and application state.
pub async fn initialize() -> Result<(Settings, AppState), Box<dyn std::error::Error>> {
    // Load application settings.
    let settings = Settings::from_env()?;

    // Initialize logging.
    let filter = EnvFilter::try_new(&settings.log_level)?;

    tracing_subscriber::fmt().with_env_filter(filter).init();

    tracing::info!(
        environment = %settings.environment,
        "Webshop configuration loaded"
    );

    // Create database connection pool.
    let database_pool = create_pool(&settings.database).await?;

    // Check database connection.
    check_database(&database_pool).await?;

    tracing::info!(
        max_connections = settings.database.max_connections,
        "MariaDB connection established"
    );

    // Create shared application state.
    let app_state = AppState::new(database_pool, settings.auth.clone());

    Ok((settings, app_state))
}

/// Khởi động HTTP server với application state có sẵn.
/// Start HTTP server with an existing application state.
pub async fn run_server(
    settings: Settings,
    app_state: AppState,
) -> Result<(), Box<dyn std::error::Error>> {
    // Keep database pool for shutdown cleanup.
    let database_pool = app_state.db.clone();

    // Create HTTP router.
    let profile = crate::infrastructure::database::profile::installed_profile(&database_pool)
        .await
        .map_err(|_| std::io::Error::other("Invalid site profile"))?;
    let app = create_router_for_profile(app_state, profile);

    // Initialize TCP listener.
    let address = format!("{}:{}", settings.host, settings.port);
    let listener = TcpListener::bind(&address).await?;

    tracing::info!(
        address = %address,
        "Webshop server started"
    );

    // Run HTTP server.
    let server_result = {
        // Channel used to notify Axum to begin graceful shutdown.
        let (shutdown_tx, shutdown_rx) = oneshot::channel::<()>();

        let server = async move {
            axum::serve(listener, app)
                .with_graceful_shutdown(async {
                    let _ = shutdown_rx.await;
                })
                .await
        };

        tokio::pin!(server);

        tokio::select! {
            // Server exits unexpectedly or encounters an error.
            result = &mut server => {
                Some(result)
            }

            // Receive Ctrl+C or SIGTERM.
            _ = shutdown_signal() => {
                tracing::info!(
                    timeout_seconds = 30,
                    "Starting graceful shutdown"
                );

                // Notify Axum to stop accepting new connections.
                let _ = shutdown_tx.send(());

                // Wait for active requests, up to 30 seconds.
                match timeout(Duration::from_secs(30), &mut server).await {
                    Ok(result) => {
                        tracing::info!("All active HTTP requests completed");
                        Some(result)
                    }

                    Err(_) => {
                        tracing::warn!(
                            "Graceful shutdown timeout reached; stopping server"
                        );

                        None
                    }
                }
            }
        }
    };

    // Close database connection pool.
    tracing::info!("Closing database connection pool...");

    database_pool.close().await;

    tracing::info!("Database connection pool closed");

    // Propagate HTTP server errors after cleanup.
    if let Some(result) = server_result {
        result?;
    }

    tracing::info!("Webshop server stopped");

    Ok(())
}

/// Khởi động Webshop theo chế độ server truyền thống.
/// Start Webshop using the traditional server mode.
pub async fn run() -> Result<(), Box<dyn std::error::Error>> {
    let (settings, app_state) = initialize().await?;

    run_server(settings, app_state).await
}

/// Wait for Ctrl+C or SIGTERM.
async fn shutdown_signal() {
    let ctrl_c = async {
        tokio::signal::ctrl_c()
            .await
            .expect("Failed to install Ctrl+C handler");
    };

    #[cfg(unix)]
    {
        let mut terminate =
            tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())
                .expect("Failed to install SIGTERM handler");

        tokio::select! {
            _ = ctrl_c => {}
            _ = terminate.recv() => {}
        }
    }

    #[cfg(not(unix))]
    {
        ctrl_c.await;
    }

    tracing::info!("Shutdown signal received, shutting down server...");
}
