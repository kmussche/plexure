//! The side of a session which the command line talks to: a Unix socket, over
//! which [`plexure_core::command`] goes.

use crate::session::Session;
use plexure_core::{COMMIT, NodeId, NodeState, Snapshot};
use plexure_core::command::{self, Answer, Command, Envelope, Info, Report, SessionKind};
use std::io::{BufRead, BufReader, Write};
use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// The longest a command may wait, in seconds.
const MAX_WAIT: f64 = 24.0 * 3600.0;
/// How long asking how things are waits for an edited file to be imported.
const STATUS_LOAD_WAIT: Duration = Duration::from_secs(60);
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
}

impl Served {
    fn info(&self) -> Info {
        let file = self.session.file();
        let file = file.map(|f| f.canonicalize().unwrap_or(f).display().to_string());
        Info {
            id: std::process::id(),
            kind: self.kind,
            file,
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

    fn connection(&self, stream: UnixStream) -> std::io::Result<()> {
        let mut line = String::new();
        BufReader::new(&stream).read_line(&mut line)?;
        // Whoever only looked whether there is a session says nothing.
        if line.is_empty() {
            return Ok(());
        }
        let (answer, stop) = match serde_json::from_str::<Envelope>(&line) {
            Ok(Envelope { command: Command::Stop, .. }) => (Answer::Stopped, true),
            Ok(Envelope { command: Command::Hello, .. }) => (Answer::Info(self.info()), false),
            Ok(Envelope { build, .. }) if build != COMMIT => (
                Answer::Error(
                    "the session is of another build of plexure: stop it and start it again".into(),
                ),
                false,
            ),
            Ok(Envelope { command, .. }) => {
                let answer = match answer(&self.session, command) {
                    Ok(report) => Answer::Report(report),
                    Err(error) => Answer::Error(error),
                };
                (answer, false)
            }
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
}

fn seconds(wait: f64) -> Duration {
    // Also nothing for NaN, which `clamp` would keep.
    let wait = if wait > 0.0 { wait.min(MAX_WAIT) } else { 0.0 };
    Duration::from_secs_f64(wait)
}

/// Does what a command asks.
fn answer(session: &Session, command: Command) -> Result<Report, String> {
    let name = |session: &Session| {
        let file = session.file();
        file.map(|f| f.display().to_string())
    };
    // The file may have been edited since.
    if !matches!(command, Command::Reload { .. }) {
        session.reload_if_changed();
    }
    let wait = match command {
        Command::Set { wait, .. }
        | Command::Show { wait, .. }
        | Command::Wait { wait, .. }
        | Command::Reload { wait } => seconds(wait),
        // Only for the file to be imported.
        Command::Status => STATUS_LOAD_WAIT,
        Command::Hello | Command::Stop => Duration::ZERO,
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
        return Ok(command::report(&loaded, name(session), None));
    }
    let node = match &command {
        Command::Show { node, .. } => Some(node),
        Command::Wait { node, .. } => node.as_ref(),
        _ => None,
    };
    let node = node
        .map(|name| Ok::<_, String>((name, command::resolve_node(&loaded.graph, name)?)))
        .transpose()?;
    if let Command::Set { changes, .. } = &command {
        session.assign(changes)?;
    }
    if let Some((name, _)) = node {
        session.want(name);
    }
    let node = node.map(|(_, id)| id);
    // All of what the node asked about needs has to settle, not only itself.
    let settled = |s: &Snapshot| {
        let needed = node.map(|node| command::required(&s.graph, node));
        !s.loading
            && s.nodes.iter().enumerate().all(|(id, state)| {
                needed.as_ref().is_some_and(|n| !n.contains(&NodeId(id)))
                    || !matches!(state, NodeState::Pending | NodeState::Running { .. })
            })
    };
    let left = match command {
        Command::Status => Duration::ZERO,
        _ => left(),
    };
    let snapshot = session.wait_for(left, settled);
    Ok(command::report(&snapshot, name(session), node))
}

/// Answers the command line about `session` on the socket of this process, until
/// it is told to stop, or with `idle` has had nothing to do for that long.
/// Does not return but for an error.
pub fn serve(
    session: Session,
    kind: SessionKind,
    log: Option<PathBuf>,
    idle: Option<Duration>,
) -> Result<(), String> {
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
    });
    if let Some(idle) = idle {
        let served = served.clone();
        std::thread::spawn(move || {
            loop {
                std::thread::sleep(IDLE_CHECK.min(idle));
                let mut busy = served.busy.lock().unwrap_or_else(|e| e.into_inner());
                // Runs are something to do.
                if !served.session.snapshot().running.is_empty() {
                    busy.1 = Instant::now();
                }
                if busy.0 == 0 && busy.1.elapsed() >= idle {
                    eprintln!("idle for too long: stopping");
                    served.exit();
                }
            }
        });
    }
    for stream in listener.incoming() {
        let stream = stream.map_err(|e| e.to_string())?;
        let served = served.clone();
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
