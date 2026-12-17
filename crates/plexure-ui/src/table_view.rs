//! Tabs showing data frames. Only the rows in view are fetched (see
//! [`plexure_core::table`]) and drawn, so any number of rows stays responsive.
//!
//! The rows are scrolled by row number with a scroll bar of our own: egui scrolls
//! by `f32` points, which cannot tell millions of rows apart.
//!
//! While a result is computed again, the rows of the one before stay, until those
//! of the new one are there.

use crate::spinner::spinner;
use crate::table_copy::{self, TableCopy};
use crate::tab_values::Fixed;
use crate::table_widget::{self, Cell, Look, RowState, Rows, Table, TableSettings};
use crate::value_view::{NotThere, Target, target_item};
use crate::{PlexureApp, updating_overlay};
use egui::{Align, Layout, Rect, Ui, UiBuilder};
use plexure_core::table::Column;
use plexure_core::tree::Path;
use plexure_core::{Mark, Page, PageQuery, RowQuery, Sort, TableInfo, TableRef, select};
use plexure_core::{ContextId, ROOT_CONTEXT, UiAction, UiQuery};
use serde::{Deserialize, Serialize};

/// About a stored result which restoring would not find again.
const OUTDATED: &str = "Computed with other versions or data: restoring computes a new result";
/// Rows are fetched in multiples of this, so small scroll steps need no new ones.
const BLOCK: u64 = 100;

/// How one data frame is viewed. Kept across recomputations, reloads and, but for
/// the rows themselves, restarts.
#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct TableView {
    pub open: bool,
    /// How the columns, order and formats are chosen.
    #[serde(flatten)]
    pub settings: TableSettings,
    /// A click on a row, or on "Unselect", to be passed on.
    #[serde(skip)]
    clicked: Option<Clicked>,
    /// The first row in view; fractional while scrolling.
    top: f64,
    /// The latest rows received, and the shape of their data frame.
    #[serde(skip)]
    page: Option<(TableInfo, Page)>,
    /// The latest query that was not answered yet, with the shape.
    #[serde(skip)]
    pending: Option<(PageQuery, TableInfo)>,
    #[serde(skip)]
    shown: Option<ShownTable>,
    /// The scope the tab is pinned to, and its title.
    pub fixed: Fixed,
}

/// What the user did to select.
#[derive(Debug)]
enum Clicked {
    /// A row, by its position in the sorted order.
    Row {
        run: u64,
        sort: Option<Sort>,
        position: u64,
    },
    Unselect,
}

/// What a data frame tab showed last frame.
#[derive(Clone, Debug)]
pub struct ShownTable {
    pub node: String,
    /// Where the column headers were drawn, by column name.
    pub headers: Vec<(String, Rect)>,
    /// The cell texts of the rows in view, of the columns in view.
    pub rows: Vec<Vec<String>>,
    /// Which of those is highlighted as selected.
    pub selected: Option<usize>,
    /// Where the rows in view were drawn.
    pub row_rects: Vec<Rect>,
    /// The widths of the columns in view, by column name.
    pub widths: Vec<(String, f32)>,
    /// Whether the column of row numbers was drawn.
    pub row_numbers: bool,
    /// Where "Unselect" was drawn, if rows can be selected.
    pub unselect: Option<Rect>,
}

impl TableView {
    pub(crate) fn receive(&mut self, page: &Page) {
        if self.pending.as_ref().is_some_and(|(q, _)| *q == page.query)
            && let Some((_, info)) = self.pending.take()
        {
            self.page = Some((info, page.clone()));
        }
    }

    /// What "Copy" copies: the data frame of `run`, as the tab shows it.
    pub(crate) fn copy_of(
        &self,
        app: &PlexureApp,
        target: &Target,
        run: u64,
        info: &TableInfo,
    ) -> TableCopy {
        let mut query = table_copy::first_query(run, &target.path, self.sort_of(info));
        if target.stored {
            let mut nodes = app.snapshot.graph.nodes().iter();
            query.stored = nodes.find(|n| n.name == target.node).map(|n| n.id);
        }
        TableCopy::new(
            target.clone(),
            app.snapshot.graph_version,
            info.columns.to_vec(),
            self.settings.clone(),
            info.rows,
            query,
        )
    }

    /// Drops the rows.
    pub(crate) fn unload(&mut self) {
        self.page = None;
        self.pending = None;
    }

    /// What was asked for will not be answered.
    pub(crate) fn stop_waiting(&mut self) {
        self.pending = None;
    }

    pub(crate) fn shown(&self) -> Option<&ShownTable> {
        self.shown.as_ref()
    }

    /// Before drawing a frame, in which it may not be drawn.
    pub(crate) fn forget_shown(&mut self) {
        self.shown = None;
    }

    fn sort_of(&self, info: &TableInfo) -> Option<Sort> {
        let (column, descending) = self.settings.sort_in(&info.columns)?;
        Some(Sort { column, descending })
    }

    /// The query to send, if the rows `first..end` are neither there nor on the way.
    fn missing(
        &self,
        run: u64,
        path: &Path,
        sort: Option<Sort>,
        mark: Option<&Mark>,
        first: u64,
        end: u64,
    ) -> Option<PageQuery> {
        let covers = |q: &PageQuery| {
            q.run == run
                && q.sort == sort
                && q.mark.as_ref() == mark
                && q.offset <= first
                && q.offset + u64::from(q.limit) >= end
        };
        if self.page.as_ref().is_some_and(|(_, p)| covers(&p.query)) {
            return None;
        }
        // One at a time while scrolling; a new order or result does not wait.
        if self
            .pending
            .as_ref()
            .is_some_and(|(q, _)| q.run == run && q.sort == sort && q.mark.as_ref() == mark)
        {
            return None;
        }
        let offset = first / BLOCK * BLOCK;
        let limit = (end - offset).max(1).div_ceil(BLOCK) * BLOCK;
        Some(PageQuery {
            stored: None,
            run,
            path: path.clone(),
            sort,
            mark: mark.cloned(),
            offset,
            limit: u32::try_from(limit)
                .unwrap_or(u32::MAX)
                .min(plexure_core::table::MAX_PAGE),
        })
    }
}

/// The columns of `info` which the tab does not hide.
fn columns_of(view: &TableView, info: &TableInfo) -> Vec<usize> {
    view.settings.visible(&info.columns)
}

/// The result and data frame the tab of `target` shows now, if there is one.
pub(crate) fn current(
    app: &mut PlexureApp,
    target: &Target,
    view: &TableView,
) -> Option<(u64, TableInfo)> {
    let (run, item) = target_item(app, target, view.fixed.context()).ok()?;
    Some((run, item.table?))
}

/// The tab of a data frame.
pub(crate) fn show(app: &mut PlexureApp, ui: &mut Ui, target: &Target) {
    let Some(mut view) = app.tables.remove(target) else {
        return;
    };
    let context = view.fixed.context();
    let acting = app.acting_context(&view.fixed).unwrap_or(ROOT_CONTEXT);
    let table = target_item(app, target, context).and_then(|(run, item)| {
        let info = item
            .table
            .ok_or_else(|| NotThere::Gone("this is not a data frame (any more)".into()))?;
        Ok((run, info))
    });
    match table {
        Ok(current) => contents(app, ui, target, &mut view, Some(current)),
        // What there was stays while it is computed again.
        Err(NotThere::Computing(_)) if view.page.is_some() => {
            view.pending = None;
            contents(app, ui, target, &mut view, None);
        }
        Err(NotThere::Computing(why) | NotThere::Gone(why)) => {
            view.unload();
            ui.weak(why);
        }
    }
    let clicked = view.clicked.take();
    app.tables.insert(target.clone(), view);
    let table = table_ref(app, target);
    if let (Some(clicked), Some(table), Some(backend)) = (clicked, table, &mut app.backend) {
        match clicked {
            Clicked::Row {
                run,
                sort,
                position,
            } => backend.send(
                ui.ctx(),
                UiAction::SelectRow {
                    row: RowQuery {
                        table,
                        run,
                        sort,
                        position,
                    },
                    // Where it sets what it selects.
                    context: acting,
                },
            ),
            Clicked::Unselect => backend.send(
                ui.ctx(),
                UiAction::Unselect {
                    table,
                    context: acting,
                },
            ),
        }
    }
}

/// Which data frame the tab of `target` shows.
fn table_ref(app: &PlexureApp, target: &Target) -> Option<TableRef> {
    let mut nodes = app.snapshot.graph.nodes().iter();
    let node = nodes.find(|n| n.name == target.node)?.id;
    Some(TableRef {
        node,
        path: target.path.clone(),
        stored: target.stored,
    })
}

/// Of a data frame with these columns: `None` if its rows cannot be selected,
/// else which one is, if any, in `context` (`None`: the main scope).
fn selection(
    app: &PlexureApp,
    target: &Target,
    info: &TableInfo,
    context: Option<ContextId>,
) -> Option<Option<Mark>> {
    let table = table_ref(app, target)?;
    let graph = &app.snapshot.graph;
    let mapped = !select::targets(graph, table.node).is_empty();
    // A stored result can always be restored, if there are parameters to.
    let selectable = if table.stored {
        mapped || !graph.parameter_set(table.node).is_empty()
    } else {
        mapped && select::problem(graph, table.node, &info.columns).is_none()
    };
    if !selectable {
        return None;
    }
    let mut selected = app.selected_in(context).iter();
    Some(selected.find(|s| s.table == table).map(|s| s.mark.clone()))
}

/// `current` is the run and its data frame; `None` while there is none, when what
/// was loaded before is shown.
fn contents(
    app: &mut PlexureApp,
    ui: &mut Ui,
    target: &Target,
    view: &mut TableView,
    current: Option<(u64, TableInfo)>,
) {
    let node = target.label.as_str();
    let look = look(!app.hide_column_types);
    // The new result once rows of it are there, else the one before, if that has
    // anything to show.
    let before = view.page.as_ref().filter(|(info, page)| {
        current.as_ref().is_none_or(|(run, _)| {
            page.query.run != *run
                && info
                    .columns
                    .iter()
                    .any(|c| !view.settings.hidden.contains(&c.name))
        })
    });
    let stale = before.map(|(info, page)| (page.query.run, info.clone(), page.query.sort));
    let updating = stale.is_some();
    let (run, info, sort) = match (stale, &current) {
        (Some(before), _) => before,
        (None, Some((run, info))) => (*run, info.clone(), view.sort_of(info)),
        (None, None) => return,
    };
    // Stored results are always the session's to answer.
    let fetches = match target.stored {
        true => app.connected(),
        false => app.reaches(run),
    };
    // Selecting sets parameters, whatever computed the result.
    let connected = app.connected();
    let selection = selection(app, target, &info, app.acting_context(&view.fixed));
    let selectable = selection.is_some();
    let mark = selection.flatten();
    // What is being computed anew is not to be selected in, nor sorted.
    let drawn = Drawn {
        node,
        run,
        info: &info,
        sort,
        selectable: selectable && !updating && connected,
        sortable: fetches && !info.array && !updating,
        mark: mark.as_ref(),
    };
    let mut unselect = None;
    ui.horizontal(|ui| {
        ui.label(format!(
            "{} rows × {} columns",
            info.rows,
            info.columns.len()
        ));
        let first = view.top.round() as u64;
        let count = view.shown.as_ref().map_or(100, |s| s.rows.len() as u64);
        let shown = first..(first + count).min(info.rows);
        let mut settings = std::mem::take(&mut view.settings);
        table_widget::menus(
            ui,
            &mut settings,
            &drawn.rows(view),
            shown,
            look,
            Some(&mut app.hide_column_types),
        );
        view.settings = settings;
        // Of the result shown, not of the one before.
        let copyable = !updating && fetches && !columns_of(view, &info).is_empty();
        if table_copy::button(app, ui, target, node, copyable) {
            app.start_copy(ui.ctx(), view.copy_of(app, target, run, &info));
        }
        if selectable {
            let enabled = mark.is_some() && connected;
            let button = ui.add_enabled(enabled, egui::Button::new("✖"));
            button.widget_info(|| {
                egui::WidgetInfo::labeled(
                    egui::Role::Button,
                    enabled,
                    format!("unselect row of {node}"),
                )
            });
            unselect = Some(button.rect);
            if button.on_hover_text("Unselect").clicked() {
                view.clicked = Some(Clicked::Unselect);
            }
        }
        if view.pending.is_some() {
            spinner(ui);
        } else if !fetches && view.page.is_none() {
            ui.weak("offline");
        }
    });
    let columns = view.settings.visible(&info.columns);
    if columns.is_empty() && !updating {
        ui.weak(if info.columns.is_empty() {
            "no columns"
        } else {
            "all columns are hidden"
        });
        ui.allocate_space(ui.available_size());
        return;
    }

    let area = table_widget::allocate(ui, node, &mut view.top, info.rows, look.dtypes, None);
    let (first, end) = (area.first, area.end);
    if let Some((run, info)) = &current
        && fetches
    {
        // The new result may have fewer rows than the one still shown.
        let first = first.min(info.rows.saturating_sub(area.in_view));
        let end = (first + area.in_view).min(info.rows);
        let sort = view.sort_of(info);
        if let Some(mut query) = view.missing(*run, &target.path, sort, mark.as_ref(), first, end)
            && let Some(backend) = &mut app.backend
        {
            if target.stored {
                let mut nodes = app.snapshot.graph.nodes().iter();
                query.stored = nodes.find(|n| n.name == target.node).map(|n| n.id);
            }
            view.pending = Some((query.clone(), info.clone()));
            backend.ask(ui.ctx(), UiQuery::Page(query));
        }
    }

    let mut child = ui.new_child(
        UiBuilder::new()
            .max_rect(area.body)
            .layout(Layout::top_down(Align::Min)),
    );
    child.shrink_clip_rect(area.body);
    grid(&mut child, view, &drawn, &columns, first..end, look);
    if let Some(shown) = &mut view.shown {
        shown.unselect = unselect;
    }
    if updating {
        updating_overlay(ui, area.rect, node);
    }
}

/// Data frames have row numbers and show the types of their columns, unless the
/// user hides them.
fn look(dtypes: bool) -> Look {
    Look {
    dtypes,
    row_numbers: true,
    fit_unset: false,
    }
}

/// Which rows of which data frame are drawn.
struct Drawn<'a> {
    node: &'a str,
    run: u64,
    info: &'a TableInfo,
    sort: Option<Sort>,
    /// Clicking a row selects it.
    selectable: bool,
    /// Other rows can be fetched.
    sortable: bool,
    /// The selected row.
    mark: Option<&'a Mark>,
}

impl<'a> Drawn<'a> {
    /// The rows the widget draws: those of the page of this result and order.
    fn rows(&self, view: &'a TableView) -> PageRows<'a> {
        // Rows of another result or order are not shown.
        let page = view
            .page
            .as_ref()
            .map(|(_, p)| p)
            .filter(|p| p.query.run == self.run && p.query.sort == self.sort);
        PageRows {
            node: self.node,
            info: self.info,
            page,
            sort: self.sort,
            selectable: self.selectable,
            sortable: self.sortable,
            // Where the selected row is, once a page was asked for with it.
            marked: page
                .filter(|p| self.mark.is_some() && p.query.mark.as_ref() == self.mark)
                .and_then(|p| p.marked),
        }
    }
}

/// The rows of the page of a data frame which are there.
struct PageRows<'a> {
    node: &'a str,
    info: &'a TableInfo,
    page: Option<&'a Page>,
    sort: Option<Sort>,
    selectable: bool,
    sortable: bool,
    marked: Option<u64>,
}

impl Rows for PageRows<'_> {
    fn columns(&self) -> &[Column] {
        &self.info.columns
    }

    fn len(&self) -> u64 {
        self.info.rows
    }

    fn cell(&self, row: u64, column: usize) -> Cell {
        let value = self.page.and_then(|p| {
            let index = row.checked_sub(p.query.offset)?;
            let cells = p.rows.as_ref().ok()?.get(usize::try_from(index).ok()?)?;
            cells.get(column)
        });
        match value {
            Some(Some(text)) => Cell::Value(text.clone()),
            Some(None) => Cell::Null,
            None => Cell::Missing,
        }
    }

    fn sortable(&self) -> bool {
        self.sortable
    }

    fn order(&self) -> Option<(usize, bool)> {
        self.sort.map(|s| (s.column, s.descending))
    }

    fn row(&self, row: u64) -> RowState {
        let selected = self.marked == Some(row);
        // Only rows which are there can be clicked.
        let clickable = self.selectable && self.page.is_some_and(|p| p.rows.is_ok());
        let outdated = self.page.is_some_and(|p| p.outdated.contains(&row));
        RowState {
            selected,
            clickable,
            hover: (clickable && outdated).then(|| OUTDATED.to_owned()),
            label: clickable.then(|| format!("row {} of {}", row + 1, self.node)),
            ..RowState::default()
        }
    }

    fn error(&self) -> Option<&str> {
        self.page?.rows.as_ref().err().map(String::as_str)
    }

    fn text_selectable(&self) -> bool {
        // Else a click would not reach the row.
        !self.selectable
    }
}

/// The header and the rows in view, scrolling horizontally.
fn grid(
    ui: &mut Ui,
    view: &mut TableView,
    drawn: &Drawn<'_>,
    columns: &[usize],
    range: std::ops::Range<u64>,
    look: Look,
) {
    // Taken out for the time of the drawing: the rows borrow the view.
    let mut settings = std::mem::take(&mut view.settings);
    let rows = drawn.rows(view);
    let marked = rows.marked;
    let output = Table {
        salt: drawn.node,
        settings: &mut settings,
        rows: &rows,
        columns,
        range,
        look,
    }
    .show(ui);
    view.settings = settings;
    view.shown = Some(ShownTable {
        node: drawn.node.to_owned(),
        headers: output.headers,
        rows: output.rows,
        selected: output.selected,
        row_rects: output.row_rects,
        widths: output.widths,
        row_numbers: output.row_numbers,
        unselect: None,
    });
    // Clicking the selected row again does nothing.
    if let Some(position) = output.clicked.filter(|&row| marked != Some(row)) {
        view.clicked = Some(Clicked::Row {
            run: drawn.run,
            sort: drawn.sort,
            position,
        });
    }
    if output.sorted {
        view.top = 0.0;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use plexure_core::table::{DatetimeFormat, TimeFormats, ZoneChoice};

    #[test]
    fn time_formats_are_saved() {
        let mut view = TableView::default();
        view.settings.time_formats.datetime = DatetimeFormat::UnixMillis;
        view.settings.time_formats.zone = ZoneChoice::Utc;
        let json = serde_json::to_string(&view).unwrap();
        let back: TableView = serde_json::from_str(&json).unwrap();
        assert_eq!(back.settings.time_formats, view.settings.time_formats);
        let old: TableView = serde_json::from_str("{}").unwrap();
        assert_eq!(old.settings.time_formats, TimeFormats::default());
    }

    #[test]
    fn widths_and_row_numbers_are_saved() {
        let mut view = TableView::default();
        view.settings.widths.insert("path".into(), 321.0);
        view.settings.row_numbers_hidden = true;
        let json = serde_json::to_string(&view).unwrap();
        // The settings are among the other fields, as before.
        assert!(json.contains("\"row_numbers_hidden\":true"));
        let back: TableView = serde_json::from_str(&json).unwrap();
        assert_eq!(back.settings.width_of("path", "String"), 321.0);
        assert!(back.settings.row_numbers_hidden);
        // Older entries had neither.
        let old: TableView = serde_json::from_str("{}").unwrap();
        assert!(!old.settings.row_numbers_hidden);
        assert_eq!(
            old.settings.width_of("path", "String"),
            TableSettings::default().width_of("path", "String")
        );
    }
}
