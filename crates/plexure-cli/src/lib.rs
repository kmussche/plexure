//! Implementation of the `plexure` command line tool.

pub mod session;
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
        /// Python file defining the nodes, imported and run with `$PLEXURE_PYTHON`
        /// (default `python3`). Without it, choose one in the file browser.
        script: Option<PathBuf>,
        /// Start out watching the file for changes, reloading it on each change.
        #[arg(long)]
        watch: bool,
        /// Directory the file browser shows.
        #[arg(long, value_name = "DIRECTORY", default_value = ".")]
        root: PathBuf,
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
        /// Start out watching the file for changes, reloading it on each change.
        #[arg(long)]
        watch: bool,
        /// Directory the file browser shows. Anyone who can reach the server can
        /// run any Python file below it.
        #[arg(long, value_name = "DIRECTORY", default_value = ".")]
        root: PathBuf,
    },
}
