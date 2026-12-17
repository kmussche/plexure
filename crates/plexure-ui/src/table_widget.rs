//! The one widget which draws tables: a header with sort arrows and the data types,
//! columns of fitted or dragged widths, rows in view, a scroll bar by row number, and
//! the menus of columns, floats and times. What it draws is whatever implements
//! [`Rows`]: the pages of a data frame (`table_view.rs`) or rows in memory
//! (`statistics_view.rs`). What a click on a row means is for the tab to decide.
//!
//! The rows are scrolled by row number with a scroll bar of our own: egui scrolls by
//! `f32` points, which cannot tell millions of rows apart.

use egui::containers::menu::{MenuButton, MenuConfig};
use egui::{Align, Color32, Id, Layout, PopupCloseBehavior, Rect, RichText, Sense, Ui, UiBuilder};
use plexure_core::TimeZone;
use plexure_core::table::{
    Column, DateFormat, DatetimeFormat, DurationFormat, FloatFormat, Temporal, TimeFormat,
    TimeFormats, ZoneChoice,
};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::ops::Range;

/// The header of a table which shows the data types of its columns.
pub(crate) const HEADER_HEIGHT: f32 = 38.0;
/// The header of a table without them.
const COMPACT_HEADER_HEIGHT: f32 = 24.0;
pub(crate) const ROW_HEIGHT: f32 = 20.0;
const SCROLL_BAR_WIDTH: f32 = 12.0;
/// Widths the user can give a column.
const WIDTHS: std::ops::RangeInclusive<f32> = 30.0..=1000.0;
/// The width of the strip at the right edge of a header which resizes the column.
const HANDLE_WIDTH: f32 = 6.0;

/// What is in a cell, as far as it is known.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Cell {
    /// The text as the data has it; floats and times are written by the widget
    /// as the settings say.
    Value(String),
    Null,
    /// Not there (yet).
    Missing,
}

/// What a row looks like, and what can be done to it.
#[derive(Clone, Debug, Default)]
pub(crate) struct RowState {
    pub selected: bool,
    /// Another background than the stripe.
    pub fill: Option<Color32>,
    pub weak: bool,
    /// Clicking it is reported by [`Output::clicked`].
    pub clickable: bool,
    /// What the pointer on the row says.
    pub hover: Option<String>,
    /// Gives the row a widget (for the pointer and for tests) with this name.
    pub label: Option<String>,
}

/// The rows of a table.
pub(crate) trait Rows {
    fn columns(&self) -> &[Column];
    fn len(&self) -> u64;
    fn cell(&self, row: u64, column: usize) -> Cell;
    /// Whether the headers can be clicked to sort.
    fn sortable(&self) -> bool;
    /// The column the rows are in the order of, and whether descending.
    fn order(&self) -> Option<(usize, bool)>;
    fn row(&self, _row: u64) -> RowState {
        RowState::default()
    }
    /// Whether the cells of this column are aligned to the right.
    fn numeric(&self, _column: usize) -> bool {
        false
    }
    /// Why there are no rows.
    fn error(&self) -> Option<&str> {
        None
    }
    /// Whether the text of cells can be selected with the pointer, which a click on
    /// a row would not reach.
    fn text_selectable(&self) -> bool {
        true
    }
}

/// How a table is viewed, saved with the tab.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct TableSettings {
    /// Column name, and whether descending.
    pub sort: Option<(String, bool)>,
    /// Names of the hidden columns.
    pub hidden: BTreeSet<String>,
    /// Widths the user chose, by column name, in points.
    pub widths: BTreeMap<String, f32>,
    /// Whether the column of row numbers is hidden.
    pub row_numbers_hidden: bool,
    /// How the float columns are written.
    pub float_format: FloatFormat,
    /// How the dates, times and durations are written.
    pub time_formats: TimeFormats,
}

impl TableSettings {
    /// The width of a column: the user's, else a default from its name and type.
    pub fn width_of(&self, name: &str, dtype: &str) -> f32 {
        self.widths.get(name).map_or_else(
            || column_width(name, dtype),
            |w| w.clamp(*WIDTHS.start(), *WIDTHS.end()),
        )
    }

    /// Ascending, then descending, then the order of the data.
    pub fn cycle_sort(&mut self, column: &str) {
        self.sort = match &self.sort {
            Some((name, false)) if name == column => Some((column.to_owned(), true)),
            Some((name, true)) if name == column => None,
            _ => Some((column.to_owned(), false)),
        };
    }

    /// The column of `columns` the user sorts by, and whether descending.
    pub fn sort_in(&self, columns: &[Column]) -> Option<(usize, bool)> {
        let (name, descending) = self.sort.as_ref()?;
        let column = columns.iter().position(|c| &c.name == name)?;
        Some((column, *descending))
    }

    /// The indices of the columns which are not hidden.
    pub fn visible(&self, columns: &[Column]) -> Vec<usize> {
        (0..columns.len())
            .filter(|&i| !self.hidden.contains(&columns[i].name))
            .collect()
    }
}

fn column_width(name: &str, dtype: &str) -> f32 {
    let chars = (name.chars().count() + 3).max(dtype.chars().count());
    (chars as f32 * 8.0).clamp(90.0, 240.0)
}

const LOCAL_ZONE: &str = "local-zone";

/// Tells the tables the zone of whoever looks.
pub(crate) fn set_local_zone(ctx: &egui::Context, zone: &TimeZone) {
    ctx.data_mut(|data| data.insert_temp(Id::unique(LOCAL_ZONE), zone.clone()));
}

fn local_zone(ui: &Ui) -> TimeZone {
    let told = ui.data(|data| data.get_temp::<TimeZone>(Id::unique(LOCAL_ZONE)));
    told.unwrap_or_else(TimeZone::system)
}

/// The text of a cell, in the formats of `settings`, and whether it is weak.
pub(crate) fn cell_text(
    settings: &TableSettings,
    column: &Column,
    cell: Cell,
    local: &TimeZone,
) -> (String, bool) {
    match cell {
        Cell::Value(text) if column.has_floats() && settings.float_format != FloatFormat::Auto => {
            (settings.float_format.apply_to(column, &text).into_owned(), false)
        }
        Cell::Value(text) => match column.temporal() {
            Some(temporal) => (
                settings
                    .time_formats
                    .apply(&temporal, &text, local)
                    .replace(['\n', '\r'], " "),
                false,
            ),
            None => (text.replace(['\n', '\r'], " "), false),
        },
        Cell::Null => ("null".to_owned(), true),
        Cell::Missing => ("…".to_owned(), true),
    }
}

/// The width which shows the header and every cell of `range` in `column`.
fn fit_width(
    ui: &Ui,
    rows: &dyn Rows,
    settings: &TableSettings,
    column: usize,
    range: Range<u64>,
    dtypes: bool,
) -> f32 {
    let measure = |text: &str, style: egui::TextStyle| {
        let font = style.resolve(ui.style());
        ui.painter()
            .layout_no_wrap(text.to_owned(), font, Color32::WHITE)
            .size()
            .x
    };
    let info = &rows.columns()[column];
    let local = local_zone(ui);
    // The name has its button's padding, and room for the sort arrow.
    let mut width = measure(&info.name, egui::TextStyle::Button) * 1.1 + 22.0;
    if dtypes {
        width = width.max(measure(&info.dtype, egui::TextStyle::Small));
    }
    for row in range {
        let cell = rows.cell(row, column);
        if cell != Cell::Missing {
            let (text, _) = cell_text(settings, info, cell, &local);
            width = width.max(measure(&text, egui::TextStyle::Body));
        }
    }
    // The padding of a cell.
    (width + 12.0).clamp(*WIDTHS.start(), *WIDTHS.end()).ceil()
}

/// Where the rows in view are, once scrolled.
pub(crate) struct Area {
    /// All of it, with the scroll bar.
    pub rect: Rect,
    /// Without the scroll bar.
    pub body: Rect,
    pub first: u64,
    pub end: u64,
    pub in_view: u64,
}

fn header_height(dtypes: bool) -> f32 {
    if dtypes {
        HEADER_HEIGHT
    } else {
        COMPACT_HEADER_HEIGHT
    }
}

/// Takes the space left, scrolls by the wheel and the scroll bar (`top` is the first
/// row in view, fractional while scrolling), and says which rows are in view. With
/// `reveal`, a row, `top` is moved to show it if it is not.
pub(crate) fn allocate(
    ui: &mut Ui,
    salt: &str,
    top: &mut f64,
    rows: u64,
    dtypes: bool,
    reveal: Option<u64>,
) -> Area {
    let header = header_height(dtypes);
    let (rect, _) = ui.allocate_exact_size(ui.available_size(), Sense::hover());
    let mut body = rect;
    body.max.x -= SCROLL_BAR_WIDTH;
    let in_view = (((rect.height() - header) / ROW_HEIGHT).floor()).max(1.0) as u64;
    let max_top = rows.saturating_sub(in_view) as f64;

    // Taken before the horizontal scroll area can claim it.
    if ui.rect_contains_pointer(rect) {
        let delta = ui.input_mut(|i| std::mem::take(&mut i.smooth_scroll_delta.y));
        *top -= f64::from(delta / ROW_HEIGHT);
    }
    if let Some(row) = reveal
        && (row < top.floor() as u64 || row >= top.floor() as u64 + in_view)
    {
        *top = row.saturating_sub(in_view / 2) as f64;
    }
    scroll_bar(ui, salt, top, rect, header, in_view, rows);
    *top = top.clamp(0.0, max_top);
    let first = top.round() as u64;
    Area {
        rect,
        body,
        first,
        end: (first + in_view).min(rows),
        in_view,
    }
}

fn scroll_bar(
    ui: &mut Ui,
    salt: &str,
    top: &mut f64,
    rect: Rect,
    header: f32,
    in_view: u64,
    rows: u64,
) {
    if rows <= in_view {
        return;
    }
    let mut track = rect;
    track.min.x = rect.right() - SCROLL_BAR_WIDTH + 2.0;
    track.min.y += header;
    let handle = (track.height() * (in_view as f64 / rows as f64) as f32)
        .max(20.0)
        .min(track.height());
    let travel = (track.height() - handle).max(1.0);
    let max_top = (rows - in_view) as f64;

    let response = ui.interact(
        track,
        Id::unique(("table-scroll", salt)),
        Sense::click_and_drag(),
    );
    response.widget_info(|| {
        egui::WidgetInfo::labeled(
            egui::Role::ScrollBar,
            true,
            format!("scroll table of {salt}"),
        )
    });
    if (response.dragged() || response.clicked())
        && let Some(pointer) = response.interact_pointer_pos()
    {
        let fraction = ((pointer.y - track.top() - handle / 2.0) / travel).clamp(0.0, 1.0);
        *top = f64::from(fraction) * max_top;
    }

    let fraction = (top.clamp(0.0, max_top) / max_top) as f32;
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

/// How a table looks beyond what its user chose.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Look {
    /// Whether the headers show the data types.
    pub dtypes: bool,
    /// Whether there is a column of row numbers, which the user may hide.
    pub row_numbers: bool,
    /// Whether a column without a width of the user's is as wide as its rows in
    /// view, not as its name and type say.
    pub fit_unset: bool,
}

/// What was drawn, and what the user did.
#[derive(Debug, Default)]
pub(crate) struct Output {
    /// Where the column headers were drawn, by column name.
    pub headers: Vec<(String, Rect)>,
    /// The cell texts of the rows in view, of the columns in view.
    pub rows: Vec<Vec<String>>,
    /// Which of those is highlighted as selected.
    pub selected: Option<usize>,
    pub row_rects: Vec<Rect>,
    /// The widths of the columns in view, by column name.
    pub widths: Vec<(String, f32)>,
    pub row_numbers: bool,
    /// A row, clicked.
    pub clicked: Option<u64>,
    /// A header was clicked, and the order in the settings changed.
    pub sorted: bool,
}

/// The header and the rows in view of a table, scrolling horizontally.
pub(crate) struct Table<'a> {
    /// What tells this table from the others, in ids and labels.
    pub salt: &'a str,
    pub settings: &'a mut TableSettings,
    pub rows: &'a dyn Rows,
    /// The columns to draw, by index in [`Rows::columns`].
    pub columns: &'a [usize],
    /// The rows in view.
    pub range: Range<u64>,
    pub look: Look,
}

impl Table<'_> {
    pub fn show(self, ui: &mut Ui) -> Output {
        let Self {
            salt,
            settings,
            rows,
            columns,
            range,
            look,
        } = self;
        let Look {
            dtypes,
            row_numbers,
            fit_unset,
        } = look;
        let header_height = header_height(dtypes);
        let sortable = rows.sortable();
        let order = rows.order();
        let number_width = if settings.row_numbers_hidden || !row_numbers {
            0.0
        } else {
            (rows.len().to_string().len() as f32 * 8.0 + 12.0).max(32.0)
        };
        let widths: Vec<f32> = columns
            .iter()
            .map(|&i| {
                let info = &rows.columns()[i];
                match settings.widths.get(&info.name) {
                    None if fit_unset => fit_width(ui, rows, settings, i, range.clone(), dtypes),
                    _ => settings.width_of(&info.name, if dtypes { &info.dtype } else { "" }),
                }
            })
            .collect();
        let size = egui::Vec2::new(
            number_width + widths.iter().sum::<f32>(),
            ui.available_height(),
        );
        let mut out = Output {
            rows: vec![Vec::new(); (range.end - range.start) as usize],
            row_numbers: number_width > 0.0,
            ..Output::default()
        };
        let states: Vec<RowState> = range.clone().map(|row| rows.row(row)).collect();
        let mut clicked_header = None;
        // Widths the user changed this frame.
        let mut resized: Vec<(String, f32)> = Vec::new();
        let selectable_text = rows.text_selectable();

        egui::ScrollArea::horizontal()
            .id_salt(("table-columns", salt))
            .auto_shrink(false)
            .show_viewport(ui, |ui, viewport| {
                let (area, _) = ui.allocate_exact_size(size, Sense::hover());
                let stripe = ui.visuals().faint_bg_color;
                let row_top = |i: usize| area.top() + header_height + i as f32 * ROW_HEIGHT;
                for (i, row) in range.clone().enumerate() {
                    let state = &states[i];
                    let line = Rect::from_min_size(
                        egui::pos2(area.left(), row_top(i)),
                        egui::vec2(area.width(), ROW_HEIGHT),
                    );
                    if state.selected {
                        let color = ui.visuals().selection.bg_fill;
                        ui.painter().rect_filled(line, 0.0, color);
                        out.selected = Some(i);
                    } else if let Some(fill) = state.fill {
                        ui.painter().rect_filled(line, 0.0, fill);
                    } else if row % 2 == 1 {
                        ui.painter().rect_filled(line, 0.0, stripe);
                    }
                    out.row_rects.push(line.intersect(ui.clip_rect()));
                    if let Some(label) = &state.label {
                        let id = Id::unique(("table-row", salt, row));
                        let sense = if state.clickable {
                            Sense::click()
                        } else {
                            Sense::hover()
                        };
                        let mut response = ui.interact(line, id, sense);
                        if state.clickable {
                            response = response.on_hover_cursor(egui::CursorIcon::PointingHand);
                        }
                        response.widget_info(|| {
                            if state.clickable {
                                egui::WidgetInfo::selected(
                                    egui::Role::Button,
                                    true,
                                    state.selected,
                                    label,
                                )
                            } else {
                                egui::WidgetInfo::labeled(egui::Role::Button, false, label)
                            }
                        });
                        if state.clickable && response.hovered() && !state.selected {
                            let color = ui.visuals().widgets.hovered.weak_bg_fill;
                            ui.painter()
                                .rect_filled(line, 0.0, color.gamma_multiply(0.5));
                        }
                        let response = match &state.hover {
                            Some(text) => response.on_hover_text(text),
                            None => response,
                        };
                        if state.clickable && response.clicked() {
                            out.clicked = Some(row);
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
                    let info = &rows.columns()[column];
                    out.widths.push((info.name.clone(), width));
                    let temporal = info.temporal();
                    let float = info.has_floats() && settings.float_format != FloatFormat::Auto;
                    // Numbers are aligned to the right, and so is their header.
                    let right = float
                        || temporal
                            .as_ref()
                            .is_some_and(|t| settings.time_formats.is_numeric(t))
                        || rows.numeric(column);
                    let header = Rect::from_min_size(
                        egui::pos2(left, area.top()),
                        egui::vec2(width, header_height),
                    );
                    // `Some(descending)` if sorted by this column.
                    let shown_order = order.filter(|o| o.0 == column).map(|o| o.1);
                    let label = match shown_order {
                        Some(false) => format!("sort by {} (ascending)", info.name),
                        Some(true) => format!("sort by {} (descending)", info.name),
                        None => format!("sort by {}", info.name),
                    };
                    let side = if right { Align::Max } else { Align::Min };
                    cell(ui, header, Layout::top_down(side), |ui| {
                        let name = egui::Button::new(RichText::new(&info.name).strong())
                            .frame(false)
                            .truncate();
                        let button = ui
                            .horizontal(|ui| {
                                // Leaves room for the arrow.
                                ui.set_max_width(ui.available_width() - 14.0);
                                let button = ui.add_enabled(sortable, name);
                                if let Some(descending) = shown_order {
                                    sort_arrow(ui, descending);
                                }
                                button
                            })
                            .inner;
                        button.widget_info(|| {
                            egui::WidgetInfo::labeled(egui::Role::Button, sortable, &label)
                        });
                        out.headers.push((info.name.clone(), button.rect));
                        let button = if sortable {
                            button.on_hover_text("Sort")
                        } else {
                            button
                        };
                        let button = if dtypes {
                            button
                        } else {
                            // The type is not drawn, so the hover has it.
                            button.on_hover_text(&info.dtype)
                        };
                        if button.clicked() {
                            clicked_header = Some(info.name.clone());
                        }
                        if dtypes {
                            ui.add(
                                egui::Label::new(RichText::new(&info.dtype).weak().small())
                                    .truncate(),
                            );
                        }
                    });

                    // The right edge of the header resizes the column; drawn after the
                    // cells of the header, so that it is on top and the scroll area
                    // does not take the drag.
                    let handle = Rect::from_min_size(
                        egui::pos2(left + width - HANDLE_WIDTH / 2.0, area.top()),
                        egui::vec2(HANDLE_WIDTH, header_height),
                    );
                    let id = Id::unique(("table-resize", salt, &info.name));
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
                        let fit = fit_width(ui, rows, settings, column, range.clone(), dtypes);
                        resized.push((info.name.clone(), fit));
                    } else if response.dragged() {
                        let wider =
                            (width + response.drag_delta().x).clamp(*WIDTHS.start(), *WIDTHS.end());
                        resized.push((info.name.clone(), wider));
                    }

                    let local = local_zone(ui);
                    for (i, row) in range.clone().enumerate() {
                        let cell_value = rows.cell(row, column);
                        let (text, weak) = cell_text(settings, info, cell_value, &local);
                        out.rows[i].push(text.clone());
                        let rect = Rect::from_min_size(
                            egui::pos2(left, row_top(i)),
                            egui::vec2(width, ROW_HEIGHT),
                        );
                        let layout = if right {
                            Layout::right_to_left(Align::Center)
                        } else {
                            Layout::left_to_right(Align::Center)
                        };
                        cell(ui, rect, layout, |ui| {
                            let mut text = RichText::new(text);
                            if weak || states[i].weak {
                                text = text.weak();
                            }
                            ui.add(
                                egui::Label::new(text)
                                    .truncate()
                                    .selectable(selectable_text),
                            );
                        });
                    }
                }
            });

        if let Some(error) = rows.error() {
            ui.painter().text(
                ui.max_rect().left_top() + egui::vec2(8.0, header_height + 4.0),
                egui::Align2::LEFT_TOP,
                error,
                egui::FontId::proportional(13.0),
                ui.visuals().error_fg_color,
            );
        }
        if !resized.is_empty() {
            settings.widths.extend(resized);
            ui.ctx().request_repaint();
        }
        if let Some(column) = clicked_header.filter(|_| sortable) {
            settings.cycle_sort(&column);
            out.sorted = true;
            ui.ctx().request_repaint();
        }
        out
    }
}

/// The menus above a table: columns, and floats and times if it has any.
pub(crate) fn menus(
    ui: &mut Ui,
    settings: &mut TableSettings,
    rows: &dyn Rows,
    range: Range<u64>,
    look: Look,
    types_hidden: Option<&mut bool>,
) {
    columns_menu(ui, settings, rows, range, look, types_hidden);
    let columns = rows.columns();
    if columns.iter().any(|c| c.has_floats()) {
        float_menu(ui, &mut settings.float_format);
    }
    if columns.iter().any(|c| c.temporal().is_some()) {
        times_menu(ui, &mut settings.time_formats, columns);
    }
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
fn times_menu(ui: &mut Ui, formats: &mut TimeFormats, columns: &[Column]) {
    let kinds: Vec<Temporal> = columns.iter().filter_map(|c| c.temporal()).collect();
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
                    zone_choice(ui, &mut formats.zone);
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
                let totals = matches!(
                    formats.duration,
                    DurationFormat::TotalSeconds
                        | DurationFormat::TotalMillis
                        | DurationFormat::TotalMicros
                        | DurationFormat::TotalNanos
                );
                if totals {
                    duration_decimals(ui, &mut formats.duration_decimals);
                }
            }
        });
}

/// The zone datetimes with a zone of their own are shown in.
fn zone_choice(ui: &mut Ui, zone: &mut ZoneChoice) {
    ui.label(egui::RichText::new("Time zone").weak());
    let offered = |ui: &mut Ui, name: &str, on: bool| {
        let response = ui.selectable_label(on, name);
        response.widget_info(|| {
            let name = format!("time zone {name}");
            egui::WidgetInfo::selected(egui::Role::RadioButton, true, on, &name)
        });
        response.clicked()
    };
    for (name, choice) in [
        ("As in the data", ZoneChoice::Data),
        ("Local", ZoneChoice::Local),
        ("UTC", ZoneChoice::Utc),
    ] {
        if offered(ui, name, *zone == choice) {
            *zone = choice;
        }
    }
    let other = match zone {
        ZoneChoice::Named(name) => name.clone(),
        _ => "Other…".to_owned(),
    };
    let id = ui.make_persistent_id("zone-search");
    egui::CollapsingHeader::new(other)
        .id_salt("other-zone")
        .show(ui, |ui| {
            let mut filter: String = ui.data(|d| d.get_temp(id)).unwrap_or_default();
            let field = ui.add(egui::TextEdit::singleline(&mut filter).hint_text("search"));
            field.widget_info(|| {
                egui::WidgetInfo::labeled(egui::Role::TextInput, true, "search time zones")
            });
            ui.data_mut(|d| d.insert_temp(id, filter.clone()));
            let wanted = filter.to_lowercase();
            let names: Vec<String> = plexure_core::zone_names()
                .into_iter()
                .filter(|name| name.to_lowercase().contains(&wanted))
                .collect();
            let height = ui.spacing().interact_size.y;
            egui::ScrollArea::vertical()
                .id_salt("zones")
                .max_height(160.0)
                .show_rows(ui, height, names.len(), |ui, rows| {
                    for name in &names[rows] {
                        let on = matches!(zone, ZoneChoice::Named(n) if n == name);
                        if offered(ui, name, on) {
                            *zone = ZoneChoice::Named(name.clone());
                        }
                    }
                });
        });
}

/// How many decimals the totals of durations have: as many as needed, or a
/// number of them.
fn duration_decimals(ui: &mut Ui, decimals: &mut Option<u8>) {
    ui.label(egui::RichText::new("Decimals").weak());
    let named = |response: &egui::Response, name: &str, on: bool| {
        let name = format!("duration decimals {name}");
        response.widget_info(|| {
            egui::WidgetInfo::selected(egui::Role::RadioButton, true, on, &name)
        });
    };
    ui.horizontal(|ui| {
        let auto = ui.selectable_label(decimals.is_none(), "Auto");
        named(&auto, "auto", decimals.is_none());
        if auto.clicked() {
            *decimals = None;
        }
        let fixed = ui.selectable_label(decimals.is_some(), "Fixed");
        named(&fixed, "fixed", decimals.is_some());
        if fixed.clicked() && decimals.is_none() {
            *decimals = Some(3);
        }
        if let Some(n) = decimals {
            ui.add(egui::DragValue::new(n).range(0..=FloatFormat::MAX_DIGITS));
        }
    });
}

/// A menu to hide and unhide columns, to fit them and to hide the row numbers.
fn columns_menu(
    ui: &mut Ui,
    settings: &mut TableSettings,
    rows: &dyn Rows,
    range: Range<u64>,
    look: Look,
    types_hidden: Option<&mut bool>,
) {
    let dtypes = look.dtypes;
    let columns = rows.columns();
    let hidden = columns
        .iter()
        .filter(|c| settings.hidden.contains(&c.name))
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
                let fitted: Vec<_> = settings
                    .visible(columns)
                    .into_iter()
                    .map(|i| {
                        let width = fit_width(ui, rows, settings, i, range.clone(), dtypes);
                        (columns[i].name.clone(), width)
                    })
                    .collect();
                settings.widths.extend(fitted);
            }
            if look.row_numbers {
                ui.checkbox(&mut settings.row_numbers_hidden, "Hide row numbers")
                    .widget_info(|| {
                        egui::WidgetInfo::selected(
                            egui::Role::CheckBox,
                            true,
                            settings.row_numbers_hidden,
                            "hide row numbers",
                        )
                    });
            }
            if let Some(hidden) = types_hidden {
                let mut shown = !*hidden;
                ui.checkbox(&mut shown, "Show column types")
                    .widget_info(|| {
                        egui::WidgetInfo::selected(
                            egui::Role::CheckBox,
                            true,
                            shown,
                            "show column types",
                        )
                    });
                *hidden = !shown;
            }
            ui.horizontal(|ui| {
                if ui.button("Show all").clicked() {
                    settings.hidden.clear();
                }
                if ui.button("Hide all").clicked() {
                    settings
                        .hidden
                        .extend(columns.iter().map(|c| c.name.clone()));
                }
            });
            let height = ui.spacing().interact_size.y;
            egui::ScrollArea::vertical().max_height(300.0).show_rows(
                ui,
                height,
                columns.len(),
                |ui, range| {
                    for column in &columns[range] {
                        let mut shown = !settings.hidden.contains(&column.name);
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
                                settings.hidden.remove(&column.name);
                            } else {
                                settings.hidden.insert(column.name.clone());
                            }
                        }
                    }
                },
            );
        });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_are_saved_flat_in_a_view() {
        let mut settings = TableSettings::default();
        settings.widths.insert("path".into(), 321.0);
        settings.row_numbers_hidden = true;
        settings.sort = Some(("a".into(), true));
        let json = serde_json::to_string(&settings).unwrap();
        let back: TableSettings = serde_json::from_str(&json).unwrap();
        assert_eq!(back, settings);
        assert_eq!(back.width_of("path", "String"), 321.0);
        let old: TableSettings = serde_json::from_str("{}").unwrap();
        assert_eq!(old, TableSettings::default());
    }
}
