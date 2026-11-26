use clap::Parser;
use plexure_cli::session::Session;
use plexure_cli::source::Source;
use plexure_cli::{Cli, Command, ui, web};
use std::net::SocketAddr;
use std::process::ExitCode;

#[tokio::main]
async fn main() -> ExitCode {
    let result = match Cli::parse().command {
        Command::Ui { script, root } => {
            let source = Source::new(script).with_root(root);
            match source.check() {
                Ok(()) => ui::run(source).map_err(|e| e.to_string()),
                Err(e) => Err(e),
            }
        }
        Command::Web {
            host,
            port,
            script,
            root,
        } => {
            let source = Source::new(script).with_root(root);
            match source.check() {
                Ok(()) => {
                    let session = Session::awaiting_restore(source);
                    // Serve only once the script has been imported. A browser then says
                    // what to restore.
                    session.wait_loaded();
                    web::serve(SocketAddr::new(host, port), session)
                        .await
                        .map_err(|e| e.to_string())
                }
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
