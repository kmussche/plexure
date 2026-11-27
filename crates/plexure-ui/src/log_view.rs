//! The "Logging" panel: what Python's `logging` recorded, filtered by level and by
//! logger.

use crate::PlexureApp;
use egui::{RichText, Ui};
use plexure_core::{LogBatch, LogRecord, MAX_LOG_ENTRIES};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeSet, VecDeque};

/// What is new in the log.
#[derive(Debug)]
pub enum LogUpdate {
    /// Of the session.
    Server(LogBatch),
    /// What the browser's own Python worker logged, computing pyodide nodes. With
    /// `replaces`, instead of what the browser told before.
    Browser {
        records: Vec<LogRecord>,
        replaces: bool,
    },
}

/// The levels which can be shown and hidden. Python's other levels count as the one
/// below them.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub(crate) enum Level {
    Debug,
    Info,
    Warning,
    Error,
    Critical,
}

impl Level {
    const ALL: [(Self, &str); 5] = [
        (Self::Debug, "Debug"),
        (Self::Info, "Info"),
        (Self::Warning, "Warning"),
        (Self::Error, "Error"),
        (Self::Critical, "Critical"),
    ];

    fn of(level: u32) -> Self {
        match level {
            ..20 => Self::Debug,
            20..30 => Self::Info,
            30..40 => Self::Warning,
            40..50 => Self::Error,
            _ => Self::Critical,
        }
    }
}

/// Which records are shown.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct LogFilter {
    hidden: BTreeSet<Level>,
    /// Part of the name of the loggers shown, whatever the case.
    logger: String,
}

impl LogFilter {
    fn shows(&self, record: &LogRecord) -> bool {
        !self.hidden.contains(&Level::of(record.level))
            && (self.logger.is_empty()
                || record
                    .logger
                    .to_lowercase()
                    .contains(&self.logger.trim().to_lowercase()))
    }
}

#[derive(Debug, Default)]
pub(crate) struct Log {
    /// With the number of those of the session.
    records: VecDeque<(Option<u64>, LogRecord)>,
    /// The session they are of, and the latest of its numbers seen.
    source: u64,
    latest: u64,
    pub filter: LogFilter,
}

impl Log {
    pub fn receive(&mut self, update: LogUpdate) {
        match update {
            LogUpdate::Server(batch) => {
                if batch.source != self.source {
                    // Those of the browser are replaced by themselves.
                    self.records.retain(|(seq, _)| seq.is_none());
                    self.source = batch.source;
                    self.latest = 0;
                }
                self.records
                    .retain(|(seq, _)| seq.is_none_or(|seq| seq >= batch.first));
                for entry in batch.entries {
                    // Told again after reconnecting.
                    if entry.seq > self.latest {
                        self.latest = entry.seq;
                        self.records.push_back((Some(entry.seq), entry.record));
                    }
                }
            }
            LogUpdate::Browser { records, replaces } => {
                if replaces {
                    self.records.retain(|(seq, _)| seq.is_some());
                }
                self.records
                    .extend(records.into_iter().map(|record| (None, record)));
            }
        }
        let excess = self.records.len().saturating_sub(MAX_LOG_ENTRIES);
        self.records.drain(..excess);
    }

    fn clear(&mut self) {
        self.records.clear();
    }

    /// The lines of the records the filter shows, with their record.
    fn lines(&self) -> Vec<(&LogRecord, usize, &str)> {
        self.records
            .iter()
            .map(|(_, record)| record)
            .filter(|record| self.filter.shows(record))
            .flat_map(|record| {
                let lines = record.message.split('\n').enumerate();
                lines.map(move |(i, line)| (record, i, line))
            })
            .collect()
    }
}

/// A line as shown: the first one of a record says when, how bad and from where.
fn text(record: &LogRecord, line: usize, message: &str) -> String {
    if line > 0 {
        return format!("    {message}");
    }
    let node = record
        .node
        .as_ref()
        .map_or_else(String::new, |node| format!(" [{node}]"));
    format!(
        "{} {:<8} {}{node}: {message}",
        record.time, record.level_name, record.logger
    )
}

pub(crate) fn show(app: &mut PlexureApp, ui: &mut Ui) {
    ui.horizontal_wrapped(|ui| {
        let clear = ui.button("🗑 Clear");
        clear.widget_info(|| {
            egui::WidgetInfo::labeled(egui::Role::Button, true, "Clear the log")
        });
        if clear.clicked() {
            app.log.clear();
            if let Some(backend) = &mut app.backend {
                backend.clear_logs(ui.ctx());
            }
        }
        ui.separator();
        for (level, name) in Level::ALL {
            let shown = !app.log.filter.hidden.contains(&level);
            let button = ui
                .selectable_label(shown, name)
                .on_hover_text("Show or hide records of this level");
            if button.clicked() {
                if shown {
                    app.log.filter.hidden.insert(level);
                } else {
                    app.log.filter.hidden.remove(&level);
                }
                ui.ctx().request_repaint();
            }
        }
        ui.separator();
        let filter = egui::TextEdit::singleline(&mut app.log.filter.logger)
            .hint_text("filter by logger")
            .desired_width(150.0);
        ui.add(filter).widget_info(|| {
            egui::WidgetInfo::labeled(egui::Role::TextInput, true, "filter by logger")
        });
    });
    ui.separator();
    let lines = app.log.lines();
    if lines.is_empty() {
        let hidden = !app.log.records.is_empty();
        ui.weak(if hidden {
            "nothing passes the filters"
        } else {
            "nothing logged"
        });
        return;
    }
    let height = ui.text_style_height(&egui::TextStyle::Monospace);
    egui::ScrollArea::both()
        .auto_shrink(false)
        .stick_to_bottom(true)
        .show_rows(ui, height, lines.len(), |ui, rows| {
            for &(record, line, message) in &lines[rows] {
                let mut text = RichText::new(text(record, line, message)).monospace();
                let visuals = ui.visuals();
                text = match Level::of(record.level) {
                    Level::Debug => text.weak(),
                    Level::Info => text,
                    Level::Warning => text.color(visuals.warn_fg_color),
                    Level::Error | Level::Critical => text.color(visuals.error_fg_color),
                };
                ui.add(egui::Label::new(text).extend().selectable(true));
            }
        });
}

#[cfg(test)]
mod tests {
    use super::*;
    use plexure_core::LogEntry;

    fn record(level: u32, logger: &str, message: &str) -> LogRecord {
        LogRecord {
            level,
            logger: logger.into(),
            message: message.into(),
            ..LogRecord::default()
        }
    }

    fn browser(records: Vec<LogRecord>, replaces: bool) -> LogUpdate {
        LogUpdate::Browser { records, replaces }
    }

    fn batch(source: u64, first: u64, seqs: &[u64]) -> LogUpdate {
        let entries = seqs
            .iter()
            .map(|&seq| LogEntry {
                seq,
                record: record(20, "a", &seq.to_string()),
            })
            .collect();
        LogUpdate::Server(LogBatch {
            source,
            first,
            entries,
        })
    }

    fn messages(log: &Log) -> Vec<&str> {
        log.lines().iter().map(|l| l.2).collect()
    }

    #[test]
    fn batches_are_merged() {
        let mut log = Log::default();
        log.receive(batch(1, 0, &[1, 2]));
        log.receive(browser(vec![record(20, "b", "browser")], false));
        // Again, as after reconnecting.
        log.receive(batch(1, 0, &[1, 2, 3]));
        assert_eq!(messages(&log), ["1", "2", "browser", "3"]);
        // Cleared elsewhere.
        log.receive(batch(1, 3, &[]));
        assert_eq!(messages(&log), ["browser", "3"]);
        // Another session.
        log.receive(batch(2, 0, &[1]));
        assert_eq!(messages(&log), ["browser", "1"]);
        log.receive(browser(vec![record(20, "b", "other file")], true));
        assert_eq!(messages(&log), ["1", "other file"]);
    }

    #[test]
    fn levels_and_loggers_are_filtered() {
        let mut log = Log::default();
        let records = vec![
            record(10, "model.data", "debug\nsecond line"),
            record(25, "Model", "notice"),
            record(50, "urllib3", "critical"),
        ];
        log.receive(browser(records, false));
        assert_eq!(messages(&log).len(), 4);
        log.filter.hidden.insert(Level::Info);
        assert_eq!(messages(&log), ["debug", "second line", "critical"]);
        log.filter.hidden.clear();
        log.filter.logger = "model".into();
        assert_eq!(messages(&log), ["debug", "second line", "notice"]);
    }
}
