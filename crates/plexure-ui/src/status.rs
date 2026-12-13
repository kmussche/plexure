//! The right end of the toolbar: how fast egui is drawing, and the memory used.

use egui::{Color32, Context, RichText, Ui, Visuals};
use plexure_core::{Stats, format_bytes};
use std::collections::VecDeque;
use std::time::Duration;

/// Seconds between asking how much memory is used.
const INTERVAL: f64 = 1.0;
/// Framerates below these are shown in red and yellow, unless idle.
const SLOW: usize = 10;
const SLUGGISH: usize = 30;

#[derive(Debug, Default)]
pub(crate) struct Status {
    /// When the frames of the last second were drawn.
    frames: VecDeque<f64>,
    /// Since when every frame was asked for right away.
    busy_since: Option<f64>,
    asked: Option<f64>,
    pub stats: Option<Stats>,
}

impl Status {
    /// Notes a frame drawn at `now`; `wanted` if it was to follow the one before
    /// right away.
    fn frame(&mut self, now: f64, wanted: bool) {
        self.busy_since = wanted.then(|| self.busy_since.unwrap_or(now));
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

    /// How bad the framerate is. Only judged once frames were wanted as fast as
    /// possible for as long as they are counted: while idle, or with timers such
    /// as of spinners, a low one says nothing.
    fn pace(&self, now: f64) -> Pace {
        let busy = self.busy_since.is_some_and(|since| now - since >= 1.0);
        match self.fps() {
            fps if busy && fps < SLOW => Pace::Slow,
            fps if busy && fps < SLUGGISH => Pace::Sluggish,
            _ => Pace::Fine,
        }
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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Pace {
    Fine,
    Sluggish,
    Slow,
}

impl Pace {
    fn color(self, visuals: &Visuals) -> Option<Color32> {
        match self {
            Self::Fine => None,
            // A yellow which is readable on either background.
            Self::Sluggish if visuals.dark_mode => Some(Color32::from_rgb(0xf0, 0xd0, 0x30)),
            Self::Sluggish => Some(Color32::from_rgb(0x9a, 0x7d, 0x00)),
            Self::Slow => Some(visuals.error_fg_color),
        }
    }
}

/// The parts of the memory used, as lines of the tooltip; `web` if the app runs in a
/// browser, and Plexure itself on its server.
pub(crate) fn breakdown(stats: &Stats, web: bool) -> Vec<String> {
    let size = |bytes: Option<u64>, otherwise: &str| {
        bytes.map_or_else(|| otherwise.to_owned(), format_bytes)
    };
    let app = if web {
        "Plexure server (Rust)"
    } else {
        "Plexure (Rust)"
    };
    let several = stats.sessions.len() > 1;
    let python = if several {
        "Python sessions"
    } else {
        "Python session"
    };
    let mut lines = vec![
        format!("{app}: {}", size(stats.app, "unknown")),
        format!("{python}: {}", size(stats.python, "not running")),
    ];
    if several {
        for session in &stats.sessions {
            let file = &session.file;
            lines.push(format!(
                "of which {file}: {}",
                size(session.python, "unknown")
            ));
        }
    }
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
    // Asked for by input being handled, an animation or work spread over frames.
    status.frame(now, ui.ctx().requested_repaint_last_pass());
    let web = cfg!(target_arch = "wasm32");
    // As wide as it gets, so that nothing moves as the number changes.
    let mut fps = RichText::new(format!("{} fps", status.fps()));
    if let Some(color) = status.pace(now).color(ui.visuals()) {
        fps = fps.color(color);
    }
    ui.add_sized([48.0, ui.spacing().interact_size.y], egui::Label::new(fps))
        .on_hover_text(format!(
            "Frames drawn in the last second: egui only draws when needed. While busy, \
         yellow below {SLUGGISH} and red below {SLOW}."
        ));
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
            status.frame(f64::from(i) / 10.0, false);
        }
        assert_eq!(status.fps(), 10);
        status.frame(10.0, false);
        assert_eq!(status.fps(), 1);
    }

    #[test]
    fn a_low_framerate_only_matters_while_frames_are_wanted() {
        // Frames every `interval` seconds, for two seconds.
        let pace = |interval: f64, wanted: bool| {
            let mut status = Status::default();
            let count = (2.0 / interval) as u32;
            for i in 0..=count {
                status.frame(f64::from(i) * interval, wanted);
            }
            status.pace(f64::from(count) * interval)
        };
        assert_eq!(pace(1.0 / 60.0, true), Pace::Fine);
        assert_eq!(pace(1.0 / 20.0, true), Pace::Sluggish);
        assert_eq!(pace(1.0 / 5.0, true), Pace::Slow);
        assert_eq!(pace(1.0, false), Pace::Fine);
        // Not as soon as there is something to do, with few frames counted yet.
        let mut status = Status::default();
        status.frame(0.0, false);
        status.frame(5.0, true);
        status.frame(5.02, true);
        assert_eq!(status.pace(5.02), Pace::Fine);
        // Idling in between starts over.
        for i in 0..30 {
            status.frame(6.0 + f64::from(i) * 0.1, i != 25);
        }
        assert_eq!(status.pace(8.9), Pace::Fine);
    }

    #[test]
    fn the_breakdown_says_what_is_known() {
        let mut stats = Stats {
            app: Some(10 << 20),
            ..Stats::default()
        };
        assert_eq!(
            breakdown(&stats, false),
            ["Plexure (Rust): 10 MB", "Python session: not running"]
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
                "Plexure server (Rust): 10 MB",
                "Python session: 2.0 GB",
                "Python VRAM: 0 MB",
                "Browser page (WebAssembly memory only): 5 MB",
            ]
        );
        let session = |file: &str, mb: u64| plexure_core::SessionMemory {
            file: file.into(),
            python: Some(mb << 20),
            workers: Vec::new(),
            pyodide: None,
        };
        let mut several = stats.clone();
        several.sessions = vec![session("a.py", 1), session("b.py", 2)];
        assert_eq!(
            breakdown(&several, true)[1..4],
            [
                "Python sessions: 2.0 GB",
                "of which a.py: 1 MB",
                "of which b.py: 2 MB",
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
