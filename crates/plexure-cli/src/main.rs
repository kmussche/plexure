use clap::Parser;
use plexure_cli::source::Source;
use plexure_cli::web::Session;
use plexure_cli::{Cli, Command, ui, web};
use std::net::SocketAddr;
use std::process::ExitCode;

#[tokio::main]
async fn main() -> ExitCode {
    let result = match Cli::parse().command {
        Command::Ui { graph, watch } => {
            let source = Source::new(graph);
            match source.check_exists() {
                Ok(()) => ui::run(source, watch).map_err(|e| e.to_string()),
                Err(e) => Err(e),
            }
        }
        Command::Web {
            host,
            port,
            graph,
            watch,
        } => {
            let source = Source::new(graph);
            match source.check_exists() {
                Ok(()) => web::serve(SocketAddr::new(host, port), Session::new(source, watch))
                    .await
                    .map_err(|e| e.to_string()),
                Err(e) => Err(e),
            }
        }
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("error: {e}");
            ExitCode::FAILURE
        }
    }
}
