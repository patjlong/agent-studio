mod chat;
mod evolve;
mod server;
mod store;
mod studio;
mod worker;
use anyhow::Result;
use clap::{Parser, Subcommand};
use std::path::PathBuf;

#[derive(Parser)]
#[command(version, about = "One local system, interchangeable agent harnesses")]
struct Cli {
    #[command(subcommand)]
    command: Commands,
}
#[derive(Subcommand)]
enum Commands {
    Serve {
        #[arg(long)]
        state: PathBuf,
        #[arg(long, default_value_t = 47831)]
        port: u16,
        #[arg(long)]
        ui: PathBuf,
        #[arg(long)]
        auto_improve: bool,
    },
    Worker {
        #[arg(long)]
        config: PathBuf,
        #[arg(long)]
        once: bool,
    },
    Status {
        #[arg(long)]
        config: PathBuf,
    },
    Submit {
        #[arg(long)]
        config: PathBuf,
        #[arg(long)]
        file: PathBuf,
    },
    Evolve {
        #[arg(long)]
        config: PathBuf,
        #[arg(long)]
        request: PathBuf,
    },
}
#[tokio::main]
async fn main() -> Result<()> {
    match Cli::parse().command {
        Commands::Serve {
            state,
            port,
            ui,
            auto_improve,
        } => server::run(state, port, ui, auto_improve).await?,
        Commands::Evolve { config, request } => evolve::run(config, request).await?,
        Commands::Worker { config, once } => worker::run(config, once).await?,
        Commands::Status { config } => {
            let cfg: worker::ClientConfig = worker::read(&config)?;
            worker::endpoint(&cfg.endpoint)?;
            let v: serde_json::Value = worker::client()?
                .get(format!("{}/api/status", cfg.endpoint))
                .bearer_auth(cfg.token)
                .send()
                .await?
                .error_for_status()?
                .json()
                .await?;
            println!("{}", serde_json::to_string_pretty(&v)?);
        }
        Commands::Submit { config, file } => {
            let cfg: worker::ClientConfig = worker::read(&config)?;
            worker::endpoint(&cfg.endpoint)?;
            let body = worker::read(&file)?;
            let v = worker::post(
                &worker::client()?,
                &cfg.endpoint,
                &cfg.token,
                "/api/jobs",
                &body,
            )
            .await?;
            println!("{}", serde_json::to_string_pretty(&v)?);
        }
    }
    Ok(())
}
