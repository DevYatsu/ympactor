mod commands;

use std::path::PathBuf;

use clap::Parser;
use commands::{Cli, Commands};

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("debug")).init();
    let _ = rustls::crypto::ring::default_provider().install_default();
    let cli = Cli::parse();
    plume_core::secrets::enable();
    if let Err(e) = plume_store::end_replaced_sessions() {
        log::warn!("Failed to end the sessions of the old device identity: {e}");
    }

    match cli.command {
        Commands::Sign(args) => commands::sign::execute(args).await?,
        Commands::MachO(args) => commands::macho::execute(args).await?,
        Commands::Account(args) => commands::account::execute(args).await?,
        Commands::Device(args) => commands::device::execute(args).await?,
    }

    Ok(())
}

pub fn get_data_path() -> PathBuf {
    plume_store::data_folder()
}
