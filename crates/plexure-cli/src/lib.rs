//! Implementation of the `plexure` command line tool.

pub mod web;

use clap::{Parser, Subcommand};
use plexure_core::Graph;
use std::net::IpAddr;
use std::path::{Path, PathBuf};

/// plexure command line tool.
#[derive(Debug, Parser)]
#[command(version, about)]
pub struct Cli {
    #[command(subcommand)]
    pub command: Command,
}

#[derive(Debug, Subcommand)]
pub enum Command {
    /// Open the native desktop UI.
    Ui {
        /// Graph to show: a JSON file (see `plexure.save_graph`) or a Python script
        /// defining nodes (run with `$PLEXURE_PYTHON`, default `python3`).
        graph: Option<PathBuf>,
    },
    /// Serve the web UI.
    Web {
        /// Address to listen on.
        #[arg(long, default_value = "127.0.0.1")]
        host: IpAddr,
        /// Port to listen on (0 picks a free port).
        #[arg(long, short, default_value_t = 8080)]
        port: u16,
        /// Graph to show: a JSON file (see `plexure.save_graph`) or a Python script
        /// defining nodes (run with `$PLEXURE_PYTHON`, default `python3`).
        graph: Option<PathBuf>,
    },
}

/// Python snippet that runs a script and saves the global graph it built.
const RUN_SCRIPT: &str = "import runpy, sys, plexure; \
runpy.run_path(sys.argv[1], run_name='__plexure__'); plexure.save_graph(sys.argv[2])";

/// Runs a Python script (with `$PLEXURE_PYTHON`, default `python3`, which must be
/// able to `import plexure`) and returns the graph it defined.
fn graph_from_script(script: &Path) -> Result<Graph, String> {
    let python = std::env::var_os("PLEXURE_PYTHON").unwrap_or_else(|| "python3".into());
    let dir = std::env::temp_dir().join(format!("plexure-{}", std::process::id()));
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let out = dir.join("graph.json");
    let status = std::process::Command::new(&python)
        .args(["-c", RUN_SCRIPT])
        .arg(script)
        .arg(&out)
        .status()
        .map_err(|e| format!("cannot run {}: {e}", python.to_string_lossy()))?;
    let result = if status.success() {
        load_json(&out)
    } else {
        Err(format!("{} failed ({status})", script.display()))
    };
    let _ = std::fs::remove_dir_all(&dir);
    result
}

fn load_json(path: &Path) -> Result<Graph, String> {
    let json = std::fs::read_to_string(path)
        .map_err(|e| format!("cannot read {}: {e}", path.display()))?;
    Graph::from_json(&json).map_err(|e| format!("{}: {e}", path.display()))
}

/// Loads the graph to show: from a graph JSON file, or by running a Python
/// script (`*.py`). No path means an empty graph.
pub fn load_graph(path: Option<&Path>) -> Result<Graph, String> {
    match path {
        None => Ok(Graph::new()),
        Some(p) if p.extension().is_some_and(|e| e == "py") => graph_from_script(p),
        Some(p) => load_json(p),
    }
}

/// Runs the native egui app, showing `graph`.
pub fn run_ui(graph: Graph) -> eframe::Result {
    eframe::run_native(
        plexure_ui::APP_TITLE,
        eframe::NativeOptions::default(),
        Box::new(|_cc| Ok(Box::new(plexure_ui::PlexureApp::new(graph)))),
    )
}
