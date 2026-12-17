use clap::Parser;
use plexure_cli::client::Target;
use plexure_cli::session::{RootAccess, Session};
use plexure_cli::source::Source;
use plexure_cli::{
    Act, AgentCommand, Cli, Command, JobSub, PyodideCommand, ScopeCommand, client, control, ui, web,
};
use plexure_core::agent;
use plexure_core::command::{
    self, ContentQuery, JobAction, NodeCommand, ScopeAction,
};
use std::io::Write;
use std::net::SocketAddr;
use std::process::ExitCode;
use std::time::Duration;

#[tokio::main]
async fn main() -> ExitCode {
    plexure_ext::register();
    let command = match Cli::parse().command {
        // These say how things are with their exit code.
        command @ (Command::Start { .. }
        | Command::Set { .. }
        | Command::Show { .. }
        | Command::Wait { .. }
        | Command::Logs { .. }
        | Command::Confirm { .. }
        | Command::Cancel { .. }
        | Command::Recompute { .. }
        | Command::Resume { .. }
        | Command::Clear { .. }
        | Command::Disable { .. }
        | Command::Enable { .. }
        | Command::History { .. }
        | Command::Annotations { .. }
        | Command::Metadata { .. }
        | Command::Database { .. }
        | Command::Runs { .. }
        | Command::Diagnose { .. }
        | Command::Job { .. }
        | Command::Scope { .. }
        | Command::Status { .. }
        | Command::Sessions { .. }
        | Command::Reload { .. }
        | Command::Stop { .. }
        | Command::Web { attach: true, .. }) => {
            return match on_session(command) {
                Ok(code) => ExitCode::from(code),
                Err(e) => {
                    eprintln!("error: {e}");
                    ExitCode::FAILURE
                }
            };
        }
        command => command,
    };
    let result = match command {
        Command::Serve {
            script,
            log,
            database,
            data_storage,
            max_runs,
            no_spare,
            idle_timeout,
        } => {
            let source = Source::new(Some(script))
                .with_database(database)
                .with_data_storage(data_storage)
                .with_max_runs(max_runs.map(|n| n as usize))
                .without_spare(no_spare);
            let idle = (idle_timeout > 0.0)
                .then(|| Duration::try_from_secs_f64(idle_timeout * 60.0).ok())
                .flatten();
            control::serve(Session::new(source), log, idle)
        }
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
        Command::Agent {
            command: AgentCommand::Update { dir, force },
        } => update_skills(&dir, force),
        Command::Pyodide { command } => pyodide(&command),
        Command::Start { .. }
        | Command::Set { .. }
        | Command::Show { .. }
        | Command::Wait { .. }
        | Command::Logs { .. }
        | Command::Confirm { .. }
        | Command::Cancel { .. }
        | Command::Recompute { .. }
        | Command::Resume { .. }
        | Command::Clear { .. }
        | Command::Disable { .. }
        | Command::Enable { .. }
        | Command::History { .. }
        | Command::Annotations { .. }
        | Command::Metadata { .. }
        | Command::Database { .. }
        | Command::Runs { .. }
        | Command::Diagnose { .. }
        | Command::Job { .. }
        | Command::Scope { .. }
        | Command::Status { .. }
        | Command::Sessions { .. }
        | Command::Reload { .. }
        | Command::Stop { .. } => unreachable!("handled above"),
        Command::Ui {
            script,
            root,
            database,
            data_storage,
            max_runs,
            no_spare,
        } => {
            let source = Source::new(script)
                .with_root(root)
                .with_database(database)
                .with_data_storage(data_storage)
                .with_max_runs(max_runs.map(|n| n as usize))
                .without_spare(no_spare);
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
            max_runs,
            no_spare,
            attach: _,
            session: _,
        } => {
            let source = Source::new(script)
                .with_root(root)
                .with_database(database)
                .with_data_storage(data_storage)
                .with_max_runs(max_runs.map(|n| n as usize))
                .without_spare(no_spare);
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

/// Runs a command which talks to sessions; the exit code, see [`client`].
fn on_session(command: Command) -> Result<u8, String> {
    match command {
        Command::Start {
            script,
            database,
            data_storage,
            max_runs,
            no_spare,
            idle_timeout,
            wait,
            output,
        } => {
            let options = client::Start {
                file: script,
                database,
                data_storage,
                max_runs: max_runs.map(|n| n as usize),
                no_spare,
                idle_minutes: idle_timeout,
                wait: wait.timeout,
            };
            client::start(&options, output.json)
        }
        Command::Set {
            values,
            scope,
            target,
            wait,
            output,
        } => client::set(&target, values, scope, wait.timeout, output.json),
        Command::Show {
            node,
            full,
            at,
            tree,
            rows,
            offset,
            sort,
            desc,
            index,
            png,
            options,
            with,
            scope,
            target,
            wait,
            output,
        } => {
            let options = client::Show {
                query: ContentQuery {
                    node,
                    at: at.unwrap_or_default(),
                    offset,
                    rows,
                    sort,
                    descending: desc,
                    index,
                    stored: false,
                    options: options.into_iter().collect(),
                },
                tree,
                full,
                png,
                wait: wait.timeout,
                with,
                scope,
            };
            client::show(&target, &options, output.json)
        }
        Command::Confirm { act } => on_node(act, NodeCommand::Confirm),
        Command::Cancel { act } => on_node(act, NodeCommand::Cancel),
        Command::Recompute { act } => on_node(act, NodeCommand::Recompute),
        Command::Resume { act } => on_node(act, NodeCommand::Resume),
        Command::Clear { act } => on_node(act, NodeCommand::Clear),
        Command::Disable { act } => on_node(act, NodeCommand::Disable),
        Command::Enable { act } => on_node(act, NodeCommand::Enable),
        Command::History {
            node,
            rows,
            offset,
            sort,
            desc,
            full,
            target,
            output,
        } => {
            let query = ContentQuery {
                node,
                offset,
                rows,
                sort,
                descending: desc,
                stored: true,
                ..ContentQuery::default()
            };
            client::history(&target, query, full, output.json)
        }
        Command::Annotations {
            node,
            target,
            output,
        } => client::annotations(&target, node, output.json),
        Command::Metadata {
            action,
            target,
            output,
        } => client::metadata(&target, action, output.json),
        Command::Database {
            action,
            target,
            output,
        } => client::database(&target, action, output.json),
        Command::Scope {
            action,
            target,
            output,
        } => {
            let action = match action {
                None => ScopeAction::List,
                Some(ScopeCommand::Create { path }) => ScopeAction::Create { path },
                Some(ScopeCommand::Rename { path, name }) => ScopeAction::Rename { path, name },
                Some(ScopeCommand::Move { path, to }) => ScopeAction::Move { path, to },
                Some(ScopeCommand::Delete { path }) => ScopeAction::Delete { path },
            };
            client::scope(&target, action, output.json)
        }
        Command::Logs {
            node,
            level,
            tail,
            target,
            output,
        } => client::logs(&target, node, level.number(), tail, output.json),
        Command::Runs {
            tail,
            target,
            output,
        } => client::runs(&target, tail, output.json),
        Command::Diagnose { target, output } => client::diagnose(&target, output.json),
        Command::Job {
            files: Some(files),
            ..
        } => match files {
            JobSub::Run { id, target, output } => {
                client::job(&target, JobAction::Run { id }, output.json)
            }
            JobSub::Pause { id, target, output } => {
                client::job(&target, JobAction::Pause { id }, output.json)
            }
            JobSub::Resume { id, target, output } => {
                client::job(&target, JobAction::Resume { id }, output.json)
            }
            JobSub::Confirm {
                id,
                paths,
                target,
                output,
            } => client::job(&target, JobAction::ConfirmFiles { id, paths }, output.json),
            JobSub::Discard {
                id,
                paths,
                target,
                output,
            } => client::job(&target, JobAction::DiscardFiles { id, paths }, output.json),
        },
        Command::Job {
            files: None,
            nodes,
            values,
            scope,
            confirm,
            parallel,
            yes,
            save,
            cancel,
            target,
            output,
        } => {
            let action = match (nodes, cancel) {
                (_, Some(id)) => JobAction::Cancel { id },
                (None, None) => JobAction::List,
                (Some(nodes), None) => {
                    let axes = values
                        .iter()
                        .map(|text| {
                            let (name, values) = text
                                .split_once('=')
                                .ok_or_else(|| format!("`{text}` is not NAME=VALUES"))?;
                            Ok((name.to_owned(), command::job_values(values)))
                        })
                        .collect::<Result<Vec<_>, String>>()?;
                    JobAction::Start {
                        targets: nodes.split(',').map(|n| n.trim().to_owned()).collect(),
                        axes,
                        confirmed: confirm,
                        parallel,
                        yes,
                        save,
                        scope,
                    }
                }
            };
            client::job(&target, action, output.json)
        }
        Command::Wait {
            node,
            target,
            wait,
            output,
        } => client::wait(&target, node, wait.timeout, output.json),
        Command::Status { target, output } => client::status(&target, output.json),
        Command::Sessions { output } => client::list(output.json),
        Command::Reload {
            target,
            wait,
            output,
        } => client::reload(&target, wait.timeout, output.json),
        Command::Stop { all, target } => client::stop(&target, all),
        Command::Web {
            host,
            port,
            script,
            session,
            ..
        } => client::web_attach(&Target { script, session }, host, port),
        Command::Docs
        | Command::Agent { .. }
        | Command::Pyodide { .. }
        | Command::Serve { .. }
        | Command::Ui { .. } => unreachable!("does not talk to a session"),
    }
}

fn on_node(act: Act, action: NodeCommand) -> Result<u8, String> {
    let Act {
        node,
        target,
        wait,
        output,
    } = act;
    client::act(&target, action, node, wait.timeout, output.json)
}

/// `plexure agent update`: reports every skill, and fails if one could not be written.
fn update_skills(dir: &std::path::Path, force: bool) -> Result<(), String> {
    let results = agent::update(dir, plexure_ui::GUIDE, force)?;
    if results.is_empty() {
        println!(
            "no Plexure skills in {}; install one with `plexure agent setup claude|pi`",
            dir.display()
        );
    }
    let mut failed = Vec::new();
    for result in results {
        match result {
            Ok(installed) => println!("{installed}"),
            Err(e) => failed.push(e),
        }
    }
    if failed.is_empty() {
        Ok(())
    } else {
        Err(failed.join("\nerror: "))
    }
}

/// Runs `plexure._pyodide`, which has said what failed.
fn pyodide(command: &PyodideCommand) -> Result<(), String> {
    let python = Source::new(None).python();
    let status = std::process::Command::new(&python)
        .args(["-m", "plexure._pyodide"])
        .args(command.args())
        .status()
        .map_err(|e| format!("cannot run {python}: {e}"))?;
    if status.success() {
        Ok(())
    } else {
        Err("getting Pyodide failed".into())
    }
}
