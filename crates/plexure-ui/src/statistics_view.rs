//! The "Statistics" panel: what the runs which ended took, per node. They are
//! counted from the records the "Runs" panel receives, as they arrive, so
//! clearing that panel or its limit does not change them.

use crate::highlight::tint;
use crate::records::Update;
use crate::runs_view::RunUpdate;
use crate::table_widget::{self, Cell, Look, RowState, Rows, Table, TableSettings};
use crate::{Highlight, PlexureApp, Relation, Selection, icons};
use egui::{Align, Layout, Ui, UiBuilder};
use plexure_core::table::Column;
use plexure_core::{NodeId, NodeStatistics, RunRecord, RunStatistics};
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
    /// How the table is viewed, the same for every file.
    pub settings: TableSettings,
    /// The first row in view.
    top: f64,
    /// What was drawn last.
    shown: Option<table_widget::Output>,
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

    #[cfg(test)]
    pub fn shown(&self) -> Option<&table_widget::Output> {
        self.shown.as_ref()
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

/// The columns, in the order they are listed.
const COLUMNS: [(&str, &str); 11] = [
    ("Node", "String"),
    ("Done", "UInt64"),
    ("Failed", "UInt64"),
    ("Cancelled", "UInt64"),
    ("Discarded", "UInt64"),
    ("Last", DURATION),
    ("Mean", DURATION),
    ("Median", DURATION),
    ("Min", DURATION),
    ("Max", DURATION),
    ("Total", DURATION),
];
/// The data type of the times: whole microseconds.
const DURATION: &str = "Duration(time_unit='us')";

/// What a column of `stats` holds.
enum Value {
    Name,
    Count(usize),
    Time(Option<f64>),
}

fn value(column: &str, stats: &NodeStatistics) -> Value {
    match column {
        "Done" => Value::Count(stats.done),
        "Failed" => Value::Count(stats.failed),
        "Cancelled" => Value::Count(stats.cancelled),
        "Discarded" => Value::Count(stats.discarded),
        "Last" => Value::Time(stats.last),
        "Mean" => Value::Time(stats.mean),
        "Median" => Value::Time(stats.median),
        "Min" => Value::Time(stats.min),
        "Max" => Value::Time(stats.max),
        "Total" => Value::Time(Some(stats.total)),
        _ => Value::Name,
    }
}

/// What the table of a node shows of it, in the graph.
struct Meta {
    /// `None` if the node is no longer in the graph.
    id: Option<NodeId>,
    relation: Option<Relation>,
}

/// The rows of the table, in order.
struct StatisticsRows {
    columns: Vec<Column>,
    rows: Vec<(NodeStatistics, Meta)>,
    order: Option<(usize, bool)>,
}

impl StatisticsRows {
    fn new(
        mut rows: Vec<NodeStatistics>,
        sort: Option<&(String, bool)>,
        graph: &plexure_core::Graph,
        highlight: &Highlight,
    ) -> Self {
        // Nothing is listed which never happened to any node.
        let discarded = rows.iter().any(|row| row.discarded > 0);
        let columns: Vec<Column> = COLUMNS
            .iter()
            .filter(|(name, _)| discarded || *name != "Discarded")
            .map(|&(name, dtype)| Column {
                name: name.to_owned(),
                dtype: dtype.to_owned(),
            })
            .collect();
        let order = sort.and_then(|(name, descending)| {
            let column = columns.iter().position(|c| &c.name == name)?;
            Some((column, *descending))
        });
        if let Some((column, descending)) = order {
            let name = columns[column].name.as_str();
            rows.sort_by(|a, b| {
                let ordering = match (value(name, a), value(name, b)) {
                    (Value::Count(x), Value::Count(y)) => x.cmp(&y),
                    // No time sorts as the least.
                    (Value::Time(x), Value::Time(y)) => x
                        .unwrap_or(f64::NEG_INFINITY)
                        .total_cmp(&y.unwrap_or(f64::NEG_INFINITY)),
                    _ => a.node.cmp(&b.node),
                };
                let ordering = if descending {
                    ordering.reverse()
                } else {
                    ordering
                };
                ordering.then_with(|| a.node.cmp(&b.node))
            });
        } else {
            rows.sort_by(|a, b| a.node.cmp(&b.node));
        }
        let rows = rows
            .into_iter()
            .map(|row| {
                let id = graph
                    .nodes()
                    .iter()
                    .find(|node| node.name == row.node)
                    .map(|node| node.id);
                let relation = id.and_then(|id| highlight.nodes.get(&id).copied());
                (row, Meta { id, relation })
            })
            .collect();
        Self {
            columns,
            rows,
            order,
        }
    }

    fn selected(&self) -> Option<u64> {
        let found = self
            .rows
            .iter()
            .position(|(_, meta)| meta.relation == Some(Relation::Selected));
        found.map(|i| i as u64)
    }
}

impl Rows for StatisticsRows {
    fn columns(&self) -> &[Column] {
        &self.columns
    }

    fn len(&self) -> u64 {
        self.rows.len() as u64
    }

    fn cell(&self, row: u64, column: usize) -> Cell {
        let Some((stats, _)) = usize::try_from(row).ok().and_then(|i| self.rows.get(i)) else {
            return Cell::Missing;
        };
        match value(&self.columns[column].name, stats) {
            Value::Name => Cell::Value(stats.node.clone()),
            Value::Count(n) => Cell::Value(n.to_string()),
            // Whole microseconds, which the formats of times write.
            Value::Time(Some(secs)) => Cell::Value(((secs * 1e6).round() as i64).to_string()),
            Value::Time(None) => Cell::Value("–".to_owned()),
        }
    }

    fn sortable(&self) -> bool {
        true
    }

    fn order(&self) -> Option<(usize, bool)> {
        self.order
    }

    fn row(&self, row: u64) -> RowState {
        let Some((stats, meta)) = usize::try_from(row).ok().and_then(|i| self.rows.get(i)) else {
            return RowState::default();
        };
        let selected = meta.relation == Some(Relation::Selected);
        RowState {
            selected,
            fill: meta
                .relation
                .and_then(Relation::color)
                .filter(|_| !selected)
                .map(tint),
            weak: meta.id.is_none(),
            clickable: meta.id.is_some(),
            hover: meta
                .id
                .is_none()
                .then(|| "No longer in the graph".to_owned()),
            label: Some(format!("select {}", stats.node)),
        }
    }

    fn numeric(&self, column: usize) -> bool {
        column > 0 && self.columns[column].name != "Node"
    }

    fn text_selectable(&self) -> bool {
        // Else a click would not reach the row.
        false
    }
}

/// Without row numbers and data types, as wide as what is in view.
const LOOK: Look = Look {
    dtypes: false,
    row_numbers: false,
    fit_unset: true,
};

pub(crate) fn show(app: &mut PlexureApp, ui: &mut Ui) {
    let file = app.statistics_file();
    let counted = app.statistics.of(&file);
    if counted.is_empty() {
        ui.weak("no runs yet");
        return;
    }
    let highlight = app.current_highlight();
    let selection = app.selection.primary();
    let rows = StatisticsRows::new(
        counted,
        app.statistics.settings.sort.as_ref(),
        &app.snapshot.graph,
        &highlight,
    );
    let reveal = rows
        .selected()
        .filter(|_| selection != app.statistics.scrolled);
    let mut settings = std::mem::take(&mut app.statistics.settings);
    let mut reset = false;
    ui.horizontal(|ui| {
        let button = ui.small_button(format!("{} Reset", icons::CLEAR));
        button.widget_info(|| {
            egui::WidgetInfo::labeled(egui::Role::Button, true, "Reset statistics")
        });
        reset = button
            .on_hover_text("Start counting the runs again")
            .clicked();
        let in_view = app
            .statistics
            .shown
            .as_ref()
            .map_or(30, |s| s.rows.len() as u64);
        let first = app.statistics.top.round() as u64;
        let shown = first..(first + in_view).min(rows.len());
        table_widget::menus(ui, &mut settings, &rows, shown, LOOK, None);
    });
    if reset {
        app.statistics.settings = settings;
        app.statistics.reset(&file);
        ui.ctx().request_repaint();
        return;
    }
    let area = table_widget::allocate(
        ui,
        "statistics",
        &mut app.statistics.top,
        rows.len(),
        LOOK.dtypes,
        reveal,
    );
    let mut child = ui.new_child(
        UiBuilder::new()
            .max_rect(area.body)
            .layout(Layout::top_down(Align::Min)),
    );
    child.shrink_clip_rect(area.body);
    let columns = settings.visible(&rows.columns);
    let output = Table {
        salt: "statistics",
        settings: &mut settings,
        rows: &rows,
        columns: &columns,
        range: area.first..area.end,
        look: LOOK,
    }
    .show(&mut child);
    app.statistics.settings = settings;
    app.statistics.scrolled = selection;
    if output.sorted {
        app.statistics.top = 0.0;
    }
    let clicked = output
        .clicked
        .and_then(|row| rows.rows.get(usize::try_from(row).ok()?))
        .and_then(|(_, meta)| meta.id);
    app.statistics.shown = Some(output);
    if let Some(id) = clicked {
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
