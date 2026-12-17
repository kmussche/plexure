//! The side of a session which the command line talks to: a Unix socket, over
//! which [`plexure_core::command`] goes.

use crate::session::Session;
use crate::web;
use plexure_core::command::{
    self, Answer, Command, Content, ContentQuery, Envelope, Info, NodeCommand, Report,
    RunningReport, SessionKind, ShowWith, Status, TableRows, UpcomingReport, ValuePart,
};
use plexure_core::table::MAX_PAGE;
use plexure_core::{
    COMMIT, ContextId, ImageQuery, NodeId, NodeState, PageQuery, PluginQuery, ShowHost, Snapshot,
    Sort, TableInfo, ValueQuery,
};
use std::io::{BufRead, BufReader, Write};
use std::net::SocketAddr;
use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::sync::mpsc::channel;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// The longest a command may wait, in seconds.
const MAX_WAIT: f64 = 24.0 * 3600.0;
/// How long asking how things are waits for an edited file to be imported.
const STATUS_LOAD_WAIT: Duration = Duration::from_secs(60);
/// How long the worker may take to give part of a result.
const ANSWER_WAIT: Duration = Duration::from_secs(60);
/// How often a headless session looks whether it has been idle for too long.
const IDLE_CHECK: Duration = Duration::from_secs(1);

/// The directory of the sockets, which only the user may enter:
/// `$PLEXURE_RUNTIME_DIR`, else `plexure` in `$XDG_RUNTIME_DIR`, else one below
/// `$XDG_STATE_HOME` (`~/.local/state`).
pub fn runtime_dir() -> Result<PathBuf, String> {
    let var = |name: &str| {
        std::env::var_os(name)
            .filter(|value| !value.is_empty())
            .map(PathBuf::from)
    };
    let dir = var("PLEXURE_RUNTIME_DIR")
        .or_else(|| var("XDG_RUNTIME_DIR").map(|dir| dir.join("plexure")))
        .or_else(|| var("XDG_STATE_HOME").map(|dir| dir.join("plexure/run")))
        .or_else(|| var("HOME").map(|dir| dir.join(".local/state/plexure/run")))
        .ok_or("no home directory to keep sessions in")?;
    let failed = |e: std::io::Error| format!("cannot use {}: {e}", dir.display());
    std::fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(&dir)
        .map_err(failed)?;
    // Whoever can connect can run code as the user.
    std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700)).map_err(failed)?;
    Ok(dir)
}

/// The socket of the session of process `id` in `dir`.
pub fn socket(dir: &Path, id: u32) -> PathBuf {
    dir.join(format!("{id}.sock"))
}

/// What serves a session.
struct Served {
    session: Session,
    kind: SessionKind,
    log: Option<PathBuf>,
    /// How many commands are being answered, and when one last was.
    busy: Mutex<(usize, Instant)>,
    socket: PathBuf,
    /// Where the web UI of the session is, if it is served.
    url: Mutex<Option<String>>,
}

/// The file `session` shows, as [`Info::file`] names it.
pub fn shown_file(session: &Session) -> Option<String> {
    let file = session.file()?;
    Some(file.canonicalize().unwrap_or(file).display().to_string())
}

/// Fails if `session` no longer shows `expected`.
fn still_shows(session: &Session, expected: Option<&str>) -> Result<(), String> {
    match expected {
        Some(file) if shown_file(session).as_deref() != Some(file) => {
            Err(format!("the session no longer shows {file}"))
        }
        _ => Ok(()),
    }
}

impl Served {
    fn info(&self) -> Info {
        Info {
            id: std::process::id(),
            kind: self.kind,
            file: shown_file(&self.session),
            build: COMMIT.into(),
            python: self.session.python(),
            venv: std::env::var("VIRTUAL_ENV").ok(),
            log: self.log.as_ref().map(|p| p.display().to_string()),
        }
    }

    /// Ends the session and the process.
    fn exit(&self) -> ! {
        let _ = std::fs::remove_file(&self.socket);
        self.session.end();
        std::process::exit(0);
    }

    /// The answer to a command, and whether the process is to end after it.
    fn respond(&self, envelope: Envelope) -> (Answer, bool) {
        let Envelope {
            build,
            file,
            command,
        } = envelope;
        let refused = |why: &str| (Answer::Error(why.into()), false);
        match command {
            Command::Hello => (Answer::Info(self.info()), false),
            // A UI is closed by who uses it.
            Command::Stop if self.kind != SessionKind::Headless => {
                refused("a UI is not stopped from the command line")
            }
            Command::Stop => (Answer::Stopped, true),
            _ if build != COMMIT => {
                refused("the session is of another build of Plexure: restart it")
            }
            Command::Serve { host, port } => {
                let answer = still_shows(&self.session, file.as_deref())
                    .and_then(|()| self.serve_web(SocketAddr::new(host, port)));
                (answer.unwrap_or_else(Answer::Error), false)
            }
            command => {
                let file = file.as_deref();
                let answer = still_shows(&self.session, file)
                    .and_then(|()| answer(&self.session, file, command));
                (answer.unwrap_or_else(Answer::Error), false)
            }
        }
    }

    /// Serves the web UI, unless it is already.
    fn serve_web(&self, addr: SocketAddr) -> Result<Answer, String> {
        let mut url = self.url.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(url) = url.clone() {
            return Ok(Answer::Serving { url });
        }
        let bound = web::serve_also(self.session.clone(), addr)?;
        let served = format!("http://{bound}");
        *url = Some(served.clone());
        Ok(Answer::Serving { url: served })
    }

    fn connection(&self, stream: UnixStream) -> std::io::Result<()> {
        let mut line = String::new();
        BufReader::new(&stream).read_line(&mut line)?;
        // Whoever only looked whether there is a session says nothing.
        if line.is_empty() {
            return Ok(());
        }
        let (answer, stop) = match serde_json::from_str::<Envelope>(&line) {
            Ok(envelope) => self.respond(envelope),
            Err(e) => (Answer::Error(format!("not a command: {e}")), false),
        };
        let mut text = serde_json::to_string(&answer).expect("serializable");
        text.push('\n');
        let sent = (&stream).write_all(text.as_bytes());
        if stop {
            self.exit();
        }
        sent
    }

    /// Answers whoever connects.
    fn accept(self: Arc<Self>, listener: UnixListener) -> Result<(), String> {
        for stream in listener.incoming() {
            let stream = stream.map_err(|e| e.to_string())?;
            let served = self.clone();
            std::thread::spawn(move || {
                let count = |change: isize| {
                    let mut busy = served.busy.lock().unwrap_or_else(|e| e.into_inner());
                    busy.0 = busy.0.saturating_add_signed(change);
                    busy.1 = Instant::now();
                };
                count(1);
                if let Err(e) = served.connection(stream) {
                    eprintln!("error: answering a command: {e}");
                }
                count(-1);
            });
        }
        Ok(())
    }
}

/// Makes the socket of this process.
fn bind(
    session: Session,
    kind: SessionKind,
    log: Option<PathBuf>,
    url: Option<String>,
) -> Result<(Arc<Served>, UnixListener), String> {
    let path = socket(&runtime_dir()?, std::process::id());
    // Of an earlier process which had this id.
    let _ = std::fs::remove_file(&path);
    let listener = UnixListener::bind(&path)
        .map_err(|e| format!("cannot listen on {}: {e}", path.display()))?;
    let served = Arc::new(Served {
        session,
        kind,
        log,
        busy: Mutex::new((0, Instant::now())),
        socket: path,
        url: Mutex::new(url),
    });
    Ok((served, listener))
}

/// The socket of a UI, which is removed when this is dropped.
pub struct Attached {
    socket: PathBuf,
}

impl Drop for Attached {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.socket);
    }
}

/// Lets the command line talk to the session of a UI, on a thread of its own.
/// A UI works without, so failing is only warned of.
pub fn attach(session: Session, kind: SessionKind, url: Option<String>) -> Option<Attached> {
    match bind(session, kind, None, url) {
        Ok((served, listener)) => {
            let socket = served.socket.clone();
            std::thread::spawn(move || {
                if let Err(e) = served.accept(listener) {
                    eprintln!("error: answering commands: {e}");
                }
            });
            Some(Attached { socket })
        }
        Err(e) => {
            eprintln!("warning: the command line cannot talk to this session: {e}");
            None
        }
    }
}

fn seconds(wait: f64) -> Duration {
    // Also nothing for NaN, which `clamp` would keep.
    let wait = if wait > 0.0 { wait.min(MAX_WAIT) } else { 0.0 };
    Duration::from_secs_f64(wait)
}

/// Does what a command asks.
fn answer(session: &Session, file: Option<&str>, command: Command) -> Result<Answer, String> {
    // Only looking at what there is.
    match command {
        Command::Logs { node, level, tail } => return Ok(logs(session, node, level, tail)),
        Command::Runs { tail } => return Ok(runs(session, tail)),
        Command::Diagnose => return Ok(Answer::Done(session.diagnose())),
        _ => {}
    }
    // The file may have been edited since.
    // Loading anew would interrupt what is to be cancelled.
    let keeps = matches!(
        command,
        Command::Reload { .. }
            | Command::Act {
                action: NodeCommand::Cancel,
                ..
            }
    );
    if !keeps {
        session.reload_if_changed();
    }
    let wait = match command {
        Command::Set { wait, .. }
        | Command::Show { wait, .. }
        | Command::Wait { wait, .. }
        | Command::Act { wait, .. }
        | Command::Reload { wait } => seconds(wait),
        // Only for the file to be imported.
        Command::Status => STATUS_LOAD_WAIT,
        Command::Content(_)
        | Command::Annotations { .. }
        | Command::Metadata { .. }
        | Command::Database { .. }
        | Command::Job { .. }
        | Command::Scope { .. } => ANSWER_WAIT,
        Command::Hello
        | Command::Stop
        | Command::Serve { .. }
        | Command::Logs { .. }
        | Command::Runs { .. }
        | Command::Diagnose => Duration::ZERO,
    };
    let deadline = Instant::now() + wait;
    let left = || deadline.saturating_duration_since(Instant::now());
    if matches!(command, Command::Reload { .. }) {
        session.reload();
    }
    let loaded = session.wait_for(wait, |s| !s.loading);
    // Nothing is asked of an outdated graph, but how it is.
    let outdated = loaded.error.is_some() || loaded.loading;
    if outdated {
        return Ok(Answer::Report(command::report(
            &loaded,
            name_of(session),
            None,
        )));
    }
    if let Command::Annotations { node } = &command {
        return command::annotations_report(&loaded, node).map(Answer::Annotations);
    }
    if let Command::Metadata { action } = &command {
        still_shows(session, file)?;
        return session.metadata(action);
    }
    if let Command::Database { change } = &command {
        still_shows(session, file)?;
        let query = plexure_core::database::DatabaseQuery {
            change: change.clone(),
        };
        let reply = session.database(query, false);
        return match reply.outcome {
            Some(outcome) => outcome.map(Answer::Done),
            None => reply.inventory.map(Answer::Database),
        };
    }
    if let Command::Content(query) = &command {
        return content(session, &loaded, query).map(Answer::Content);
    }
    if let Command::Job { action } = &command {
        still_shows(session, file)?;
        return session.job_command(action);
    }
    if let Command::Scope { action } = &command {
        still_shows(session, file)?;
        return session.scope_command(action);
    }
    let node = match &command {
        Command::Show { node, .. } => Some(node),
        Command::Wait { node, .. } => node.as_ref(),
        _ => None,
    };
    let node = node
        .map(|name| Ok::<_, String>((name, command::resolve_node(&loaded.graph, name)?)))
        .transpose()?;
    if let (
        Command::Show {
            with: Some(with), ..
        },
        Some((name, node)),
    ) = (&command, node)
    {
        still_shows(session, file)?;
        let context = session.open_context(with.scope.as_deref(), &with.values, name)?;
        let shown = show_with(session, context, node, with, left());
        session.close_context(context);
        still_shows(session, file)?;
        return shown.map(|(report, content)| Answer::Shown {
            report: Report {
                file: name_of(session),
                ..report
            },
            content: content.map(Box::new),
        });
    }
    if let Command::Set { changes, scope, .. } = &command {
        still_shows(session, file)?;
        let context = session.assign(changes, scope.as_deref())?;
        // Only what is in view in a scope computes there: say how it is.
        if let Some(snapshot) = session.scope_snapshot(context) {
            return Ok(Answer::Report(command::report(
                &snapshot,
                name_of(session),
                None,
            )));
        }
    }
    if let Some((name, _)) = node {
        session.want(name);
    }
    let node = node.map(|(_, id)| id);
    if let Command::Act {
        action, node: name, ..
    } = &command
    {
        still_shows(session, file)?;
        session.act(*action, name)?;
        if matches!(action, NodeCommand::Confirm | NodeCommand::Recompute) {
            session.want(name);
        }
    }
    let left = match command {
        Command::Status => Duration::ZERO,
        _ => left(),
    };
    let snapshot = session.wait_for(left, |s| settled(s, node));
    // Another file may be shown by now.
    still_shows(session, file)?;
    Ok(Answer::Report(command::report(
        &snapshot,
        name_of(session),
        node,
    )))
}

/// The file `session` shows, as reports name it.
fn name_of(session: &Session) -> Option<String> {
    session.file().map(|f| f.display().to_string())
}

/// Whether what `node` needs has settled in `snapshot`, not only itself, or
/// with no node, everything.
fn settled(snapshot: &Snapshot, node: Option<NodeId>) -> bool {
    let needed = node.map(|node| command::required(&snapshot.graph, node));
    // Held back until a UI has restored its state.
    if snapshot.awaiting_restore && snapshot.running.is_empty() {
        return !snapshot.loading;
    }
    !snapshot.loading
        && snapshot.nodes.iter().enumerate().all(|(id, state)| {
            needed.as_ref().is_some_and(|n| !n.contains(&NodeId(id)))
                || !matches!(state, NodeState::Pending | NodeState::Running { .. })
        })
}

/// The report of `node` as context `context` of the command line has it once
/// it settled, and what is fetched of its result: before the context goes,
/// which takes the result with it.
fn show_with(
    session: &Session,
    context: ContextId,
    node: NodeId,
    with: &ShowWith,
    wait: Duration,
) -> Result<(Report, Option<Content>), String> {
    let snapshot = session
        .wait_for_context(context, wait, |s| settled(s, Some(node)))
        .ok_or("the file was loaded again, and the parameters given are no longer there")?;
    let report = command::report(&snapshot, None, Some(node));
    let fetch = match report.nodes.first().map(|n| &n.status) {
        Some(Status::Done { view, .. }) => command::fetches(view.as_deref(), with.parts),
        _ => false,
    };
    let content = fetch
        .then(|| content(session, &snapshot, &with.content))
        .transpose()?;
    Ok((report, content))
}

fn logs(session: &Session, node: Option<String>, level: u32, tail: usize) -> Answer {
    let mut records: Vec<_> = session
        .logs(0)
        .entries
        .into_iter()
        .map(|entry| entry.record)
        .filter(|r| r.level >= level && node.as_ref().is_none_or(|n| r.node.as_ref() == Some(n)))
        .collect();
    records.drain(..records.len().saturating_sub(tail));
    Answer::Logs(records)
}

fn runs(session: &Session, tail: usize) -> Answer {
    let mut ended: Vec<_> = session
        .runs(0)
        .entries
        .into_iter()
        .map(|e| e.record)
        .collect();
    ended.drain(..ended.len().saturating_sub(tail));
    let snapshot = session.snapshot();
    let running = snapshot
        .running
        .iter()
        .map(|run| RunningReport {
            node: snapshot
                .graph
                .node(run.node)
                .map_or_else(String::new, |n| n.name.clone()),
            elapsed_secs: run.elapsed_secs,
            progress: run.progress.map(|p| p.describe(0.0)),
            stale: run.stale,
            job: run.job.clone(),
            whereabouts: command::whereabouts(run),
        })
        .collect();
    let name = |id: NodeId| {
        let node = snapshot.graph.node(id);
        node.map_or_else(String::new, |n| n.name.clone())
    };
    let upcoming = snapshot
        .upcoming
        .iter()
        .map(|call| UpcomingReport {
            node: name(call.node),
            waits_for: call.waits_for.map(name),
            params: call.params.clone(),
            job: call.job.clone(),
        })
        .collect();
    Answer::Runs {
        upcoming,
        running,
        ended,
        max_runs: snapshot.max_runs,
        queued: snapshot.queued,
    }
}

/// What `ask` is answered with, once the worker has.
fn answered<T: Send + 'static>(ask: impl FnOnce(Box<dyn FnOnce(T) + Send>)) -> Result<T, String> {
    let (sender, receiver) = channel();
    ask(Box::new(move |data| {
        let _ = sender.send(data);
    }));
    receiver
        .recv_timeout(ANSWER_WAIT)
        .map_err(|_| "the Python worker did not answer".into())
}

/// Part of the current result of a node.
fn content(
    session: &Session,
    snapshot: &Snapshot,
    query: &ContentQuery,
) -> Result<Content, String> {
    let node = command::resolve_node(&snapshot.graph, &query.node)?;
    if query.stored {
        return stored(session, snapshot, node, query);
    }
    let Some(NodeState::Done { run, output, .. }) = snapshot.nodes.get(node.0) else {
        return Err(format!("`{}` has no result", query.node));
    };
    let (run, path) = (*run, query.at.clone());
    if path.is_empty() {
        for (name, entry) in &output.plugin {
            let Some(plugin) = plexure_core::plugin::get(name) else {
                continue;
            };
            let host = PluginHost {
                session,
                plugin: name,
            };
            if let Some(content) = plugin.content(&host, run, entry, &query.options) {
                return content.map(|content| Content::Plugin {
                    plugin: name.clone(),
                    content,
                });
            }
        }
    }
    let mut table = output.table.clone();
    let mut image = output.image.clone();
    // What is at the path, or the result itself if it is neither of these.
    if !path.is_empty() || (table.is_none() && image.is_none()) {
        if !output.tree {
            return Err(format!("the result of `{}` has no parts", query.node));
        }
        let value = ValueQuery {
            run,
            path: path.clone(),
            offset: query.offset,
        };
        let page = answered(|reply| session.value(value, reply))?.page?;
        table = page.item.table.clone();
        image = page.item.image.clone();
        if table.is_none() && image.is_none() {
            return Ok(Content::Value(ValuePart {
                offset: query.offset,
                page,
            }));
        }
    }
    if let Some(table) = table {
        return rows(session, &table, query, run, path, None);
    }
    let info = *image.ok_or("there is nothing to show")?;
    let batch = info.batch.unwrap_or(1);
    if query.index >= batch {
        return Err(format!(
            "there is no image {}: there are {batch}",
            query.index
        ));
    }
    let wanted = ImageQuery {
        run,
        path,
        index: query.index,
        plot: None,
        overlay: false,
        file: None,
    };
    let content = answered(|reply| session.image(wanted, reply))?.content?;
    Ok(Content::Image {
        info,
        index: query.index,
        content,
    })
}

/// What a plugin asks the worker of the file shown, for what it shows.
struct PluginHost<'a> {
    session: &'a Session,
    plugin: &'a str,
}

impl ShowHost for PluginHost<'_> {
    fn ask(&self, op: &str, payload: serde_json::Value) -> Result<serde_json::Value, String> {
        let query = PluginQuery {
            plugin: self.plugin.to_owned(),
            op: op.to_owned(),
            payload,
        };
        answered(|reply| self.session.plugin(query, reply))?
            .reply
            .content
    }
}

/// The rows a query asks for of the data frame `table`.
fn rows(
    session: &Session,
    table: &TableInfo,
    query: &ContentQuery,
    run: u64,
    path: Vec<u64>,
    stored: Option<NodeId>,
) -> Result<Content, String> {
    let sort = match &query.sort {
        None => None,
        Some(name) => {
            let column = table.columns.iter().position(|c| c.name == *name);
            Some(Sort {
                column: column.ok_or_else(|| format!("there is no column `{name}`"))?,
                descending: query.descending,
            })
        }
    };
    let page = PageQuery {
        run,
        path,
        stored,
        sort,
        offset: query.offset,
        limit: query.rows.min(MAX_PAGE),
        mark: None,
    };
    let rows = answered(|reply| session.page(page, reply))?.rows?;
    Ok(Content::Table(TableRows {
        columns: table.columns.to_vec(),
        offset: query.offset,
        total: table.rows,
        rows,
    }))
}

/// Rows of the stored results of a node.
fn stored(
    session: &Session,
    snapshot: &Snapshot,
    node: NodeId,
    query: &ContentQuery,
) -> Result<Content, String> {
    let Some(table) = snapshot.storing.tables.get(&node) else {
        let why = snapshot.storing.disabled.get(&node);
        return Err(match why {
            Some(why) => format!("`{}` has no history: {why}", query.node),
            None => format!(
                "`{}` has no history: it is not a `persist` node",
                query.node
            ),
        });
    };
    let info = table.info.clone()?;
    rows(
        session,
        &info,
        query,
        table.revision,
        Vec::new(),
        Some(node),
    )
}

/// Answers the command line about the headless `session` on the socket of this
/// process, until it is told to stop, or with `idle` has had nothing to do for that
/// long. Does not return but for an error.
pub fn serve(session: Session, log: Option<PathBuf>, idle: Option<Duration>) -> Result<(), String> {
    let (served, listener) = bind(session, SessionKind::Headless, log, None)?;
    if let Some(idle) = idle {
        let served = served.clone();
        std::thread::spawn(move || {
            loop {
                std::thread::sleep(IDLE_CHECK.min(idle));
                let mut busy = served.busy.lock().unwrap_or_else(|e| e.into_inner());
                // Runs are something to do, and so is a browser showing it.
                if !served.session.snapshot().running.is_empty() || served.session.watched() {
                    busy.1 = Instant::now();
                }
                if busy.0 == 0 && busy.1.elapsed() >= idle {
                    eprintln!("idle for too long: stopping");
                    served.exit();
                }
            }
        });
    }
    served.accept(listener)
}
