//! Implementation of the `plexure` command line tool.

pub mod results_db;
pub mod session;
pub mod source;
pub mod state_db;
pub mod stats;
pub mod ui;
pub mod web;

use clap::{Parser, Subcommand, ValueEnum};
use plexure_core::agent::Agent;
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
    /// Print the user documentation: decorators, types and examples.
    Docs,
    /// Help AI coding agents work with plexure.
    Agent {
        #[command(subcommand)]
        command: AgentCommand,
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
    },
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
        /// Replace a skill file that plexure did not write.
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
