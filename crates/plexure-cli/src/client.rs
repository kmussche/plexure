//! The commands which talk to a running session: finding it (or starting one),
//! asking it, and printing what it says.

use crate::control::{runtime_dir, socket};
use crate::{DatabaseCommand, MetadataCommand};
use plexure_core::TimeZone;
use plexure_core::COMMIT;
use plexure_core::command::{
    self, Answer, Assignment, Command, Content, ContentQuery, Envelope, Info, MetadataAction,
    NodeCommand, Report, ScopeAction, SessionKind, ShowWith, Shown, Status, JobAction,
};
use plexure_core::{ImageContent, ImageInfo};
use std::io::{BufRead, BufReader, Write};
use std::net::IpAddr;
use std::os::unix::net::UnixStream;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

/// How long a session may take to say who it is, or to appear.
const HELLO_TIMEOUT: Duration = Duration::from_secs(5);
const START_TIMEOUT: Duration = Duration::from_secs(20);

/// A node asked about failed, did not run for that, or was cancelled.
pub const FAILED: u8 = 3;
/// A node asked about has no result, and none is coming by itself.
pub const UNAVAILABLE: u8 = 4;
/// Something is still underway.
pub const UNDERWAY: u8 = 5;

/// Which session a command is for.
#[derive(Debug, Default, clap::Args)]
pub struct Target {
    /// The session whose file this is. Without it and `--session`, the only one
    /// of a file below the current directory.
    #[arg(long, value_name = "FILE")]
    pub script: Option<PathBuf>,
    /// The session with this id (see `plexure sessions`).
    #[arg(long, value_name = "ID", conflicts_with = "script")]
    pub session: Option<u32>,
}

/// Sends one command and reads the answer, which is waited for `timeout` (`None`
/// is as long as it takes).
fn ask(
    path: &Path,
    file: Option<String>,
    command: Command,
    timeout: Option<Duration>,
) -> std::io::Result<Answer> {
    let stream = UnixStream::connect(path)?;
    stream.set_read_timeout(timeout)?;
    let envelope = Envelope {
        build: COMMIT.into(),
        file,
        command,
    };
    let mut line = serde_json::to_string(&envelope).expect("serializable");
    line.push('\n');
    (&stream).write_all(line.as_bytes())?;
    let mut answer = String::new();
    BufReader::new(&stream).read_line(&mut answer)?;
    if answer.is_empty() {
        return Err(std::io::Error::other("the session ended without answering"));
    }
    serde_json::from_str(&answer).map_err(std::io::Error::other)
}

/// The sessions there are, by id. Sockets nothing listens on are removed.
pub fn sessions() -> Result<Vec<Info>, String> {
    let dir = runtime_dir()?;
    let entries = std::fs::read_dir(&dir).map_err(|e| e.to_string())?;
    let mut found: Vec<Info> = entries
        .filter_map(|entry| {
            let path = entry.ok()?.path();
            if path.extension()? != "sock" {
                return None;
            }
            match ask(&path, None, Command::Hello, Some(HELLO_TIMEOUT)) {
                Ok(Answer::Info(info)) => Some(info),
                Ok(_) => None,
                Err(e) => {
                    if e.kind() == std::io::ErrorKind::ConnectionRefused {
                        let _ = std::fs::remove_file(&path);
                    }
                    None
                }
            }
        })
        .collect();
    found.sort_by_key(|info| info.id);
    Ok(found)
}

fn describe(info: &Info) -> String {
    let kind = match info.kind {
        SessionKind::Headless => "headless",
        SessionKind::Ui => "ui",
        SessionKind::Web => "web",
    };
    let file = info.file.as_deref().unwrap_or("no file");
    format!("{}  {kind}  {file}", info.id)
}

fn listed(sessions: &[Info]) -> String {
    let lines: Vec<String> = sessions
        .iter()
        .map(|s| format!("  {}", describe(s)))
        .collect();
    lines.join("\n")
}

fn canonical(path: &Path) -> PathBuf {
    path.canonicalize()
        .or_else(|_| std::path::absolute(path))
        .unwrap_or_else(|_| path.to_owned())
}

fn shows(info: &Info, file: &Path) -> bool {
    info.file.as_deref().is_some_and(|f| Path::new(f) == file)
}

/// The session `target` means.
fn find(target: &Target) -> Result<Info, String> {
    let all = sessions()?;
    if let Some(id) = target.session {
        let found = all.into_iter().find(|s| s.id == id);
        return found.ok_or_else(|| format!("there is no session {id}"));
    }
    let (mut matching, none): (Vec<Info>, String) = match &target.script {
        Some(script) => {
            let file = canonical(script);
            let none = format!(
                "there is no session of {0}: `plexure start {0}` makes one",
                script.display()
            );
            (
                all.iter().filter(|s| shows(s, &file)).cloned().collect(),
                none,
            )
        }
        None => {
            let here = canonical(Path::new("."));
            let below = |s: &&Info| {
                s.file
                    .as_deref()
                    .is_some_and(|f| Path::new(f).starts_with(&here))
            };
            let mut none: String = "there is no session of a file below this directory: \
                                    `plexure start FILE` makes one"
                .into();
            if !all.is_empty() {
                none += &format!("\nothers (choose with --session ID):\n{}", listed(&all));
            }
            (all.iter().filter(below).cloned().collect(), none)
        }
    };
    // A UI which shows the file goes before a session in the background.
    if matching.iter().any(|s| s.kind != SessionKind::Headless) {
        matching.retain(|s| s.kind != SessionKind::Headless);
    }
    match matching.len() {
        0 => Err(none),
        1 => Ok(matching.remove(0)),
        _ => Err(format!(
            "several sessions match; choose with --session ID or --script FILE:\n{}",
            listed(&matching)
        )),
    }
}

/// A headless session runs with the interpreter it was started with. A UI has its
/// own, which is not for the command line to say.
fn same_python(info: &Info) -> Result<(), String> {
    if info.kind != SessionKind::Headless {
        return Ok(());
    }
    let python = crate::source::Source::new(None).python();
    let venv = std::env::var("VIRTUAL_ENV").ok();
    if info.python == python && info.venv == venv {
        return Ok(());
    }
    let shown = |python: &str, venv: &Option<String>| match venv {
        Some(venv) => format!("{python} in {venv}"),
        None => python.to_owned(),
    };
    Err(format!(
        "session {} runs {}, not {}: stop it and start it again",
        info.id,
        shown(&info.python, &info.venv),
        shown(&python, &venv)
    ))
}

fn report_of(info: &Info, command: Command) -> Result<Report, String> {
    let path = socket(&runtime_dir()?, info.id);
    // The session itself limits how long it waits.
    match ask(&path, info.file.clone(), command, None) {
        Ok(Answer::Report(report)) => Ok(report),
        Ok(Answer::Error(error)) => Err(error),
        Ok(other) => Err(format!("unexpected answer: {other:?}")),
        Err(e) => Err(format!("cannot ask session {}: {e}", info.id)),
    }
}

fn print(text: &str) {
    // Not `print!`, which panics when e.g. `head` stops reading.
    let _ = std::io::stdout().write_all(text.as_bytes());
}

fn print_json(value: &impl serde::Serialize) {
    let mut text = serde_json::to_string_pretty(value).expect("serializable");
    text.push('\n');
    print(&text);
}

/// Prints a report with `render`, and says how things are with the exit code.
fn conclude(report: &Report, json: bool, render: impl Fn(&Report) -> String) -> u8 {
    if json {
        print_json(report);
    } else if report.error.is_none() {
        print(&render(report));
    }
    if let Some(error) = &report.error {
        eprintln!("error: loading failed:\n{error}");
        return 1;
    }
    if report.underway() {
        eprintln!("still underway: `plexure wait` waits for it");
        return UNDERWAY;
    }
    if report.failed() { FAILED } else { 0 }
}

/// What `plexure start` is told.
pub struct Start {
    pub file: PathBuf,
    pub database: Option<PathBuf>,
    pub data_storage: Option<PathBuf>,
    pub max_runs: Option<usize>,
    pub no_spare: bool,
    pub idle_minutes: f64,
    pub wait: f64,
}

/// Starts a headless session of a file, unless there is a session of it already.
pub fn start(options: &Start, json: bool) -> Result<u8, String> {
    let file = &options.file;
    crate::source::Source::new(Some(file.clone())).check()?;
    let wanted = canonical(file);
    let info = match sessions()?.into_iter().find(|s| shows(s, &wanted)) {
        Some(info) => {
            same_python(&info)?;
            eprintln!("this file is there already, in {}", describe(&info));
            info
        }
        None => spawn(options)?,
    };
    let report = report_of(
        &info,
        Command::Wait {
            node: None,
            wait: options.wait,
        },
    )?;
    if !json {
        print(&format!("session {}\n", info.id));
        if let Some(log) = &info.log {
            print(&format!("what nodes print goes to {log}\n"));
        }
    }
    Ok(conclude(&report, json, command::render))
}

/// Starts the background process of a headless session and waits until it
/// listens.
fn spawn(options: &Start) -> Result<Info, String> {
    let dir = runtime_dir()?;
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |t| t.as_millis());
    let log = dir.join(format!("{}-{stamp}.log", std::process::id()));
    let failed = |e: std::io::Error| format!("cannot start a session: {e}");
    let out = std::fs::File::create(&log).map_err(failed)?;
    let mut command = std::process::Command::new(std::env::current_exe().map_err(failed)?);
    command
        .arg("serve")
        .arg("--log")
        .arg(&log)
        .arg("--idle-timeout")
        .arg(options.idle_minutes.to_string());
    if let Some(database) = &options.database {
        command.arg("--database").arg(database);
    }
    if let Some(directory) = &options.data_storage {
        command.arg("--data-storage").arg(directory);
    }
    if let Some(n) = options.max_runs {
        command.arg("--max-runs").arg(n.to_string());
    }
    if options.no_spare {
        command.arg("--no-spare");
    }
    command
        .arg("--")
        .arg(&options.file)
        .stdin(Stdio::null())
        .stdout(out.try_clone().map_err(failed)?)
        .stderr(out)
        // So that what ends this command, such as Ctrl-C, leaves the session.
        .process_group(0);
    let mut child = command.spawn().map_err(failed)?;
    let id = child.id();
    let path = socket(&dir, id);
    let deadline = Instant::now() + START_TIMEOUT;
    loop {
        let hello = ask(&path, None, Command::Hello, Some(HELLO_TIMEOUT));
        if let Ok(Answer::Info(info)) = hello {
            return Ok(info);
        }
        let exited = child.try_wait().map_err(failed)?.is_some();
        if exited || Instant::now() > deadline {
            let _ = child.kill();
            let said = std::fs::read_to_string(&log).unwrap_or_default();
            return Err(format!("the session did not start:\n{said}"));
        }
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// `NAME=VALUE`.
pub fn assignment(text: &str) -> Result<Assignment, String> {
    let (name, value) = text
        .split_once('=')
        .ok_or_else(|| format!("`{text}` is not NAME=VALUE"))?;
    Ok(Assignment {
        name: name.to_owned(),
        value: value.to_owned(),
    })
}

/// `1.0`, a path into a structured result.
pub fn path(text: &str) -> Result<Vec<u64>, String> {
    text.split('.')
        .map(|part| {
            part.parse()
                .map_err(|_| format!("`{text}` is not a path such as `1.0`"))
        })
        .collect()
}

/// Sends `command`, which is answered with a report, to the session of `target`.
fn on_session(target: &Target, command: Command) -> Result<Report, String> {
    let info = find(target)?;
    same_python(&info)?;
    report_of(&info, command)
}

pub fn status(target: &Target, json: bool) -> Result<u8, String> {
    let report = on_session(target, Command::Status)?;
    if json {
        print_json(&report);
    }
    if let Some(error) = &report.error {
        eprintln!("error: loading failed:\n{error}");
        return Ok(1);
    }
    // Asking how things are succeeds whatever they are.
    if !json {
        print(&command::render(&report));
    }
    Ok(0)
}

pub fn set(
    target: &Target,
    changes: Vec<Assignment>,
    scope: Option<String>,
    wait: f64,
    json: bool,
) -> Result<u8, String> {
    let report = on_session(
        target,
        Command::Set {
            changes,
            wait,
            scope,
        },
    )?;
    Ok(conclude(&report, json, command::render))
}

pub fn wait(target: &Target, node: Option<String>, wait: f64, json: bool) -> Result<u8, String> {
    let report = on_session(target, Command::Wait { node, wait })?;
    Ok(conclude(&report, json, command::render))
}

pub fn reload(target: &Target, wait: f64, json: bool) -> Result<u8, String> {
    let report = on_session(target, Command::Reload { wait })?;
    Ok(conclude(&report, json, command::render))
}

/// What `plexure show` is told.
pub struct Show {
    pub query: ContentQuery,
    /// List the parts of a structured result, rather than printing it.
    pub tree: bool,
    pub full: bool,
    pub png: Option<PathBuf>,
    pub wait: f64,
    /// Other values than the session's to compute the node with.
    pub with: Vec<Assignment>,
    /// The scope to compute the node in (a path), else the main one.
    pub scope: Option<String>,
}

pub fn show(target: &Target, options: &Show, json: bool) -> Result<u8, String> {
    let info = find(target)?;
    same_python(&info)?;
    // Data frames and images are not in the report, nor parts of values.
    let parts = options.tree || !options.query.at.is_empty();
    let with = (!options.with.is_empty() || options.scope.is_some()).then(|| ShowWith {
        scope: options.scope.clone(),
        values: options.with.clone(),
        content: options.query.clone(),
        parts,
    });
    let command = Command::Show {
        node: options.query.node.clone(),
        wait: options.wait,
        with,
    };
    let (mut report, fetched) = if options.with.is_empty() && options.scope.is_none() {
        (report_of(&info, command)?, None)
    } else {
        // What there is of the result is fetched before it goes.
        let path = socket(&runtime_dir()?, info.id);
        match ask(&path, info.file.clone(), command, None) {
            Ok(Answer::Shown { report, content }) => (report, content),
            // Of a graph which did not load.
            Ok(Answer::Report(report)) => (report, None),
            Ok(Answer::Error(error)) => return Err(error),
            Ok(other) => return Err(format!("unexpected answer: {other:?}")),
            Err(e) => return Err(format!("cannot ask session {}: {e}", info.id)),
        }
    };
    let view = match report.nodes.first().map(|n| &n.status) {
        Some(Status::Done { view, .. }) => Some(view.clone()),
        _ => None,
    };
    let done = view.is_some();
    let fetch = view.is_some_and(|view| command::fetches(view.as_deref(), parts));
    if let Some(fetched) = fetched {
        report.content = Some(shown(&info, options, *fetched)?);
    } else if fetch && report.error.is_none() && options.with.is_empty() && options.scope.is_none() {
        report.content = Some(content(&info, options)?);
    }
    let code = conclude(&report, json, |r| command::render_result(r, options.full));
    Ok(if code == 0 && !done {
        UNAVAILABLE
    } else {
        code
    })
}

/// Fetches part of a result, writing an image to a file.
fn content(info: &Info, options: &Show) -> Result<Shown, String> {
    let path = socket(&runtime_dir()?, info.id);
    let command = Command::Content(options.query.clone());
    let answer = ask(&path, info.file.clone(), command, None)
        .map_err(|e| format!("cannot ask session {}: {e}", info.id))?;
    match answer {
        Answer::Content(content) => shown(info, options, content),
        Answer::Error(error) => Err(error),
        other => Err(format!("unexpected answer: {other:?}")),
    }
}

/// What is shown of part of a result, writing an image to a file.
fn shown(info: &Info, options: &Show, content: Content) -> Result<Shown, String> {
    match content {
        Content::Table(table) => Ok(Shown::Table(table)),
        Content::Value(part) => Ok(Shown::Value(part)),
        Content::Plugin { plugin, content } => Ok(Shown::Plugin { plugin, content }),
        Content::Image {
            info: image,
            index,
            content,
        } => {
            let file = match &options.png {
                Some(file) => file.clone(),
                None => {
                    let mut name = format!("{}-{}", info.id, options.query.node);
                    for part in options.query.at.iter().chain([&index]) {
                        name += &format!("-{part}");
                    }
                    runtime_dir()?.join(name).with_extension("png")
                }
            };
            let (file, shapes) = write_image(&image, &content, file)?;
            Ok(Shown::Image {
                info: image,
                index,
                file: file.display().to_string(),
                shapes,
            })
        }
    }
}

/// Writes what is shown of an image, as `file` (or, for one drawn as SVG, next to
/// where that says); the file and how many shapes go on top of it.
fn write_image(
    info: &ImageInfo,
    content: &ImageContent,
    file: PathBuf,
) -> Result<(PathBuf, usize), String> {
    let failed =
        |file: &Path, e: &dyn std::fmt::Display| format!("cannot write {}: {e}", file.display());
    match content {
        ImageContent::Raster(pixels) => {
            pixels.validate()?;
            let range = info.range(pixels.dtype);
            let rgba = pixels.rgba(0, 0, pixels.width, pixels.height, range, |p| p);
            let out = std::fs::File::create(&file).map_err(|e| failed(&file, &e))?;
            let mut encoder =
                png::Encoder::new(std::io::BufWriter::new(out), pixels.width, pixels.height);
            encoder.set_color(png::ColorType::Rgba);
            encoder.set_depth(png::BitDepth::Eight);
            encoder
                .write_header()
                .and_then(|mut writer| writer.write_image_data(rgba.as_flattened()))
                .map_err(|e| failed(&file, &e))?;
            Ok((file, pixels.shapes.len()))
        }
        ImageContent::Svg { svg } => {
            let file = file.with_extension("svg");
            std::fs::write(&file, svg).map_err(|e| failed(&file, &e))?;
            Ok((file, 0))
        }
        ImageContent::Shapes { .. } | ImageContent::File { .. } => Err("this is no image".into()),
    }
}

/// Sends a command which is not answered with a report.
fn answer_of(target: &Target, command: Command) -> Result<Answer, String> {
    let info = find(target)?;
    same_python(&info)?;
    let path = socket(&runtime_dir()?, info.id);
    match ask(&path, info.file.clone(), command, None) {
        Ok(Answer::Error(error)) => Err(error),
        Ok(answer) => Ok(answer),
        Err(e) => Err(format!("cannot ask session {}: {e}", info.id)),
    }
}

pub fn act(
    target: &Target,
    action: NodeCommand,
    node: String,
    wait: f64,
    json: bool,
) -> Result<u8, String> {
    let report = on_session(target, Command::Act { action, node, wait })?;
    let code = conclude(&report, json, command::render);
    // Having been cancelled is what was asked for.
    Ok(match action {
        NodeCommand::Cancel | NodeCommand::Disable if code == FAILED => 0,
        _ => code,
    })
}

pub fn history(target: &Target, query: ContentQuery, full: bool, json: bool) -> Result<u8, String> {
    match answer_of(target, Command::Content(query))? {
        Answer::Content(Content::Table(table)) if json => print_json(&table),
        Answer::Content(Content::Table(table)) => {
            print(&command::render_table(&table, full));
        }
        other => return Err(format!("unexpected answer: {other:?}")),
    }
    Ok(0)
}

pub fn annotations(target: &Target, node: String, json: bool) -> Result<u8, String> {
    match answer_of(target, Command::Annotations { node })? {
        Answer::Annotations(report) if json => print_json(&report),
        Answer::Annotations(report) => print(&command::render_annotations(&report)),
        other => return Err(format!("unexpected answer: {other:?}")),
    }
    Ok(0)
}

pub fn metadata(
    target: &Target,
    action: Option<MetadataCommand>,
    json: bool,
) -> Result<u8, String> {
    let action = match action {
        None => MetadataAction::List,
        Some(MetadataCommand::Migrate { model }) => MetadataAction::Migrate { model },
        Some(MetadataCommand::Archive { model }) => MetadataAction::Archive { model },
    };
    match answer_of(target, Command::Metadata { action })? {
        Answer::Metadata(status) if json => print_json(&status),
        Answer::Metadata(status) => print(&command::render_metadata(&status)),
        Answer::Done(said) => print(&format!("{said}\n")),
        other => return Err(format!("unexpected answer: {other:?}")),
    }
    Ok(0)
}

pub fn database(
    target: &Target,
    action: Option<DatabaseCommand>,
    json: bool,
) -> Result<u8, String> {
    let change = action.map(|action| {
        use plexure_core::database::{TableAction, TableChange};
        let (action, table) = match action {
            DatabaseCommand::Drop { table } => (TableAction::Drop, table),
            DatabaseCommand::Prune { table } => (TableAction::Prune, table),
        };
        TableChange { action, table }
    });
    match answer_of(target, Command::Database { change })? {
        Answer::Database(inventory) if json => print_json(&inventory),
        Answer::Database(inventory) => print(&command::render_database(&inventory)),
        Answer::Done(said) => print(&format!("{said}\n")),
        other => return Err(format!("unexpected answer: {other:?}")),
    }
    Ok(0)
}

pub fn scope(target: &Target, action: ScopeAction, json: bool) -> Result<u8, String> {
    match answer_of(target, Command::Scope { action })? {
        Answer::Scopes(scopes) if json => print_json(&scopes),
        Answer::Scopes(scopes) => print(&command::render_scopes(&scopes)),
        other => return Err(format!("unexpected answer: {other:?}")),
    }
    Ok(0)
}

pub fn job(target: &Target, action: JobAction, json: bool) -> Result<u8, String> {
    match answer_of(target, Command::Job { action })? {
        Answer::Jobs(jobs) if json => print_json(&jobs),
        Answer::Jobs(jobs) => print(&command::render_jobs(&jobs)),
        other => return Err(format!("unexpected answer: {other:?}")),
    }
    Ok(0)
}

/// Has the session of `target` serve its web UI.
pub fn web_attach(target: &Target, host: IpAddr, port: u16) -> Result<u8, String> {
    match answer_of(target, Command::Serve { host, port })? {
        Answer::Serving { url } => print(&format!("{url}\n")),
        other => return Err(format!("unexpected answer: {other:?}")),
    }
    Ok(0)
}

pub fn logs(
    target: &Target,
    node: Option<String>,
    level: u32,
    tail: usize,
    json: bool,
) -> Result<u8, String> {
    match answer_of(target, Command::Logs { node, level, tail })? {
        Answer::Logs(records) if json => print_json(&records),
        Answer::Logs(records) => print(&command::render_logs(&records, &TimeZone::system())),
        other => return Err(format!("unexpected answer: {other:?}")),
    }
    Ok(0)
}

pub fn diagnose(target: &Target, json: bool) -> Result<u8, String> {
    match answer_of(target, Command::Diagnose)? {
        Answer::Done(report) if json => print_json(&report),
        Answer::Done(report) => print(&report),
        other => return Err(format!("unexpected answer: {other:?}")),
    }
    Ok(0)
}

pub fn runs(target: &Target, tail: usize, json: bool) -> Result<u8, String> {
    match answer_of(target, Command::Runs { tail })? {
        Answer::Runs {
            upcoming,
            running,
            ended,
            max_runs,
            queued,
        } if json => {
            let queue = serde_json::json!({"max_runs": max_runs, "queued": queued});
            print_json(
                &serde_json::json!({
                    "upcoming": upcoming,
                    "running": running,
                    "ended": ended,
                    "queue": queue,
                }),
            );
        }
        Answer::Runs {
            upcoming,
            running,
            ended,
            max_runs,
            queued,
        } => {
            let zone = TimeZone::system();
            print(&command::render_runs(&upcoming, &running, &ended, &zone));
            if let Some(line) = command::queue_line(max_runs, queued) {
                print(&format!("{line}\n"));
            }
        }
        other => return Err(format!("unexpected answer: {other:?}")),
    }
    Ok(0)
}

pub fn list(json: bool) -> Result<u8, String> {
    let all = sessions()?;
    if json {
        print_json(&all);
    } else if all.is_empty() {
        eprintln!("there are no sessions");
    } else {
        print(&format!(
            "{}\n",
            listed(&all).trim_start().replace("\n  ", "\n")
        ));
    }
    Ok(0)
}

/// Removes the images written for a session.
fn remove_images(id: u32) {
    let Ok(entries) = runtime_dir().and_then(|d| std::fs::read_dir(d).map_err(|e| e.to_string()))
    else {
        return;
    };
    let prefix = format!("{id}-");
    for path in entries.filter_map(|e| Some(e.ok()?.path())) {
        let image = path.extension().is_some_and(|x| x == "png" || x == "svg");
        let named = path.file_name().and_then(|n| n.to_str());
        if image && named.is_some_and(|n| n.starts_with(&prefix)) {
            let _ = std::fs::remove_file(path);
        }
    }
}

/// Ends the headless session of `target`, or with `all` every one.
pub fn stop(target: &Target, all: bool) -> Result<u8, String> {
    let chosen = if all {
        let mut all = sessions()?;
        all.retain(|s| s.kind == SessionKind::Headless);
        all
    } else {
        vec![find(target)?]
    };
    for info in chosen {
        let path = socket(&runtime_dir()?, info.id);
        match ask(&path, None, Command::Stop, Some(HELLO_TIMEOUT)) {
            Ok(Answer::Stopped) => {}
            Ok(Answer::Error(error)) => return Err(error),
            Ok(other) => return Err(format!("unexpected answer: {other:?}")),
            Err(e) => return Err(format!("cannot stop session {}: {e}", info.id)),
        }
        if let Some(log) = &info.log {
            let _ = std::fs::remove_file(log);
        }
        remove_images(info.id);
        print(&format!("stopped session {}\n", info.id));
    }
    Ok(0)
}
