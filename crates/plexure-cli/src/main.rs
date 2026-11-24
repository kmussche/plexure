use clap::Parser;
use plexure_cli::{Cli, Command, load_graph, run_ui, web};
use std::net::SocketAddr;
use std::process::ExitCode;

#[tokio::main]
async fn main() -> ExitCode {
    let result = match Cli::parse().command {
        Command::Ui { graph } => match load_graph(graph.as_deref()) {
            Ok(graph) => run_ui(graph).map_err(|e| e.to_string()),
            Err(e) => Err(e),
        },
        Command::Web { host, port, graph } => match load_graph(graph.as_deref()) {
            Ok(graph) => web::serve(SocketAddr::new(host, port), graph)
                .await
                .map_err(|e| e.to_string()),
            Err(e) => Err(e),
        },
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("error: {e}");
            ExitCode::FAILURE
        }
    }
}
