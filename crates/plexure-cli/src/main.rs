use clap::Parser;
use plexure_cli::session::{RootAccess, Session};
use plexure_core::agent;
use plexure_cli::source::Source;
use plexure_cli::{AgentCommand, Cli, Command, ui, web};
use std::io::Write;
use std::net::SocketAddr;
use std::process::ExitCode;

#[tokio::main]
async fn main() -> ExitCode {
    let result = match Cli::parse().command {
        Command::Docs => {
            // Not `print!`, which panics when e.g. `head` stops reading.
            let _ = std::io::stdout().write_all(plexure_ui::GUIDE.as_bytes());
            Ok(())
        }
        Command::Agent {
            command: AgentCommand::Setup { agent, dir, force },
        } => agent::install(agent.into(), &dir, plexure_ui::GUIDE, force).map(|installed| {
            println!("{installed}");
        }),
        Command::Ui {
            script,
            root,
            database,
            data_storage,
        } => {
            let source = Source::new(script).with_root(root).with_database(database)
                .with_data_storage(data_storage);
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
            allow_root_change,
            database,
            data_storage,
        } => {
            let source = Source::new(script).with_root(root).with_database(database)
                .with_data_storage(data_storage);
            match source.check() {
                Ok(()) => {
                    let session = Session::for_web(source);
                    if allow_root_change {
                        session.set_root_access(RootAccess::Anyone);
                    } else if host.is_loopback() {
                        session.set_root_access(RootAccess::Local);
                    }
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
