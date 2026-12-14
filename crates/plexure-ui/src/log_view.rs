//! The "Logging" panel: what Python's `logging` recorded, filtered by level and by
//! logger.

use crate::PlexureApp;
use crate::icons;
use crate::records::{Records, Update};
use egui::containers::menu::{MenuButton, MenuConfig};
use egui::{PopupCloseBehavior, RichText, Ui};
use plexure_core::{TimeZone, time_of_day_millis};
use plexure_core::UiAction;
use plexure_core::{LogRecord, MAX_LOG_ENTRIES, NodeState};
type RunId = plexure_core::protocol::RunId;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeSet, HashSet};

pub type LogUpdate = Update<LogRecord>;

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
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct LogFilter {
    hidden: BTreeSet<Level>,
    /// Part of the name of the loggers shown, whatever the case.
    logger: String,
    /// Whether only the records of the node selected in the graph are shown.
    follow: bool,
    /// Also those of the nodes it depends on.
    upstream: bool,
    /// Only those of the runs the selected scope shows.
    in_scope: bool,
}

impl Default for LogFilter {
    fn default() -> Self {
        Self {
            hidden: BTreeSet::new(),
            logger: String::new(),
            follow: true,
            upstream: false,
            in_scope: false,
        }
    }
}

/// What the node selected narrows the records down to, worked out once per frame.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Narrowed {
    /// The selected node, and with "upstream" the nodes it depends on.
    pub nodes: HashSet<String>,
    /// With "this scope": the runs it shows of those nodes.
    pub runs: Option<HashSet<RunId>>,
}

impl LogFilter {
    fn shows(&self, record: &LogRecord, narrowed: Option<&Narrowed>) -> bool {
        !self.hidden.contains(&Level::of(record.level))
            && (self.logger.is_empty()
                || record
                    .logger
                    .to_lowercase()
                    .contains(&self.logger.trim().to_lowercase()))
            && narrowed.is_none_or(|narrowed| {
                // What is outside any node is of none of them.
                let Some(node) = &record.node else {
                    return false;
                };
                narrowed.nodes.contains(node)
                    // A record which does not say its run cannot be told apart.
                    && match (&narrowed.runs, record.run) {
                        (Some(runs), Some(run)) => runs.contains(&run),
                        _ => true,
                    }
            })
    }
}

impl PlexureApp {
    /// The node the log follows: the primary of the selection, if it is one.
    fn followed_node(&self) -> Option<plexure_core::NodeId> {
        match self.selection.primary() {
            Some(crate::highlight::Selection::Node(id)) => Some(id),
            _ => None,
        }
    }

    fn followed_node_name(&self) -> Option<String> {
        let id = self.followed_node()?;
        Some(self.snapshot.graph.nodes().get(id.0)?.name.clone())
    }

    /// What the log is narrowed down to, `None` if to nothing.
    pub(crate) fn narrowed_log(&self) -> Option<Narrowed> {
        let filter = &self.log.filter;
        let id = self.followed_node().filter(|_| filter.follow)?;
        let graph = &self.snapshot.graph;
        graph.nodes().get(id.0)?;
        let mut ids = vec![id];
        if filter.upstream {
            ids.extend(graph.upstream_nodes(id));
        }
        let nodes = ids.iter().filter_map(|id| graph.nodes().get(id.0));
        let nodes = nodes.map(|node| node.name.clone()).collect();
        let runs = filter.in_scope.then(|| {
            let context = self.panel_context();
            let states = ids.iter().filter_map(|&id| self.state_in(id, context));
            states
                .filter_map(|state| match state {
                    NodeState::Running { run } | NodeState::Done { run, .. } => Some(*run),
                    _ => None,
                })
                .collect()
        });
        Some(Narrowed { nodes, runs })
    }
}

#[derive(Debug, Default)]
pub(crate) struct Log {
    pub records: Records<LogRecord, MAX_LOG_ENTRIES>,
    pub filter: LogFilter,
}

impl Log {
    /// The lines of the records the filter shows, with their record.
    fn lines(&self, narrowed: Option<&Narrowed>) -> Vec<(&LogRecord, usize, &str)> {
        self.records
            .iter()
            .filter(|record| self.filter.shows(record, narrowed))
            .flat_map(|record| {
                let lines = record.message.split('\n').enumerate();
                lines.map(move |(i, line)| (record, i, line))
            })
            .collect()
    }
}

/// The sentence in the bar saying which records are shown: `node` is the one
/// followed, if one narrows the records down.
fn summary(filter: &LogFilter, node: Option<&str>, scope: Option<&str>) -> String {
    let shown: Vec<&str> = (Level::ALL.iter())
        .filter(|(level, _)| !filter.hidden.contains(level))
        .map(|&(_, name)| name)
        .collect();
    let all = Level::ALL.len();
    // Whether those shown are the worst ones, with none left out between them.
    let worst = Level::ALL[all - shown.len()..].iter().map(|l| l.1).eq(shown.iter().copied());
    let levels = match shown.as_slice() {
        [] => "no levels".to_owned(),
        _ if shown.len() == all => "all levels".to_owned(),
        [first, _, ..] if worst => format!("{first} and above"),
        [only] => format!("{only} only"),
        [first @ .., last] => format!("{} and {last}", first.join(", ")),
    };
    let mut text = format!("Showing {levels} from ");
    match node {
        Some(node) => {
            text += node;
            if filter.upstream {
                text += " and upstream";
            }
            if filter.in_scope {
                match scope {
                    Some(scope) => text += &format!(" in the {scope} scope"),
                    None => text += " in this scope",
                }
            }
        }
        None => text += "all nodes",
    }
    if !filter.logger.trim().is_empty() {
        text += &format!(", loggers with “{}”", filter.logger.trim());
    }
    text
}

/// What chooses the records, in the popup of the bar's button.
fn settings(app: &mut PlexureApp, ui: &mut Ui) {
    ui.label("Levels:");
    for (level, name) in Level::ALL {
        let mut shown = !app.log.filter.hidden.contains(&level);
        if ui.checkbox(&mut shown, name).changed() {
            if shown {
                app.log.filter.hidden.remove(&level);
            } else {
                app.log.filter.hidden.insert(level);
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
    ui.separator();
    ui.checkbox(&mut app.log.filter.follow, "Follow selection")
        .on_hover_text("Show only the records of the node selected in the graph");
    let wanted = app.narrowed_log().is_some();
    let filter = &mut app.log.filter;
    ui.add_enabled_ui(wanted, |ui| {
        ui.checkbox(&mut filter.upstream, "upstream")
            .on_hover_text("Also the records of the nodes it depends on");
        ui.checkbox(&mut filter.in_scope, "this scope")
            .on_hover_text("Only the records of the runs the selected scope shows");
    });
}

fn settings_button(app: &mut PlexureApp, ui: &mut Ui) {
    // Open while several things are chosen.
    let config = MenuConfig::new().close_behavior(PopupCloseBehavior::CloseOnClickOutside);
    let button = egui::Button::new(icons::SETTINGS);
    let (button, _) = MenuButton::from_button(button)
        .config(config)
        .ui(ui, |ui| settings(app, ui));
    button.widget_info(|| {
        egui::WidgetInfo::labeled(egui::Role::Button, true, "choose what the log shows")
    });
    button.on_hover_text("Choose what is shown");
}

/// A line as shown: the first one of a record says when, how bad and from where.
fn text(record: &LogRecord, line: usize, message: &str, zone: &TimeZone) -> String {
    if line > 0 {
        return format!("    {message}");
    }
    let node = record
        .node
        .as_ref()
        .map_or_else(String::new, |node| format!(" [{node}]"));
    format!(
        "{} {:<8} {}{node}: {message}",
        time_of_day_millis(record.time_ms, zone),
        record.level_name,
        record.logger
    )
}

pub(crate) fn show(app: &mut PlexureApp, ui: &mut Ui) {
    ui.horizontal(|ui| {
        let clear = ui.button("🗑 Clear");
        clear.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, "Clear the log"));
        if clear.clicked() {
            app.log.records.clear();
            if let Some(backend) = &mut app.backend {
                backend.send(ui.ctx(), UiAction::ClearLogs);
            }
        }
        settings_button(app, ui);
        let node = app.narrowed_log().and_then(|_| app.followed_node_name());
        let scope = app.selected_scope().map(|s| s.path.as_str());
        let text = summary(&app.log.filter, node.as_deref(), scope);
        // Cut off in a narrow tab, with all of it on hover.
        ui.add(egui::Label::new(text).truncate());
    });
    ui.separator();
    let narrowed = app.narrowed_log();
    let zone = app.zone.clone();
    let lines = app.log.lines(narrowed.as_ref());
    if lines.is_empty() {
        let hidden = app.log.records.iter().next().is_some();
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
                let mut text = RichText::new(text(record, line, message, &zone)).monospace();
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
    use plexure_core::{LogBatch, LogEntry};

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
        log.lines(None).iter().map(|l| l.2).collect()
    }

    #[test]
    fn batches_are_merged() {
        let mut log = Log::default();
        log.records.receive(batch(1, 0, &[1, 2]));
        log.records
            .receive(browser(vec![record(20, "b", "browser")], false));
        // Again, as after reconnecting.
        log.records.receive(batch(1, 0, &[1, 2, 3]));
        assert_eq!(messages(&log), ["1", "2", "browser", "3"]);
        // Cleared elsewhere.
        log.records.receive(batch(1, 3, &[]));
        assert_eq!(messages(&log), ["browser", "3"]);
        // Another session.
        log.records.receive(batch(2, 0, &[1]));
        assert_eq!(messages(&log), ["browser", "1"]);
        log.records
            .receive(browser(vec![record(20, "b", "other file")], true));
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
        log.records.receive(browser(records, false));
        assert_eq!(messages(&log).len(), 4);
        log.filter.hidden.insert(Level::Info);
        assert_eq!(messages(&log), ["debug", "second line", "critical"]);
        log.filter.hidden.clear();
        log.filter.logger = "model".into();
        assert_eq!(messages(&log), ["debug", "second line", "notice"]);
    }

    fn of_node(node: Option<&str>, run: Option<RunId>, message: &str) -> LogRecord {
        LogRecord {
            node: node.map(str::to_owned),
            run,
            ..record(20, "a", message)
        }
    }

    fn narrowed(nodes: &[&str], runs: Option<&[RunId]>) -> Narrowed {
        Narrowed {
            nodes: nodes.iter().map(|&n| n.to_owned()).collect(),
            runs: runs.map(|r| r.iter().copied().collect()),
        }
    }

    #[test]
    fn a_node_narrows_the_records_down() {
        let mut log = Log::default();
        let records = vec![
            of_node(None, None, "import"),
            of_node(Some("load"), Some(1), "load 1"),
            of_node(Some("solve"), Some(2), "solve 2"),
            of_node(Some("solve"), Some(3), "solve 3"),
        ];
        log.records.receive(browser(records, false));
        let all = ["import", "load 1", "solve 2", "solve 3"];
        let lines = |n: Option<&Narrowed>| -> Vec<&str> {
            log.lines(n).iter().map(|l| l.2).collect()
        };
        // Without a node, everything.
        assert_eq!(lines(None), all);
        // The node, and what is outside every node goes.
        assert_eq!(lines(Some(&narrowed(&["solve"], None))), ["solve 2", "solve 3"]);
        // With upstream the nodes it depends on.
        let both = narrowed(&["solve", "load"], None);
        assert_eq!(lines(Some(&both)), ["load 1", "solve 2", "solve 3"]);
        // With the scope the runs it shows.
        let scoped = narrowed(&["solve", "load"], Some(&[1, 3]));
        assert_eq!(lines(Some(&scoped)), ["load 1", "solve 3"]);
    }

    #[test]
    fn the_sentence_says_what_is_shown() {
        let mut filter = LogFilter::default();
        assert_eq!(summary(&filter, None, Some("Default/Sub")), "Showing all levels from all nodes");
        filter.hidden = [Level::Debug, Level::Info].into();
        filter.logger = " model ".into();
        assert_eq!(
            summary(&filter, None, Some("Default/Sub")),
            "Showing Warning and above from all nodes, loggers with “model”"
        );
        filter.logger.clear();
        (filter.upstream, filter.in_scope) = (true, true);
        filter.hidden = [Level::Info, Level::Warning, Level::Critical].into();
        assert_eq!(
            summary(&filter, Some("solve"), Some("Default/Sub")),
            "Showing Debug and Error from solve and upstream in the Default/Sub scope"
        );
        filter.hidden = Level::ALL.iter().map(|l| l.0).filter(|&l| l != Level::Error).collect();
        assert_eq!(summary(&filter, None, Some("Default/Sub")), "Showing Error only from all nodes");
        filter.hidden = Level::ALL.iter().map(|l| l.0).collect();
        assert_eq!(summary(&filter, None, Some("Default/Sub")), "Showing no levels from all nodes");
    }
}
