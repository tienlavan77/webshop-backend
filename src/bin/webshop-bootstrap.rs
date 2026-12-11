//! Bootstrap CLI: signed downloads and a read-only verification mode.
//! CLI bootstrap: tải gói đã ký và chế độ chỉ kiểm tra.
use clap::{Parser, Subcommand};
use webshop::cli::commands::bootstrap_install::{self, BootstrapArgs};
/// First-install command line. / CLI cài đặt ban đầu.
#[derive(Debug, Parser)]
#[command(name = "webshop-bootstrap", version)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}
/// Bootstrap operations. / Thao tác bootstrap.
#[derive(Debug, Subcommand)]
enum Command {
    Install(BootstrapArgs),
}
/// Run the shared signed installer and preserve non-zero failure status.
/// Chạy installer đã ký dùng chung và giữ exit code lỗi.
#[tokio::main]
async fn main() {
    let Cli {
        command: Command::Install(args),
    } = Cli::parse();
    if let Err(error) = bootstrap_install::execute(args).await {
        eprintln!("Bootstrap failed: {error:?}");
        std::process::exit(1);
    }
}
