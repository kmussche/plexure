//! The "Statistics" panel: what the runs which ended took, per node. They are
//! counted from the records the "Runs" panel receives, as they arrive, so
//! clearing that panel or its limit does not change them.

use crate::highlight::tint;
use crate::records::Update;
use crate::runs_view::{RunUpdate, duration_text};
use crate::{PlexureApp, Relation, Selection, icons};
use egui::{Align, RichText, Ui};
use plexure_core::{NodeStatistics, RunRecord, RunStatistics};
use std::collections::HashMap;

/// What the records of every file add up to, without counting one twice.
#[derive(Debug, Default)]
pub(crate) struct Statistics {
    /// By file.
    files: HashMap<String, RunStatistics>,
    /// The latest number counted of each source of the session's records, which
    /// are told again after a reconnection or when a file is shown again.
    seen: HashMap<u64, u64>,
    /// How many records of the browser's worker were counted, by file.
    browser: HashMap<String, usize>,
    pub sort: Sort,
    /// What the list was last scrolled to.
    scrolled: Option<Selection>,
}

impl Statistics {
    /// Counts what is new in `update`, as of `file`.
    pub fn count(&mut self, file: &str, update: &RunUpdate) {
        let stats = self.files.entry(file.to_owned()).or_default();
        match update {
            Update::Server(batch) => {
                let seen = self.seen.entry(batch.source).or_insert(0);
                for entry in &batch.entries {
                    if entry.seq > *seen {
                        *seen = entry.seq;
                        stats.add(&entry.record);
                    }
                }
            }
            Update::Browser { records, replaces } => {
                // What replaces is the whole of what the worker has, some of
                // it counted before.
                let counted = self.browser.entry(file.to_owned()).or_insert(0);
                let new: &[RunRecord] = if *replaces {
                    &records[(*counted).min(records.len())..]
                } else {
                    records
                };
                new.iter().for_each(|record| stats.add(record));
                *counted = if *replaces {
                    records.len()
                } else {
                    *counted + records.len()
                };
            }
        }
    }

    pub fn of(&self, file: &str) -> Vec<NodeStatistics> {
        self.files
            .get(file)
            .map(|stats| stats.nodes().collect())
            .unwrap_or_default()
    }

    /// Starts over for `file`; what was counted is not counted again.
    pub fn reset(&mut self, file: &str) {
        self.files.remove(file);
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Column {
    Node,
    Done,
    Failed,
    Cancelled,
    Discarded,
    Last,
    Mean,
    Median,
    Min,
    Max,
    Total,
}

impl Column {
    fn title(self) -> &'static str {
        match self {
            Self::Node => "Node",
            Self::Done => "Done",
            Self::Failed => "Failed",
            Self::Cancelled => "Cancelled",
            Self::Discarded => "Discarded",
            Self::Last => "Last",
            Self::Mean => "Mean",
            Self::Median => "Median",
            Self::Min => "Min",
            Self::Max => "Max",
            Self::Total => "Total",
        }
    }

    fn time(self, stats: &NodeStatistics) -> Option<f64> {
        match self {
            Self::Last => stats.last,
            Self::Mean => stats.mean,
            Self::Median => stats.median,
            Self::Min => stats.min,
            Self::Max => stats.max,
            Self::Total => Some(stats.total),
            _ => None,
        }
    }

    fn count(self, stats: &NodeStatistics) -> Option<usize> {
        match self {
            Self::Done => Some(stats.done),
            Self::Failed => Some(stats.failed),
            Self::Cancelled => Some(stats.cancelled),
            Self::Discarded => Some(stats.discarded),
            _ => None,
        }
    }
}

/// How the rows are ordered: by node name at first.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Sort {
    pub column: Column,
    pub descending: bool,
}

impl Default for Sort {
    fn default() -> Self {
        Self {
            column: Column::Node,
            descending: false,
        }
    }
}

impl Sort {
    /// A click on the header of `column`: first by it, then the other way.
    fn click(&mut self, column: Column) {
        if self.column == column {
            self.descending = !self.descending;
        } else {
            // Times and counts are looked at from the largest.
            *self = Self {
                column,
                descending: column != Column::Node,
            };
        }
    }

    fn order(self, rows: &mut [NodeStatistics]) {
        let column = self.column;
        rows.sort_by(|a, b| {
            let ordering = match column {
                Column::Node => a.node.cmp(&b.node),
                _ => match (column.count(a), column.count(b)) {
                    (Some(x), Some(y)) => x.cmp(&y),
                    // No time sorts as the least.
                    _ => column
                        .time(a)
                        .unwrap_or(f64::NEG_INFINITY)
                        .total_cmp(&column.time(b).unwrap_or(f64::NEG_INFINITY)),
                },
            };
            let ordering = if self.descending {
                ordering.reverse()
            } else {
                ordering
            };
            ordering.then_with(|| a.node.cmp(&b.node))
        });
    }
}

pub(crate) fn show(app: &mut PlexureApp, ui: &mut Ui) {
    let file = app.statistics_file();
    let mut rows = app.statistics.of(&file);
    if rows.is_empty() {
        ui.weak("no runs yet");
        return;
    }
    let reset = ui.small_button(format!("{} Reset", icons::CLEAR));
    reset.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, "Reset statistics"));
    if reset
        .on_hover_text("Start counting the runs again")
        .clicked()
    {
        app.statistics.reset(&file);
        ui.ctx().request_repaint();
        return;
    }
    let sort = app.statistics.sort;
    sort.order(&mut rows);
    let discarded = rows.iter().any(|row| row.discarded > 0);
    let columns: Vec<Column> = [
        Column::Node,
        Column::Done,
        Column::Failed,
        Column::Cancelled,
        Column::Discarded,
        Column::Last,
        Column::Mean,
        Column::Median,
        Column::Min,
        Column::Max,
        Column::Total,
    ]
    .into_iter()
    .filter(|&column| discarded || column != Column::Discarded)
    .collect();
    let highlight = app.current_highlight();
    let selection = app.selection;
    let scroll = selection != app.statistics.scrolled;
    let mut clicked_header = None;
    let mut clicked_node = None;
    egui::Grid::new("statistics")
        .num_columns(columns.len())
        .striped(true)
        .show(ui, |ui| {
            for &column in &columns {
                let arrow = match (sort.column == column, sort.descending) {
                    (false, _) => "",
                    (true, false) => " ⬆",
                    (true, true) => " ⬇",
                };
                let title = format!("{}{arrow}", column.title());
                let header = ui.add(egui::Button::new(RichText::new(title).strong()).frame(false));
                header.widget_info(|| {
                    let label = format!("sort by {}", column.title());
                    egui::WidgetInfo::labeled(egui::Role::Button, true, label)
                });
                if header.clicked() {
                    clicked_header = Some(column);
                }
            }
            ui.end_row();
            for row in &rows {
                let id = app
                    .snapshot
                    .graph
                    .nodes()
                    .iter()
                    .find(|node| node.name == row.node)
                    .map(|node| node.id);
                let relation = id.and_then(|id| highlight.nodes.get(&id).copied());
                let text = RichText::new(&row.node);
                let text = if id.is_none() { text.weak() } else { text };
                let mut button =
                    egui::Button::selectable(relation == Some(Relation::Selected), text);
                if let Some(color) = relation.and_then(Relation::color) {
                    button = button.fill(tint(color));
                }
                let response = ui.add_enabled(id.is_some(), button);
                response.widget_info(|| {
                    let label = format!("select {}", row.node);
                    egui::WidgetInfo::labeled(egui::Role::Button, id.is_some(), label)
                });
                if id.is_none() {
                    response.clone().on_hover_text("No longer in the graph");
                }
                if scroll && relation == Some(Relation::Selected) {
                    response.scroll_to_me(Some(Align::Center));
                }
                if response.clicked() {
                    clicked_node = id;
                }
                for &column in &columns[1..] {
                    let text = match (column.count(row), column.time(row)) {
                        (Some(n), _) => n.to_string(),
                        (_, Some(secs)) => duration_text(secs),
                        _ => "–".to_owned(),
                    };
                    ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                        ui.label(text);
                    });
                }
                ui.end_row();
            }
        });
    app.statistics.scrolled = selection;
    if let Some(column) = clicked_header {
        app.statistics.sort.click(column);
    }
    if let Some(id) = clicked_node {
        app.toggle_selection(Selection::Node(id));
        ui.ctx().request_repaint();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use plexure_core::{Batch, Numbered, Outcome};

    fn record(node: &str, secs: f64) -> RunRecord {
        RunRecord {
            node: node.into(),
            duration_secs: secs,
            outcome: Outcome::Done,
            ..RunRecord::default()
        }
    }

    fn batch(source: u64, seqs: &[u64]) -> RunUpdate {
        Update::Server(Batch {
            source,
            first: 0,
            entries: seqs
                .iter()
                .map(|&seq| Numbered {
                    seq,
                    record: record("a", 1.0),
                })
                .collect(),
        })
    }

    fn done(stats: &Statistics, file: &str) -> usize {
        stats.of(file).iter().map(|s| s.done).sum()
    }

    #[test]
    fn what_is_told_again_is_not_counted_again() {
        let mut stats = Statistics::default();
        stats.count("f", &batch(1, &[1, 2]));
        // After a reconnection.
        stats.count("f", &batch(1, &[1, 2, 3]));
        assert_eq!(done(&stats, "f"), 3);
        // Another file, and back to the first one's buffer.
        stats.count("g", &batch(2, &[1]));
        stats.count("f", &batch(1, &[1, 2, 3]));
        assert_eq!((done(&stats, "f"), done(&stats, "g")), (3, 1));
        // Starting over does not bring them back.
        stats.reset("f");
        stats.count("f", &batch(1, &[1, 2, 3, 4]));
        assert_eq!(done(&stats, "f"), 1);
    }

    #[test]
    fn the_browsers_records_are_counted_beyond_what_was_counted() {
        let mut stats = Statistics::default();
        let browser = |n: usize, replaces| Update::Browser {
            records: (0..n).map(|_| record("a", 1.0)).collect(),
            replaces,
        };
        stats.count("f", &browser(2, false));
        stats.count("f", &browser(1, false));
        // The file is shown again: the three, told again, and one more.
        stats.count("f", &browser(4, true));
        assert_eq!(done(&stats, "f"), 4);
    }
}
