//! The right end of the toolbar: how fast egui is drawing, and the memory used.

use egui::{Context, Ui};
use plexure_core::{Stats, format_bytes};
use std::collections::VecDeque;
use std::time::Duration;

/// Seconds between asking how much memory is used.
const INTERVAL: f64 = 1.0;

#[derive(Debug, Default)]
pub(crate) struct Status {
    /// When the frames of the last second were drawn.
    frames: VecDeque<f64>,
    asked: Option<f64>,
    pub stats: Option<Stats>,
}

impl Status {
    /// Notes a frame drawn at `now`.
    fn frame(&mut self, now: f64) {
        self.frames.push_back(now);
        while self.frames.front().is_some_and(|&t| now - t >= 1.0) {
            self.frames.pop_front();
        }
    }

    /// The frames drawn in the last second. egui only draws when something changes,
    /// so this is low while nothing happens.
    fn fps(&self) -> usize {
        self.frames.len()
    }

    /// Whether to ask for the memory used again.
    pub fn due(&mut self, now: f64) -> bool {
        let due = self.asked.is_none_or(|t| now - t >= INTERVAL);
        if due {
            self.asked = Some(now);
        }
        due
    }
}

/// The parts of the memory used, as lines of the tooltip; `web` if the app runs in a
/// browser, and plexure itself on its server.
pub(crate) fn breakdown(stats: &Stats, web: bool) -> Vec<String> {
    let size = |bytes: Option<u64>, otherwise: &str| {
        bytes.map_or_else(|| otherwise.to_owned(), format_bytes)
    };
    let app = if web {
        "plexure server (Rust)"
    } else {
        "plexure (Rust)"
    };
    let mut lines = vec![
        format!("{app}: {}", size(stats.app, "unknown")),
        format!("Python session: {}", size(stats.python, "not running")),
    ];
    if let Some(vram) = stats.vram {
        lines.push(format!("Python VRAM: {}", format_bytes(vram)));
    }
    if let Some(browser) = stats.browser {
        let what = if browser.wasm_only {
            "Browser page (WebAssembly memory only)"
        } else {
            "Browser page"
        };
        lines.push(format!("{what}: {}", format_bytes(browser.bytes)));
    }
    // Part of the page, if the browser measured all of that.
    let included = stats.browser.is_some_and(|b| !b.wasm_only);
    for (alone, within, bytes) in [
        ("Pyodide worker", "of which Pyodide worker", stats.pyodide),
        (
            "Spare Pyodide worker",
            "of which spare Pyodide worker",
            stats.pyodide_spare,
        ),
    ] {
        if let Some(bytes) = bytes {
            let what = if included { within } else { alone };
            let size = format_bytes(bytes);
            lines.push(format!("{what} (WebAssembly memory): {size}"));
        }
    }
    lines
}

/// Draws from right to left.
pub(crate) fn show(status: &mut Status, ui: &mut Ui) {
    let now = ui.input(|i| i.time);
    status.frame(now);
    let web = cfg!(target_arch = "wasm32");
    // As wide as it gets, so that nothing moves as the number changes.
    ui.add_sized(
        [48.0, ui.spacing().interact_size.y],
        egui::Label::new(format!("{} fps", status.fps())),
    )
    .on_hover_text("Frames drawn in the last second: egui only draws when needed");
    if let Some(stats) = &status.stats
        && let Some(ram) = stats.ram()
    {
        ui.label(format_bytes(ram)).on_hover_ui(|ui| {
            ui.strong("Memory in use (RAM)");
            for line in breakdown(stats, web) {
                ui.label(line);
            }
        });
    }
}

/// Keeps the numbers up to date while nothing else happens.
pub(crate) fn keep_up(ctx: &Context) {
    ctx.request_repaint_after(Duration::from_secs_f64(INTERVAL));
}

#[cfg(test)]
mod tests {
    use super::*;
    use plexure_core::BrowserMemory;

    #[test]
    fn frames_of_the_last_second_are_counted() {
        let mut status = Status::default();
        for i in 0..30 {
            status.frame(f64::from(i) / 10.0);
        }
        assert_eq!(status.fps(), 10);
        status.frame(10.0);
        assert_eq!(status.fps(), 1);
    }

    #[test]
    fn the_breakdown_says_what_is_known() {
        let mut stats = Stats {
            app: Some(10 << 20),
            ..Stats::default()
        };
        assert_eq!(
            breakdown(&stats, false),
            ["plexure (Rust): 10 MB", "Python session: not running"]
        );
        stats.python = Some(2 << 30);
        stats.vram = Some(0);
        stats.browser = Some(BrowserMemory {
            bytes: 5 << 20,
            wasm_only: true,
        });
        assert_eq!(
            breakdown(&stats, true),
            [
                "plexure server (Rust): 10 MB",
                "Python session: 2.0 GB",
                "Python VRAM: 0 MB",
                "Browser page (WebAssembly memory only): 5 MB",
            ]
        );
        stats.pyodide = Some(3 << 20);
        stats.pyodide_spare = Some(4 << 20);
        assert_eq!(
            breakdown(&stats, true)[4..],
            [
                "Pyodide worker (WebAssembly memory): 3 MB",
                "Spare Pyodide worker (WebAssembly memory): 4 MB",
            ]
        );
        stats.browser = Some(BrowserMemory {
            bytes: 9 << 20,
            wasm_only: false,
        });
        assert_eq!(
            breakdown(&stats, true)[3..],
            [
                "Browser page: 9 MB",
                "of which Pyodide worker (WebAssembly memory): 3 MB",
                "of which spare Pyodide worker (WebAssembly memory): 4 MB",
            ]
        );
    }
}
