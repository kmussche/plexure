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
        /// Compute graph JSON to show, e.g. written by `plexure.save_graph(...)`.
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
        /// Compute graph JSON to show, e.g. written by `plexure.save_graph(...)`.
        graph: Option<PathBuf>,
    },
}

/// Reads and validates a graph JSON file (no file means an empty graph).
pub fn load_graph(path: Option<&Path>) -> Result<Graph, String> {
    let Some(path) = path else {
        return Ok(Graph::new());
    };
    let json = std::fs::read_to_string(path)
        .map_err(|e| format!("cannot read {}: {e}", path.display()))?;
    Graph::from_json(&json).map_err(|e| format!("{}: {e}", path.display()))
}

/// Runs the native egui app, showing `graph`.
pub fn run_ui(graph: Graph) -> eframe::Result {
    eframe::run_native(
        plexure_ui::APP_TITLE,
        eframe::NativeOptions::default(),
        Box::new(|_cc| Ok(Box::new(plexure_ui::PlexureApp::new(graph)))),
    )
}
