//! Implementation of the `plexure` command line tool.

pub mod client;
pub mod control;
pub mod export;
pub mod results_db;
pub mod session;
pub mod source;
pub mod state_db;
pub mod stats;
pub mod ui;
pub mod web;

use crate::client::Target;
use clap::{Parser, Subcommand, ValueEnum};
use plexure_core::agent::Agent;
use plexure_core::command::Assignment;
use std::net::IpAddr;
use std::path::PathBuf;

/// Plexure command line tool.
#[derive(Debug, Parser)]
#[command(version, about)]
pub struct Cli {
    #[command(subcommand)]
    pub command: Command,
}

/// What can be done to a table of metadata whose model changed.
#[derive(Debug, Subcommand)]
pub enum MetadataCommand {
    /// Make what the database has fit the fields the model has now: new ones get
    /// the default for the records there are, those which are gone are left in the
    /// database. For other changes use `archive`.
    Migrate {
        /// The name of the model, the class.
        model: String,
    },
    /// Put the records (and drafts) made for the old model aside in tables of
    /// their own, which are kept, for the model to start anew.
    Archive {
        /// The name of the model, the class.
        model: String,
    },
}

/// What can be done to the database of results.
#[derive(Debug, Subcommand)]
pub enum DatabaseCommand {
    /// Delete a table of results which the file does not use (of another version of
    /// a node, of a node which is gone, or of another script), with the files of its
    /// results; or an archived copy of records. Tables of metadata are archived with
    /// `plexure metadata archive`, and the tables of the file's nodes are cleared
    /// with `plexure clear`.
    Drop {
        /// The name of the table, as `plexure database` lists it.
        table: String,
    },
    /// Delete the rows of other versions of the code from the table of a node of
    /// the file with `version="auto"`, with their files.
    Prune {
        /// The name of the table, as `plexure database` lists it.
        table: String,
    },
}

/// What can be done to the scopes of a file, named by their paths, such as
/// `Default/tuning`.
#[derive(Debug, Subcommand)]
pub enum ScopeCommand {
    /// Make a scope, and the scopes above it which are missing. Values go into a
    /// scope with `plexure set --scope`.
    Create {
        /// The path of the scope.
        path: String,
    },
    /// Give a scope another name; the scopes below it follow.
    Rename {
        /// The path of the scope.
        path: String,
        /// Its new name, not a path.
        name: String,
    },
    /// Move a scope with what is below it below another scope (`/` is the
    /// top): it then takes the values of its new parent. Refused below itself,
    /// and next to a scope of its name.
    Move {
        /// The path of the scope.
        path: String,
        /// The scope to put it below.
        to: String,
    },
    /// Delete a scope; the scopes and the tabs of UIs below it move up to its
    /// parent. Refused while a job uses it.
    Delete {
        /// The path of the scope.
        path: String,
    },
}

/// What can be done to a job which is listed: run, pause and resume it, and
/// decide on the files it would write over others.
#[derive(Debug, Subcommand)]
pub enum JobSub {
    /// Run a job from its first combination: how a job the file declares with
    /// `plexure.job` is started (it waits until then, unless the file makes it
    /// automatic), and how a finished one is run again.
    Run {
        /// The job, as `plexure job` lists it.
        id: u64,
        #[command(flatten)]
        target: Target,
        #[command(flatten)]
        output: Output,
    },
    /// Have a job start no more combinations (what is underway finishes).
    Pause {
        /// The job.
        id: u64,
        #[command(flatten)]
        target: Target,
        #[command(flatten)]
        output: Output,
    },
    /// Have a paused job go on.
    Resume {
        /// The job.
        id: u64,
        #[command(flatten)]
        target: Target,
        #[command(flatten)]
        output: Output,
    },
    /// Write the files of a job which exist with other contents (`plexure job`
    /// lists them as pending), replacing them: those named, else all. Ask the
    /// user first.
    Confirm {
        /// The job.
        id: u64,
        /// Paths as `plexure job` lists them, relative to the job's base
        /// directory.
        paths: Vec<String>,
        #[command(flatten)]
        target: Target,
        #[command(flatten)]
        output: Output,
    },
    /// Drop those files without writing them.
    Discard {
        /// The job.
        id: u64,
        paths: Vec<String>,
        #[command(flatten)]
        target: Target,
        #[command(flatten)]
        output: Output,
    },
}

#[derive(Debug, Subcommand)]
pub enum Command {
    /// Print the user documentation: decorators, types and examples.
    Docs,
    /// Help AI coding agents work with Plexure.
    Agent {
        #[command(subcommand)]
        command: AgentCommand,
    },
    /// Get Pyodide, which browser nodes need and Plexure does not distribute. Runs
    /// `$PLEXURE_PYTHON`.
    Pyodide {
        #[command(subcommand)]
        command: PyodideCommand,
    },
    /// Start a session of a file in the background, which `set`, `show` and the
    /// other commands talk to. It imports with `$PLEXURE_PYTHON`.
    Start {
        /// Python file defining the nodes.
        script: PathBuf,
        /// The SQLite file for the results of `persist` nodes.
        #[arg(long, value_name = "FILE")]
        database: Option<PathBuf>,
        /// The directory for the files of `persist` results.
        #[arg(long, value_name = "DIRECTORY")]
        data_storage: Option<PathBuf>,
        /// How many node functions are computed at once at the most, whatever a UI
        /// chooses (default 2, or what the UI chose). The others wait, what is in
        /// front in a UI first.
        #[arg(long, value_name = "N", value_parser = clap::value_parser!(u32).range(1..=64))]
        max_runs: Option<u32>,
        /// Keep no spare worker which has the libraries imported ahead of a reload,
        /// for a file which sets something up before importing them.
        #[arg(long)]
        no_spare: bool,
        /// Stop the session after this many minutes without commands or runs
        /// (0: never).
        #[arg(long, value_name = "MINUTES", default_value_t = 240.0)]
        idle_timeout: f64,
        #[command(flatten)]
        wait: Timeout,
        #[command(flatten)]
        output: Output,
    },
    /// Give parameters values, all at once, and wait for what that computes.
    Set {
        /// `NAME=VALUE`, the name being that of a parameter or `node.input`.
        #[arg(value_name = "NAME=VALUE", value_parser = client::assignment,
              required = true)]
        values: Vec<Assignment>,
        /// Give them in this scope (a path such as `Sweep`, made if it is
        /// missing; see `plexure scope`), else in `Default`.
        #[arg(long, value_name = "PATH")]
        scope: Option<String>,
        #[command(flatten)]
        target: Target,
        #[command(flatten)]
        wait: Timeout,
        #[command(flatten)]
        output: Output,
    },
    /// Print the result of a node, waiting for it: rows of a data frame, and an
    /// image or plot as a PNG file.
    Show {
        node: String,
        /// Do not shorten long results.
        #[arg(long)]
        full: bool,
        /// A part of a structured result: which child to take, from the result
        /// down, such as `1.0`.
        #[arg(long, value_name = "PATH", value_parser = client::path)]
        at: Option<std::vec::Vec<u64>>,
        /// List the parts of a structured result.
        #[arg(long)]
        tree: bool,
        /// The most rows of a data frame.
        #[arg(long, default_value_t = 20)]
        rows: u32,
        /// The first row of a data frame, or part of a value.
        #[arg(long, default_value_t = 0)]
        offset: u64,
        /// The column to sort a data frame by.
        #[arg(long, value_name = "COLUMN")]
        sort: Option<String>,
        /// Sort from the largest down.
        #[arg(long, requires = "sort")]
        desc: bool,
        /// Which image of a batch.
        #[arg(long, default_value_t = 0)]
        index: u64,
        /// Where to write an image.
        #[arg(long, value_name = "FILE")]
        png: Option<PathBuf>,
        /// Of the result of a plugin: what the plugin takes, as `KEY=VALUE`. For
        /// a GStreamer pipeline `element=bin/name` also lists the pads and
        /// properties of that element, and `play=SECONDS` plays it that long
        /// first, to see what negotiation comes to (it is stopped again).
        #[arg(short, long = "option", value_name = "KEY=VALUE", value_parser = parse_option)]
        options: Vec<(String, String)>,
        /// Compute it with this value instead of the session's, `NAME=VALUE` as
        /// `plexure set` takes it (the session's values do not change). Repeat
        /// it for more.
        #[arg(long, value_name = "NAME=VALUE", value_parser = client::assignment)]
        with: Vec<Assignment>,
        /// Compute it with the values of this scope (a path such as `Sweep`;
        /// see `plexure scope`) instead of those of `Default`; `--with` values
        /// are put below it.
        #[arg(long, value_name = "PATH")]
        scope: Option<String>,
        #[command(flatten)]
        target: Target,
        #[command(flatten)]
        wait: Timeout,
        #[command(flatten)]
        output: Output,
    },
    /// Wait until a node, or all of them, are not underway.
    Wait {
        node: Option<String>,
        #[command(flatten)]
        target: Target,
        #[command(flatten)]
        wait: Timeout,
        #[command(flatten)]
        output: Output,
    },
    /// Print the parameters of a session and how its nodes are.
    Status {
        #[command(flatten)]
        target: Target,
        #[command(flatten)]
        output: Output,
    },
    /// Confirm the call of a `confirm=True` node which a node waits for. Ask the
    /// user first: it is there for them to decide.
    Confirm {
        #[command(flatten)]
        act: Act,
    },
    /// Ask the run of a node to stop.
    Cancel {
        #[command(flatten)]
        act: Act,
    },
    /// Compute a node and what depends on it again.
    Recompute {
        #[command(flatten)]
        act: Act,
    },
    /// Run a node which was cancelled after all.
    Resume {
        #[command(flatten)]
        act: Act,
    },
    /// Remove what is stored of a node and of what depends on it: its results in
    /// the database (`persist`, files included) and in memory (`cache`). What is shown
    /// stays until the node is computed again.
    Clear {
        #[command(flatten)]
        act: Act,
    },
    /// Switch a node off: it and what takes from it are not computed, until
    /// `enable`, also after a restart.
    Disable {
        #[command(flatten)]
        act: Act,
    },
    /// Switch a node which was disabled on again. One disabled in the code
    /// (`@node(disable=True)`) cannot be.
    Enable {
        #[command(flatten)]
        act: Act,
    },
    /// Print the stored results of a `persist` node.
    History {
        node: String,
        /// The most rows.
        #[arg(long, default_value_t = 20)]
        rows: u32,
        /// The first row.
        #[arg(long, default_value_t = 0)]
        offset: u64,
        /// The column to sort by.
        #[arg(long, value_name = "COLUMN")]
        sort: Option<String>,
        /// Sort from the largest down.
        #[arg(long, requires = "sort")]
        desc: bool,
        /// Do not shorten long values.
        #[arg(long)]
        full: bool,
        #[command(flatten)]
        target: Target,
        #[command(flatten)]
        output: Output,
    },
    /// Print what the user drew on the images of a node, for the current values.
    Annotations {
        node: String,
        #[command(flatten)]
        target: Target,
        #[command(flatten)]
        output: Output,
    },
    /// List the tables of metadata of the file (what the user enters on images and
    /// so on) with their records and what is not saved, and those the database
    /// has records for which the file does not use. After a model changed, `migrate`
    /// and `archive` deal with the records made for the old one.
    Metadata {
        #[command(subcommand)]
        action: Option<MetadataCommand>,
        #[command(flatten)]
        target: Target,
        #[command(flatten)]
        output: Output,
    },
    /// List the tables of the database of results of the file: of its `persist`
    /// nodes, also of other versions and of other scripts sharing the database, of
    /// metadata, archived records and recent values, with their rows, the size of
    /// their files and whether the file uses them. `drop` deletes one.
    Database {
        #[command(subcommand)]
        action: Option<DatabaseCommand>,
        #[command(flatten)]
        target: Target,
        #[command(flatten)]
        output: Output,
    },
    /// Print what Python's `logging` recorded.
    Logs {
        /// Only of this node.
        #[arg(long)]
        node: Option<String>,
        /// The least level.
        #[arg(long, value_enum, default_value_t = Level::Debug)]
        level: Level,
        /// The most records, of the latest.
        #[arg(long, default_value_t = 50)]
        tail: usize,
        #[command(flatten)]
        target: Target,
        #[command(flatten)]
        output: Output,
    },
    /// List the scopes of the file, named sets of values in a tree (a scope
    /// takes the values it does not set from the one above it), or make, rename,
    /// move or delete one. `plexure set --scope` gives them values. Values are
    /// shown as the scopes set them themselves.
    Scope {
        #[command(subcommand)]
        action: Option<ScopeCommand>,
        #[command(flatten)]
        target: Target,
        #[command(flatten)]
        output: Output,
    },
    /// Print the runs underway and those which ended.
    Runs {
        /// The most of those which ended.
        #[arg(long, default_value_t = 20)]
        tail: usize,
        #[command(flatten)]
        target: Target,
        #[command(flatten)]
        output: Output,
    },
    /// Say what the session and its Python worker are doing: the state of each
    /// node, the runs underway, the last messages and where each thread of the
    /// worker is. For when a node does not finish.
    Diagnose {
        #[command(flatten)]
        target: Target,
        #[command(flatten)]
        output: Output,
    },
    /// Compute nodes which keep results (`cache` or `persist`) for every
    /// combination of values of their parameters, in the background, without
    /// changing the values of the session: `plexure job fit p=1,2,3 q=0:1:0.25
    /// mode=*` (values separated by commas, `START:STOP:STEP`, or `*` for every
    /// choice). Without nodes, list the jobs of the file, with the files they
    /// would not overwrite without asking (`plexure job confirm ID`). Jobs the
    /// file declares with `plexure.job` are marked as from the code: they are
    /// run with `plexure job run ID`, paused, resumed and ended (`--cancel ID`,
    /// which only stops them) like the others, but not changed or deleted.
    #[command(alias = "sweep", args_conflicts_with_subcommands = true)]
    Job {
        #[command(subcommand)]
        files: Option<JobSub>,
        /// The nodes to compute, separated by commas.
        nodes: Option<String>,
        /// The values of a parameter, as `NAME=VALUES`; parameters not given
        /// keep the value they have in the scope of the job.
        #[arg(value_name = "NAME=VALUES", requires = "nodes")]
        values: Vec<String>,
        /// The scope the job is in: its combinations take the values of that
        /// scope (a path such as `Sweep`, made if it is missing; see
        /// `plexure scope`), else those of `Default`. A job run once keeps
        /// the values the scope had when it started; a saved one starts over
        /// when the scope, or one above it, changes.
        #[arg(long, value_name = "PATH", requires = "nodes")]
        scope: Option<String>,
        /// A node with `confirm=True` the job may run without asking, in
        /// every combination; each it would run has to be given. Ask the user
        /// first.
        #[arg(long, value_name = "NODE")]
        confirm: Vec<String>,
        /// How many combinations are computed at a time.
        #[arg(long, default_value_t = 1, value_parser = clap::value_parser!(u32).range(1..))]
        parallel: u32,
        /// Also with more than 1000 combinations.
        #[arg(long)]
        yes: bool,
        /// Keep the job with the file, in its database of results, as an
        /// automatic one which runs whenever the session is idle, instead of
        /// running it once.
        #[arg(long, requires = "nodes")]
        save: bool,
        /// End the job with this id instead (one declared in the code only
        /// stops, and can be run again).
        #[arg(long, value_name = "ID", conflicts_with = "nodes")]
        cancel: Option<u64>,
        #[command(flatten)]
        target: Target,
        #[command(flatten)]
        output: Output,
    },
    /// List the sessions.
    Sessions {
        #[command(flatten)]
        output: Output,
    },
    /// Import the file of a session again. Other commands do so by themselves if
    /// it changed, but not for modules it imports.
    Reload {
        #[command(flatten)]
        target: Target,
        #[command(flatten)]
        wait: Timeout,
        #[command(flatten)]
        output: Output,
    },
    /// End a session.
    Stop {
        /// All of them.
        #[arg(long, conflicts_with_all = ["script", "session"])]
        all: bool,
        #[command(flatten)]
        target: Target,
    },
    /// The background process of `start`.
    #[command(hide = true)]
    Serve {
        script: PathBuf,
        #[arg(long)]
        log: Option<PathBuf>,
        #[arg(long)]
        database: Option<PathBuf>,
        #[arg(long)]
        data_storage: Option<PathBuf>,
        #[arg(long)]
        max_runs: Option<u32>,
        #[arg(long)]
        no_spare: bool,
        #[arg(long, default_value_t = 0.0)]
        idle_timeout: f64,
    },
    /// Open the native desktop UI.
    Ui {
        /// Python file defining the nodes, imported and run with `$PLEXURE_PYTHON`
        /// (default `python3`). Without it, choose one in the file browser.
        script: Option<PathBuf>,
        /// Directory the file browser shows.
        #[arg(long, value_name = "DIRECTORY", default_value = ".")]
        root: PathBuf,
        /// The SQLite file for the results of `persist` nodes (default:
        /// `$PLEXURE_DATABASE`, else one of the script's own).
        #[arg(long, value_name = "FILE")]
        database: Option<PathBuf>,
        /// The directory for the files of `persist` results (default:
        /// `$PLEXURE_DATA_STORAGE`, else one below `$XDG_DATA_HOME` for the
        /// database).
        #[arg(long, value_name = "DIRECTORY")]
        data_storage: Option<PathBuf>,
        /// How many node functions are computed at once at the most, whatever a UI
        /// chooses (default 2, or what the UI chose). The others wait, what is in
        /// front in a UI first.
        #[arg(long, value_name = "N", value_parser = clap::value_parser!(u32).range(1..=64))]
        max_runs: Option<u32>,
        /// Keep no spare worker which has the libraries imported ahead of a reload,
        /// for a file which sets something up before importing them.
        #[arg(long)]
        no_spare: bool,
    },
    /// Serve the web UI.
    Web {
        /// Address to listen on.
        #[arg(long, default_value = "127.0.0.1")]
        host: IpAddr,
        /// Port to listen on (0 picks a free port).
        #[arg(long, short, default_value_t = 8080)]
        port: u16,
        /// Python file defining the nodes, imported and run with `$PLEXURE_PYTHON`
        /// (default `python3`). Without it, choose one in the file browser.
        script: Option<PathBuf>,
        /// Directory the file browser shows. Anyone who can reach the server can
        /// run any Python file below it.
        #[arg(long, value_name = "DIRECTORY", default_value = ".")]
        root: PathBuf,
        /// Let the web UI choose another root even for requests from other
        /// machines, with which anyone who can reach the server can run any
        /// Python file on this one. Without it, only on this machine and only
        /// when listening there.
        #[arg(long)]
        allow_root_change: bool,
        /// The SQLite file for the results of `persist` nodes (default:
        /// `$PLEXURE_DATABASE`, else one of the script's own).
        #[arg(long, value_name = "FILE")]
        database: Option<PathBuf>,
        /// The directory for the files of `persist` results (default:
        /// `$PLEXURE_DATA_STORAGE`, else one below `$XDG_DATA_HOME` for the
        /// database).
        #[arg(long, value_name = "DIRECTORY")]
        data_storage: Option<PathBuf>,
        /// How many node functions are computed at once at the most, whatever a UI
        /// chooses (default 2, or what the UI chose). The others wait, what is in
        /// front in a UI first.
        #[arg(long, value_name = "N", value_parser = clap::value_parser!(u32).range(1..=64))]
        max_runs: Option<u32>,
        /// Keep no spare worker which has the libraries imported ahead of a reload,
        /// for a file which sets something up before importing them.
        #[arg(long)]
        no_spare: bool,
        /// Have a session which is there (of the commands, or of the native UI)
        /// serve the web UI too, and print where: that of `SCRIPT`, else of
        /// `--session`, else the only one of a file below the current directory.
        #[arg(long, conflicts_with_all = ["root", "allow_root_change", "database", "data_storage", "max_runs", "no_spare"])]
        attach: bool,
        /// With `--attach`: the session with this id.
        #[arg(
            long,
            value_name = "ID",
            requires = "attach",
            conflicts_with = "script"
        )]
        session: Option<u32>,
    },
}

/// What the commands doing something with a node take.
#[derive(Debug, clap::Args)]
pub struct Act {
    pub node: String,
    #[command(flatten)]
    pub target: Target,
    #[command(flatten)]
    pub wait: Timeout,
    #[command(flatten)]
    pub output: Output,
}

/// A level of Python's `logging`.
#[derive(Clone, Copy, Debug, ValueEnum)]
pub enum Level {
    Debug,
    Info,
    Warning,
    Error,
}

impl Level {
    /// Python's number of it.
    pub fn number(self) -> u32 {
        match self {
            Self::Debug => 10,
            Self::Info => 20,
            Self::Warning => 30,
            Self::Error => 40,
        }
    }
}

/// How long a command waits.
#[derive(Debug, clap::Args)]
pub struct Timeout {
    /// The most seconds to wait; what is underway then goes on.
    #[arg(long, value_name = "SECONDS", default_value_t = 60.0)]
    pub timeout: f64,
}

/// How a command says what it found.
#[derive(Debug, clap::Args)]
pub struct Output {
    /// As JSON.
    #[arg(long)]
    pub json: bool,
}

#[derive(Debug, Subcommand)]
pub enum PyodideCommand {
    /// Download the files of Pyodide (or take them from a directory), check their
    /// hashes and keep them in the user's cache.
    Fetch {
        /// A directory the files listed by `--show-urls` were downloaded into,
        /// instead of downloading them.
        #[arg(long, value_name = "DIRECTORY", conflicts_with = "url")]
        from: Option<PathBuf>,
        /// Where to download from, such as a mirror (default:
        /// `$PLEXURE_PYODIDE_URL`, else Pyodide's own on jsDelivr).
        #[arg(long)]
        url: Option<String>,
        /// Only print the links of the files, to download them yourself.
        #[arg(long, conflicts_with = "from")]
        show_urls: bool,
    },
}

impl PyodideCommand {
    /// The arguments of `python -m plexure._pyodide`.
    pub fn args(&self) -> Vec<std::ffi::OsString> {
        let Self::Fetch {
            from,
            url,
            show_urls,
        } = self;
        let mut args = vec!["fetch".into()];
        if let Some(from) = from {
            args.extend(["--from".into(), from.into()]);
        }
        if let Some(url) = url {
            args.extend(["--url".into(), url.into()]);
        }
        if *show_urls {
            args.push("--show-urls".into());
        }
        args
    }
}

#[derive(Debug, Subcommand)]
pub enum AgentCommand {
    /// Install the user documentation as a skill of a project, in the directory
    /// where the agent looks for it.
    Setup {
        agent: AgentName,
        /// The project directory.
        #[arg(long, value_name = "DIRECTORY", default_value = ".")]
        dir: PathBuf,
        /// Replace a skill file that Plexure did not write.
        #[arg(long)]
        force: bool,
    },
    /// Write the skills a project has again, for every agent, e.g. after upgrading
    /// Plexure.
    Update {
        /// The project directory.
        #[arg(long, value_name = "DIRECTORY", default_value = ".")]
        dir: PathBuf,
        /// Replace skill files that Plexure did not write.
        #[arg(long)]
        force: bool,
    },
}

/// [`Agent`], as an argument.
#[derive(Clone, Copy, Debug, ValueEnum)]
pub enum AgentName {
    /// Claude Code: `.claude/skills/`.
    Claude,
    /// pi: `.pi/skills/`.
    Pi,
}

impl From<AgentName> for Agent {
    fn from(name: AgentName) -> Self {
        match name {
            AgentName::Claude => Self::Claude,
            AgentName::Pi => Self::Pi,
        }
    }
}

/// `KEY=VALUE`, for `--option`.
fn parse_option(text: &str) -> Result<(String, String), String> {
    text.split_once('=')
        .map(|(key, value)| (key.to_owned(), value.to_owned()))
        .ok_or_else(|| format!("`{text}` is not KEY=VALUE"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use clap::CommandFactory;

    #[test]
    fn arguments_are_consistent() {
        Cli::command().debug_assert();
    }
}
