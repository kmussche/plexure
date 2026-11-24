//! Implementation of the `plexure` command line tool.

pub mod web;

use clap::{Parser, Subcommand};
use std::net::IpAddr;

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
    Ui,
    /// Serve the web UI.
    Web {
        /// Address to listen on.
        #[arg(long, default_value = "127.0.0.1")]
        host: IpAddr,
        /// Port to listen on (0 picks a free port).
        #[arg(long, short, default_value_t = 8080)]
        port: u16,
    },
}

/// Runs the native egui app.
pub fn run_ui() -> eframe::Result {
    eframe::run_native(
        plexure_ui::APP_TITLE,
        eframe::NativeOptions::default(),
        Box::new(|_cc| Ok(Box::new(plexure_ui::PlexureApp::default()))),
    )
}
