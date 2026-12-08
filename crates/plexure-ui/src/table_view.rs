//! Tabs showing data frames. Only the rows in view are fetched (see
//! [`plexure_core::table`]) and drawn, so any number of rows stays responsive.
//!
//! The rows are scrolled by row number with a scroll bar of our own: egui scrolls
//! by `f32` points, which cannot tell millions of rows apart.
//!
//! While a result is computed again, the rows of the one before stay, until those
//! of the new one are there.

use crate::spinner::spinner;
use crate::tab_values::Fixed;
use crate::value_view::{NotThere, Target, target_item};
use crate::{PlexureApp, updating_overlay};
use egui::containers::menu::{MenuButton, MenuConfig};
use egui::{Align, Id, Layout, PopupCloseBehavior, Rect, RichText, Sense, Ui, UiBuilder, Vec2};
use plexure_core::table::{
    DateFormat, DatetimeFormat, DurationFormat, FloatFormat, TimeFormat, TimeFormats,
};
use plexure_core::tree::Path;
use plexure_core::{Mark, Page, PageQuery, RowQuery, Sort, TableInfo, TableRef, select};
use plexure_core::{ROOT_CONTEXT, UiAction, UiQuery};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

const HEADER_HEIGHT: f32 = 38.0;
const ROW_HEIGHT: f32 = 20.0;
const SCROLL_BAR_WIDTH: f32 = 12.0;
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
    /// Column name, and whether descending.
    sort: Option<(String, bool)>,
    /// Names of the hidden columns.
    hidden: BTreeSet<String>,
    /// Widths the user chose, by column name, in points.
    widths: BTreeMap<String, f32>,
    /// Whether the column of row numbers is hidden.
    row_numbers_hidden: bool,
    /// How the float columns are written.
    float_format: FloatFormat,
    /// How the dates, times and durations are written.
    time_formats: TimeFormats,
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
    /// The parameter values the tab fixes.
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
        let (name, descending) = self.sort.as_ref()?;
        let column = info.columns.iter().position(|c| &c.name == name)?;
        Some(Sort {
            column,
            descending: *descending,
        })
    }

    /// Ascending, then descending, then the order of the data frame.
    fn cycle_sort(&mut self, column: &str) {
        self.sort = match &self.sort {
            Some((name, false)) if name == column => Some((column.to_owned(), true)),
            Some((name, true)) if name == column => None,
            _ => Some((column.to_owned(), false)),
        };
        self.top = 0.0;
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

/// The tab of a data frame.
pub(crate) fn show(app: &mut PlexureApp, ui: &mut Ui, target: &Target) {
    let Some(mut view) = app.tables.remove(target) else {
        return;
    };
    let context = view.fixed.context();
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
                    context: context.unwrap_or(ROOT_CONTEXT),
                },
            ),
            Clicked::Unselect => backend.send(ui.ctx(), UiAction::Unselect(table)),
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
/// else which one is, if any. Which one is selected is only known in the root.
fn selection(
    app: &PlexureApp,
    target: &Target,
    info: &TableInfo,
    root: bool,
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
    let mut selected = app.snapshot.selected.iter().filter(|_| root);
    Some(selected.find(|s| s.table == table).map(|s| s.mark.clone()))
}

fn column_width(name: &str, dtype: &str) -> f32 {
    let chars = (name.chars().count() + 3).max(dtype.chars().count());
    (chars as f32 * 8.0).clamp(90.0, 240.0)
}

/// Widths the user can give a column.
const WIDTHS: std::ops::RangeInclusive<f32> = 30.0..=1000.0;
/// The width of the strip at the right edge of a header which resizes the column.
const HANDLE_WIDTH: f32 = 6.0;

impl TableView {
    /// The width of a column: the user's, else a default from its name and type.
    fn width_of(&self, name: &str, dtype: &str) -> f32 {
        self.widths.get(name).map_or_else(
            || column_width(name, dtype),
            |w| w.clamp(*WIDTHS.start(), *WIDTHS.end()),
        )
    }
}

/// The width which shows the header and every cell of `page` in `column`.
fn fit_width(
    ui: &Ui,
    info: &TableInfo,
    column: usize,
    float: FloatFormat,
    times: &TimeFormats,
    page: Option<&Page>,
) -> f32 {
    let measure = |text: &str, style: egui::TextStyle| {
        let font = style.resolve(ui.style());
        ui.painter()
            .layout_no_wrap(text.to_owned(), font, egui::Color32::WHITE)
            .size()
            .x
    };
    let column_info = &info.columns[column];
    // The name has its button's padding, and room for the sort arrow.
    let mut width = measure(&column_info.name, egui::TextStyle::Button) * 1.1 + 22.0;
    width = width.max(measure(&column_info.dtype, egui::TextStyle::Small));
    let is_float = column_info.is_float() && float != FloatFormat::Auto;
    let temporal = column_info.temporal();
    if let Some(Ok(rows)) = page.map(|p| &p.rows) {
        for cell in rows.iter().filter_map(|r| r.get(column)) {
            let text = match cell {
                Some(text) if is_float => float.apply(text).into_owned(),
                Some(text) if temporal.is_some() => {
                    times.apply(temporal.as_ref().unwrap(), text).into_owned()
                }
                Some(text) => text.replace(['\n', '\r'], " "),
                None => "null".to_owned(),
            };
            width = width.max(measure(&text, egui::TextStyle::Body));
        }
    }
    // The padding of a cell.
    (width + 12.0).clamp(*WIDTHS.start(), *WIDTHS.end()).ceil()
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
    // The new result once rows of it are there, else the one before, if that has
    // anything to show.
    let before = view.page.as_ref().filter(|(info, page)| {
        current.as_ref().is_none_or(|(run, _)| {
            page.query.run != *run && info.columns.iter().any(|c| !view.hidden.contains(&c.name))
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
    let selection = selection(app, target, &info, view.fixed.context().is_none());
    let selectable = selection.is_some();
    let mark = selection.flatten();
    let mut unselect = None;
    ui.horizontal(|ui| {
        ui.label(format!(
            "{} rows × {} columns",
            info.rows,
            info.columns.len()
        ));
        columns_menu(ui, view, &info);
        if info.columns.iter().any(|c| c.is_float()) {
            float_menu(ui, &mut view.float_format);
        }
        if info.columns.iter().any(|c| c.temporal().is_some()) {
            times_menu(ui, &mut view.time_formats, &info);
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
    let columns: Vec<usize> = (0..info.columns.len())
        .filter(|&i| !view.hidden.contains(&info.columns[i].name))
        .collect();
    if columns.is_empty() && !updating {
        ui.weak(if info.columns.is_empty() {
            "no columns"
        } else {
            "all columns are hidden"
        });
        ui.allocate_space(ui.available_size());
        return;
    }

    let (rect, _) = ui.allocate_exact_size(ui.available_size(), Sense::hover());
    let mut body = rect;
    body.max.x -= SCROLL_BAR_WIDTH;
    let in_view = (((rect.height() - HEADER_HEIGHT) / ROW_HEIGHT).floor()).max(1.0) as u64;
    let max_top = info.rows.saturating_sub(in_view) as f64;

    // Taken before the horizontal scroll area can claim it.
    if ui.rect_contains_pointer(rect) {
        let delta = ui.input_mut(|i| std::mem::take(&mut i.smooth_scroll_delta.y));
        view.top -= f64::from(delta / ROW_HEIGHT);
    }
    scroll_bar(ui, node, view, rect, in_view, info.rows);
    view.top = view.top.clamp(0.0, max_top);

    let first = view.top.round() as u64;
    let end = (first + in_view).min(info.rows);
    if let Some((run, info)) = &current
        && fetches
    {
        // The new result may have fewer rows than the one still shown.
        let first = first.min(info.rows.saturating_sub(in_view));
        let end = (first + in_view).min(info.rows);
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
            .max_rect(body)
            .layout(Layout::top_down(Align::Min)),
    );
    child.shrink_clip_rect(body);
    let drawn = Drawn {
        run,
        info: &info,
        sort,
        updating,
        // What is being computed anew is not to be selected in.
        selectable: selectable && !updating && connected,
        sortable: fetches && !info.array,
        mark: mark.as_ref(),
    };
    grid(&mut child, node, view, &drawn, &columns, first..end);
    if let Some(shown) = &mut view.shown {
        shown.unselect = unselect;
    }
    if updating {
        updating_overlay(ui, rect, node);
    }
}

/// Which rows of which data frame are drawn.
struct Drawn<'a> {
    run: u64,
    info: &'a TableInfo,
    sort: Option<Sort>,
    /// It is an earlier result than the node's.
    updating: bool,
    /// Clicking a row selects it.
    selectable: bool,
    /// Other rows can be fetched.
    sortable: bool,
    /// The selected row.
    mark: Option<&'a Mark>,
}

/// A menu to choose how floats are written.
fn float_menu(ui: &mut Ui, format: &mut FloatFormat) {
    let label = match *format {
        FloatFormat::Auto => "Floats".to_owned(),
        FloatFormat::Fixed(0) => "0".to_owned(),
        FloatFormat::Fixed(n) => format!("0.{}", "0".repeat(n.into())),
        FloatFormat::Scientific(0) => "0e0".to_owned(),
        FloatFormat::Scientific(n) => format!("0.{}e0", "0".repeat(n.into())),
    };
    MenuButton::new(label)
        .config(MenuConfig::new().close_behavior(PopupCloseBehavior::CloseOnClickOutside))
        .ui(ui, |ui| {
            let digits = match *format {
                FloatFormat::Auto => 2,
                FloatFormat::Fixed(n) | FloatFormat::Scientific(n) => n,
            };
            let choices = [
                ("Auto", FloatFormat::Auto),
                ("Fixed decimals", FloatFormat::Fixed(digits)),
                ("Scientific", FloatFormat::Scientific(digits)),
            ];
            for (name, choice) in choices {
                let same = std::mem::discriminant(format) == std::mem::discriminant(&choice);
                let response = ui.selectable_label(same, name);
                response.widget_info(|| {
                    egui::WidgetInfo::selected(
                        egui::Role::RadioButton,
                        true,
                        same,
                        format!("float format {name}"),
                    )
                });
                if response.clicked() {
                    *format = choice;
                }
            }
            if let FloatFormat::Fixed(n) | FloatFormat::Scientific(n) = format {
                ui.horizontal(|ui| {
                    ui.label("Digits");
                    ui.add(egui::DragValue::new(n).range(0..=FloatFormat::MAX_DIGITS));
                });
            }
        });
}

/// A menu to choose how dates, times and durations are written, with a section for each
/// kind the table has.
fn times_menu(ui: &mut Ui, formats: &mut TimeFormats, info: &TableInfo) {
    use plexure_core::table::Temporal;
    let kinds: Vec<Temporal> = info.columns.iter().filter_map(|c| c.temporal()).collect();
    let has = |f: fn(&Temporal) -> bool| kinds.iter().any(f);
    let zoned = kinds
        .iter()
        .any(|k| matches!(k, Temporal::Datetime { zone: Some(_), .. }));
    fn choose<T: Copy + PartialEq>(
        ui: &mut Ui,
        title: &str,
        current: &mut T,
        all: &[T],
        name: fn(T) -> &'static str,
    ) {
        ui.label(egui::RichText::new(title).weak());
        for &choice in all {
            let response = ui.selectable_label(*current == choice, name(choice));
            response.widget_info(|| {
                egui::WidgetInfo::selected(
                    egui::Role::RadioButton,
                    true,
                    *current == choice,
                    format!("{title} format {}", name(choice)),
                )
            });
            if response.clicked() {
                *current = choice;
            }
        }
    }
    MenuButton::new("Times")
        .config(MenuConfig::new().close_behavior(PopupCloseBehavior::CloseOnClickOutside))
        .ui(ui, |ui| {
            if has(|k| matches!(k, Temporal::Datetime { .. })) {
                choose(
                    ui,
                    "Datetime",
                    &mut formats.datetime,
                    &DatetimeFormat::ALL,
                    DatetimeFormat::name,
                );
                if zoned {
                    ui.checkbox(&mut formats.utc, "in UTC").widget_info(|| {
                        egui::WidgetInfo::selected(
                            egui::Role::CheckBox,
                            true,
                            formats.utc,
                            "times in UTC",
                        )
                    });
                }
            }
            if has(|k| matches!(k, Temporal::Date)) {
                choose(
                    ui,
                    "Date",
                    &mut formats.date,
                    &DateFormat::ALL,
                    DateFormat::name,
                );
            }
            if has(|k| matches!(k, Temporal::Time)) {
                choose(
                    ui,
                    "Time",
                    &mut formats.time,
                    &TimeFormat::ALL,
                    TimeFormat::name,
                );
            }
            if has(|k| matches!(k, Temporal::Duration { .. })) {
                choose(
                    ui,
                    "Duration",
                    &mut formats.duration,
                    &DurationFormat::ALL,
                    DurationFormat::name,
                );
            }
        });
}

/// A menu to hide and unhide columns.
fn columns_menu(ui: &mut Ui, view: &mut TableView, info: &TableInfo) {
    let hidden = info
        .columns
        .iter()
        .filter(|c| view.hidden.contains(&c.name))
        .count();
    let label = if hidden == 0 {
        "Columns".to_owned()
    } else {
        format!("Columns ({hidden} hidden)")
    };
    MenuButton::new(label)
        .config(MenuConfig::new().close_behavior(PopupCloseBehavior::CloseOnClickOutside))
        .ui(ui, |ui| {
            if ui.button("Fit columns").clicked() {
                let page = view.page.as_ref().map(|(_, p)| p);
                let fitted: Vec<_> = (0..info.columns.len())
                    .filter(|&i| !view.hidden.contains(&info.columns[i].name))
                    .map(|i| {
                        let width =
                            fit_width(ui, info, i, view.float_format, &view.time_formats, page);
                        (info.columns[i].name.clone(), width)
                    })
                    .collect();
                view.widths.extend(fitted);
            }
            ui.checkbox(&mut view.row_numbers_hidden, "Hide row numbers")
                .widget_info(|| {
                    egui::WidgetInfo::selected(
                        egui::Role::CheckBox,
                        true,
                        view.row_numbers_hidden,
                        "hide row numbers",
                    )
                });
            ui.horizontal(|ui| {
                if ui.button("Show all").clicked() {
                    view.hidden.clear();
                }
                if ui.button("Hide all").clicked() {
                    view.hidden
                        .extend(info.columns.iter().map(|c| c.name.clone()));
                }
            });
            let height = ui.spacing().interact_size.y;
            egui::ScrollArea::vertical().max_height(300.0).show_rows(
                ui,
                height,
                info.columns.len(),
                |ui, range| {
                    for column in &info.columns[range] {
                        let mut shown = !view.hidden.contains(&column.name);
                        let checkbox = ui.checkbox(&mut shown, &column.name);
                        checkbox.widget_info(|| {
                            egui::WidgetInfo::selected(
                                egui::Role::CheckBox,
                                true,
                                shown,
                                format!("column {}", column.name),
                            )
                        });
                        if checkbox.changed() {
                            if shown {
                                view.hidden.remove(&column.name);
                            } else {
                                view.hidden.insert(column.name.clone());
                            }
                        }
                    }
                },
            );
        });
}

fn scroll_bar(ui: &mut Ui, node: &str, view: &mut TableView, rect: Rect, in_view: u64, rows: u64) {
    if rows <= in_view {
        return;
    }
    let mut track = rect;
    track.min.x = rect.right() - SCROLL_BAR_WIDTH + 2.0;
    track.min.y += HEADER_HEIGHT;
    let handle = (track.height() * (in_view as f64 / rows as f64) as f32)
        .max(20.0)
        .min(track.height());
    let travel = (track.height() - handle).max(1.0);
    let max_top = (rows - in_view) as f64;

    let response = ui.interact(
        track,
        Id::unique(("table-scroll", node)),
        Sense::click_and_drag(),
    );
    response.widget_info(|| {
        egui::WidgetInfo::labeled(
            egui::Role::ScrollBar,
            true,
            format!("scroll table of {node}"),
        )
    });
    if (response.dragged() || response.clicked())
        && let Some(pointer) = response.interact_pointer_pos()
    {
        let fraction = ((pointer.y - track.top() - handle / 2.0) / travel).clamp(0.0, 1.0);
        view.top = f64::from(fraction) * max_top;
    }

    let fraction = (view.top.clamp(0.0, max_top) / max_top) as f32;
    let visuals = ui.style().interact(&response);
    ui.painter()
        .rect_filled(track, 3.0, ui.visuals().extreme_bg_color);
    ui.painter().rect_filled(
        Rect::from_min_size(
            track.min + egui::vec2(0.0, fraction * travel),
            egui::vec2(track.width(), handle),
        ),
        3.0,
        visuals.fg_stroke.color.gamma_multiply(0.6),
    );
}

/// Puts widgets in a cell, left aligned.
fn cell<R>(ui: &mut Ui, rect: Rect, layout: Layout, add: impl FnOnce(&mut Ui) -> R) -> R {
    let mut child = ui.new_child(
        UiBuilder::new()
            .max_rect(rect.shrink2(egui::vec2(4.0, 0.0)))
            .layout(layout),
    );
    child.shrink_clip_rect(rect);
    add(&mut child)
}

/// A small triangle pointing up (ascending) or down.
fn sort_arrow(ui: &mut Ui, descending: bool) {
    let (rect, _) = ui.allocate_exact_size(egui::vec2(8.0, 8.0), Sense::hover());
    let (base, tip) = if descending {
        (rect.top() + 1.0, rect.bottom() - 1.0)
    } else {
        (rect.bottom() - 1.0, rect.top() + 1.0)
    };
    ui.painter().add(egui::Shape::convex_polygon(
        vec![
            egui::pos2(rect.left(), base),
            egui::pos2(rect.right(), base),
            egui::pos2(rect.center().x, tip),
        ],
        ui.visuals().text_color(),
        egui::Stroke::NONE,
    ));
}

/// The header and the rows in view, scrolling horizontally.
fn grid(
    ui: &mut Ui,
    node: &str,
    view: &mut TableView,
    drawn: &Drawn<'_>,
    columns: &[usize],
    rows: std::ops::Range<u64>,
) {
    let &Drawn {
        run,
        info,
        sort,
        updating,
        selectable,
        sortable,
        mark,
    } = drawn;
    let float_format = view.float_format;
    let time_formats = view.time_formats;
    let number_width = if view.row_numbers_hidden {
        0.0
    } else {
        (info.rows.to_string().len() as f32 * 8.0 + 12.0).max(32.0)
    };
    let widths: Vec<f32> = columns
        .iter()
        .map(|&i| view.width_of(&info.columns[i].name, &info.columns[i].dtype))
        .collect();
    let size = Vec2::new(
        number_width + widths.iter().sum::<f32>(),
        ui.available_height(),
    );
    // Rows of another result or order are not shown.
    let page = view
        .page
        .as_ref()
        .map(|(_, p)| p)
        .filter(|p| p.query.run == run && p.query.sort == sort);
    let error = page.and_then(|p| p.rows.as_ref().err()).cloned();
    let mut shown = ShownTable {
        node: node.to_owned(),
        headers: Vec::new(),
        rows: vec![Vec::new(); (rows.end - rows.start) as usize],
        selected: None,
        row_rects: Vec::new(),
        widths: Vec::new(),
        row_numbers: number_width > 0.0,
        unselect: None,
    };
    let mut clicked = None;
    // Widths the user changed this frame.
    let mut resized: Vec<(String, f32)> = Vec::new();
    // Where the selected row is, once a page was asked for with it.
    let marked = page
        .filter(|p| mark.is_some() && p.query.mark.as_ref() == mark)
        .and_then(|p| p.marked);
    let mut picked = None;

    egui::ScrollArea::horizontal()
        .id_salt(("table-columns", node))
        .auto_shrink(false)
        .show_viewport(ui, |ui, viewport| {
            let (area, _) = ui.allocate_exact_size(size, Sense::hover());
            let stripe = ui.visuals().faint_bg_color;
            let row_top = |i: usize| area.top() + HEADER_HEIGHT + i as f32 * ROW_HEIGHT;
            for (i, row) in rows.clone().enumerate() {
                let line = Rect::from_min_size(
                    egui::pos2(area.left(), row_top(i)),
                    egui::vec2(area.width(), ROW_HEIGHT),
                );
                if marked == Some(row) {
                    let color = ui.visuals().selection.bg_fill;
                    ui.painter().rect_filled(line, 0.0, color);
                    shown.selected = Some(i);
                } else if row % 2 == 1 {
                    ui.painter().rect_filled(line, 0.0, stripe);
                }
                shown.row_rects.push(line.intersect(ui.clip_rect()));
                // Only rows which are there can be clicked.
                if selectable && page.is_some_and(|p| p.rows.is_ok()) {
                    let id = Id::unique(("table-row", node, row));
                    let response = ui
                        .interact(line, id, Sense::click())
                        .on_hover_cursor(egui::CursorIcon::PointingHand);
                    response.widget_info(|| {
                        egui::WidgetInfo::selected(
                            egui::Role::Button,
                            true,
                            marked == Some(row),
                            format!("row {} of {node}", row + 1),
                        )
                    });
                    if response.hovered() && marked != Some(row) {
                        let color = ui.visuals().widgets.hovered.weak_bg_fill;
                        ui.painter()
                            .rect_filled(line, 0.0, color.gamma_multiply(0.5));
                    }
                    let outdated = page.is_some_and(|p| p.outdated.contains(&row));
                    let response = if outdated {
                        response.on_hover_text(OUTDATED)
                    } else {
                        response
                    };
                    // Clicking the selected row again does nothing.
                    if response.clicked() && marked != Some(row) {
                        picked = Some(row);
                    }
                }
                if number_width > 0.0 {
                    let number =
                        Rect::from_min_size(line.min, egui::vec2(number_width, ROW_HEIGHT));
                    cell(ui, number, Layout::left_to_right(Align::Center), |ui| {
                        ui.weak((row + 1).to_string());
                    });
                }
            }

            let mut x = area.left() + number_width;
            for (&column, &width) in columns.iter().zip(&widths) {
                let left = x;
                x += width;
                // Only the columns in view, there may be very many.
                if x - area.left() < viewport.left() || left - area.left() > viewport.right() {
                    continue;
                }
                shown
                    .widths
                    .push((info.columns[column].name.clone(), width));
                let table = info;
                let info = &info.columns[column];
                let temporal = info.temporal();
                let header = Rect::from_min_size(
                    egui::pos2(left, area.top()),
                    egui::vec2(width, HEADER_HEIGHT),
                );
                // `Some(descending)` if sorted by this column.
                let order = sort.filter(|s| s.column == column).map(|s| s.descending);
                let label = match order {
                    Some(false) => format!("sort by {} (ascending)", info.name),
                    Some(true) => format!("sort by {} (descending)", info.name),
                    None => format!("sort by {}", info.name),
                };
                cell(ui, header, Layout::top_down(Align::Min), |ui| {
                    let name = egui::Button::new(RichText::new(&info.name).strong())
                        .frame(false)
                        .truncate();
                    let button = ui
                        .horizontal(|ui| {
                            // Leaves room for the arrow.
                            ui.set_max_width(ui.available_width() - 14.0);
                            let button = ui.add_enabled(sortable, name);
                            if let Some(descending) = order {
                                sort_arrow(ui, descending);
                            }
                            button
                        })
                        .inner;
                    button.widget_info(|| {
                        egui::WidgetInfo::labeled(egui::Role::Button, sortable, &label)
                    });
                    shown.headers.push((info.name.clone(), button.rect));
                    let button = if sortable {
                        button.on_hover_text("Sort")
                    } else {
                        button
                    };
                    if button.clicked() {
                        clicked = Some(info.name.clone());
                    }
                    ui.add(egui::Label::new(RichText::new(&info.dtype).weak().small()).truncate());
                });

                // The right edge of the header resizes the column; drawn after the
                // cells of the header, so that it is on top and the scroll area
                // does not take the drag.
                let handle = Rect::from_min_size(
                    egui::pos2(left + width - HANDLE_WIDTH / 2.0, area.top()),
                    egui::vec2(HANDLE_WIDTH, HEADER_HEIGHT),
                );
                let id = Id::unique(("table-resize", node, &info.name));
                let response = ui
                    .interact(handle, id, Sense::click_and_drag())
                    .on_hover_and_drag_cursor(egui::CursorIcon::ResizeColumn);
                response.widget_info(|| {
                    egui::WidgetInfo::labeled(
                        egui::Role::Button,
                        true,
                        format!("resize column {}", info.name),
                    )
                });
                if response.double_clicked() {
                    let fit = fit_width(ui, table, column, float_format, &time_formats, page);
                    resized.push((info.name.clone(), fit));
                } else if response.dragged() {
                    let wider =
                        (width + response.drag_delta().x).clamp(*WIDTHS.start(), *WIDTHS.end());
                    resized.push((info.name.clone(), wider));
                }

                for (i, row) in rows.clone().enumerate() {
                    let value = page.and_then(|p| {
                        let index = row.checked_sub(p.query.offset)?;
                        let cells = p.rows.as_ref().ok()?.get(usize::try_from(index).ok()?)?;
                        cells.get(column)
                    });
                    let float = info.is_float() && float_format != FloatFormat::Auto;
                    let numeric = float
                        || temporal
                            .as_ref()
                            .is_some_and(|t| time_formats.is_numeric(t));
                    let (text, weak) = match value {
                        Some(Some(text)) if float => (float_format.apply(text).into_owned(), false),
                        Some(Some(text)) if temporal.is_some() => (
                            time_formats
                                .apply(temporal.as_ref().unwrap(), text)
                                .into_owned(),
                            false,
                        ),
                        Some(Some(text)) => (text.replace(['\n', '\r'], " "), false),
                        Some(None) => ("null".to_owned(), true),
                        None => ("…".to_owned(), true),
                    };
                    shown.rows[i].push(text.clone());
                    let rect = Rect::from_min_size(
                        egui::pos2(left, row_top(i)),
                        egui::vec2(width, ROW_HEIGHT),
                    );
                    let layout = if numeric {
                        Layout::right_to_left(Align::Center)
                    } else {
                        Layout::left_to_right(Align::Center)
                    };
                    cell(ui, rect, layout, |ui| {
                        let mut text = RichText::new(text);
                        if weak {
                            text = text.weak();
                        }
                        // Else a click would not reach the row.
                        ui.add(egui::Label::new(text).truncate().selectable(!selectable));
                    });
                }
            }
        });

    if let Some(error) = error {
        ui.painter().text(
            ui.max_rect().left_top() + egui::vec2(8.0, HEADER_HEIGHT + 4.0),
            egui::Align2::LEFT_TOP,
            error,
            egui::FontId::proportional(13.0),
            ui.visuals().error_fg_color,
        );
    }
    view.shown = Some(shown);
    if !resized.is_empty() {
        view.widths.extend(resized);
        ui.ctx().request_repaint();
    }
    if let Some(position) = picked {
        view.clicked = Some(Clicked::Row {
            run,
            sort,
            position,
        });
    }
    // The order of what is on its way is not changed.
    if let Some(column) = clicked.filter(|_| !updating) {
        view.cycle_sort(&column);
        ui.ctx().request_repaint();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn time_formats_are_saved() {
        let mut view = TableView::default();
        view.time_formats.datetime = DatetimeFormat::UnixMillis;
        view.time_formats.utc = true;
        let json = serde_json::to_string(&view).unwrap();
        let back: TableView = serde_json::from_str(&json).unwrap();
        assert_eq!(back.time_formats, view.time_formats);
        let old: TableView = serde_json::from_str("{}").unwrap();
        assert_eq!(old.time_formats, TimeFormats::default());
    }

    #[test]
    fn widths_and_row_numbers_are_saved() {
        let mut view = TableView::default();
        view.widths.insert("path".into(), 321.0);
        view.row_numbers_hidden = true;
        let json = serde_json::to_string(&view).unwrap();
        let back: TableView = serde_json::from_str(&json).unwrap();
        assert_eq!(back.width_of("path", "String"), 321.0);
        assert!(back.row_numbers_hidden);
        // Older entries had neither.
        let old: TableView = serde_json::from_str("{}").unwrap();
        assert!(!old.row_numbers_hidden);
        assert_eq!(
            old.width_of("path", "String"),
            column_width("path", "String")
        );
    }
}
