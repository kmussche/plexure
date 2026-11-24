//! Implementation of the `plexure` command line tool.

pub mod source;
pub mod ui;
pub mod web;

use clap::{Parser, Subcommand};
use std::net::IpAddr;
use std::path::PathBuf;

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
        /// Start out watching the graph file for changes, reloading it on each change.
        #[arg(long)]
        watch: bool,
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
        /// Start out watching the graph file for changes, reloading it on each change.
        #[arg(long)]
        watch: bool,
    },
}
