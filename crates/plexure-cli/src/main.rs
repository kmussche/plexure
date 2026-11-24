use clap::Parser;
use plexure_cli::{Cli, Command, run_ui, web};
use std::net::SocketAddr;
use std::process::ExitCode;

#[tokio::main]
async fn main() -> ExitCode {
    let result = match Cli::parse().command {
        Command::Ui => run_ui().map_err(|e| e.to_string()),
        Command::Web { host, port } => web::serve(SocketAddr::new(host, port))
            .await
            .map_err(|e| e.to_string()),
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("error: {e}");
            ExitCode::FAILURE
        }
    }
}
