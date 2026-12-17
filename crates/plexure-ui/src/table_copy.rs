//! "Copy" of a table tab: the whole table, as the tab shows it, put on the
//! clipboard as HTML (which Word, PowerPoint and Excel paste as a table) and as
//! tab-separated text. The rows are fetched page by page like those in view, and
//! more than [`CONFIRM_ROWS`] of them are only fetched once the user says so.

use crate::PlexureApp;
use crate::spinner::spinner;
use crate::table_widget::{self, Cell, TableSettings};
use crate::value_view::Target;
use egui::{Context, Ui};
use plexure_core::table::{Column, MAX_PAGE};
use plexure_core::{Page, PageQuery, TimeZone, UiQuery};

/// Above this many rows the user is asked first.
pub(crate) const CONFIRM_ROWS: u64 = 100;

/// For how long "Copied" is said.
const SAID_SECONDS: f64 = 2.0;

/// The table being copied. There is at most one.
#[derive(Debug)]
pub(crate) struct TableCopy {
    target: Target,
    /// Which graph it was started in.
    graph_version: u64,
    /// All columns of the table, which pages have cells of.
    columns: Vec<Column>,
    /// Those the tab shows, in order.
    visible: Vec<usize>,
    /// The formats of the tab when "Copy" was clicked.
    settings: TableSettings,
    /// How many rows there are.
    total: u64,
    /// The page asked for next, with its offset.
    query: PageQuery,
    /// The rows there are so far, as the tab writes them.
    rows: Vec<Vec<String>>,
    stage: Stage,
}

#[derive(Debug, PartialEq)]
enum Stage {
    /// There are many rows: waiting for the user.
    Confirm,
    Fetching,
    /// Handed to the backend, which says whether it worked.
    Writing { html: String, text: String },
    /// The browser refused, say, as the click was too long ago: another click
    /// may do it.
    Refused {
        html: String,
        text: String,
        why: String,
    },
    /// The rows cannot be had.
    Failed(String),
}

/// What a tab says after its table was copied, and until when.
#[derive(Debug)]
pub(crate) struct Said {
    target: Target,
    until: Option<f64>,
}

impl TableCopy {
    /// Of `total` rows with `columns`, of which the tab shows `visible`; `query`
    /// is that of the first page.
    pub(crate) fn new(
        target: Target,
        graph_version: u64,
        columns: Vec<Column>,
        settings: TableSettings,
        total: u64,
        query: PageQuery,
    ) -> Self {
        Self {
            target,
            graph_version,
            visible: settings.visible(&columns),
            columns,
            settings,
            total,
            query,
            rows: Vec::new(),
            stage: if total > CONFIRM_ROWS {
                Stage::Confirm
            } else {
                Stage::Fetching
            },
        }
    }

    /// Takes the rows of `page`, if it is the one asked for. Returns whether
    /// more is to be done: another page asked for, or all written.
    pub(crate) fn receive(&mut self, page: &Page, local: &TimeZone) -> bool {
        if self.stage != Stage::Fetching || page.query != self.query {
            return false;
        }
        let rows = match &page.rows {
            Ok(rows) => rows,
            Err(why) => {
                self.stage = Stage::Failed(why.clone());
                return false;
            }
        };
        let before = self.rows.len();
        self.rows.extend(rows.iter().map(|row| {
            let cell = |&column: &usize| {
                let cell = match row.get(column).cloned().flatten() {
                    Some(text) => Cell::Value(text),
                    None => return String::new(),
                };
                table_widget::cell_text(&self.settings, &self.columns[column], cell, local).0
            };
            self.visible.iter().map(cell).collect()
        }));
        // An empty page too: else it would be asked for again and again.
        if self.rows.len() as u64 >= self.total || self.rows.len() == before {
            let names: Vec<&str> = self
                .visible
                .iter()
                .map(|&i| self.columns[i].name.as_str())
                .collect();
            self.stage = Stage::Writing {
                html: html(&names, &self.rows),
                text: tsv(&names, &self.rows),
            };
        } else {
            self.query.offset = self.rows.len() as u64;
        }
        true
    }

    /// The backend's answer to what it was given.
    fn written(&mut self, result: Result<(), String>) -> bool {
        let Stage::Writing { html, text } = &mut self.stage else {
            return false;
        };
        match result {
            Ok(()) => true,
            Err(why) => {
                self.stage = Stage::Refused {
                    html: std::mem::take(html),
                    text: std::mem::take(text),
                    why,
                };
                false
            }
        }
    }

    /// What was asked for will not be answered.
    pub(crate) fn stop_waiting(&mut self) {
        if self.stage == Stage::Fetching {
            self.stage = Stage::Failed("the session is gone".into());
        }
    }
}

/// A cell of tab-separated text: what would start another cell or row is a
/// space.
fn plain(cell: &str) -> String {
    cell.replace(['\t', '\n', '\r'], " ")
}

fn tsv(names: &[&str], rows: &[Vec<String>]) -> String {
    let mut text = String::new();
    let header = names.iter().map(|n| plain(n)).collect::<Vec<_>>();
    for row in std::iter::once(&header).chain(rows) {
        for (i, cell) in row.iter().enumerate() {
            if i > 0 {
                text.push('\t');
            }
            text.push_str(&plain(cell));
        }
        text.push('\n');
    }
    text
}

fn escaped(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

fn html(names: &[&str], rows: &[Vec<String>]) -> String {
    let mut html = String::from("<meta charset=\"utf-8\"><table><thead><tr>");
    for name in names {
        html += &format!("<th>{}</th>", escaped(name));
    }
    html += "</tr></thead><tbody>";
    for row in rows {
        html += "<tr>";
        for cell in row {
            html += &format!("<td>{}</td>", escaped(cell));
        }
        html += "</tr>";
    }
    html += "</tbody></table>";
    html
}

/// The button of the bar of a table tab; whether it was clicked. After a copy of
/// this tab it says so for a while.
pub(crate) fn button(
    app: &mut PlexureApp,
    ui: &mut Ui,
    target: &Target,
    node: &str,
    enabled: bool,
) -> bool {
    let button = ui.add_enabled(enabled, egui::Button::new("Copy"));
    let label = format!("copy table of {node}");
    app.setting_rects.push((label.clone(), button.rect));
    button.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, enabled, &label));
    let button = button.on_hover_text(
        "Copy the whole table to the clipboard, with the columns, order and formats \
         of this tab",
    );
    if let Some(said) = &mut app.table_copied
        && said.target == *target
    {
        let now = ui.input(|i| i.time);
        let until = *said.until.get_or_insert(now + SAID_SECONDS);
        if now < until {
            ui.weak("Copied");
            let left = std::time::Duration::from_secs_f64(until - now);
            ui.ctx().request_repaint_after(left);
        } else {
            app.table_copied = None;
        }
    }
    button.clicked()
}

/// Goes on with the copy: asks for the next page, hands over what is complete,
/// and shows the window which asks the user or says what went wrong.
pub(crate) fn show(app: &mut PlexureApp, ctx: &Context) {
    let Some(mut copy) = app.table_copy.take() else {
        return;
    };
    if copy.graph_version != app.snapshot.graph_version {
        return;
    }
    let Some(backend) = &mut app.backend else {
        return;
    };
    if let Some(result) = backend.poll_copied(ctx)
        && copy.written(result)
    {
        app.table_copied = Some(Said {
            target: copy.target,
            until: None,
        });
        ctx.request_repaint();
        return;
    }
    let mut open = true;
    let mut proceed = false;
    let mut retry = false;
    if copy.stage != Stage::Fetching && !matches!(copy.stage, Stage::Writing { .. })
        || copy.total > CONFIRM_ROWS
    {
        egui::Window::new("Copy table")
            .collapsible(false)
            .resizable(false)
            .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
            .show(ctx, |ui| match &copy.stage {
                Stage::Confirm => {
                    ui.label(format!(
                        "Copy all {} rows of {} to the clipboard?",
                        copy.total, copy.target.label
                    ));
                    ui.horizontal(|ui| {
                        let button = ui.button(format!("Copy {} rows", copy.total));
                        // Where it is, for the browser tests.
                        app.setting_rects.push(("copy the rows".into(), button.rect));
                        proceed = button.clicked();
                        open = !ui.button("Cancel").clicked();
                    });
                }
                Stage::Fetching | Stage::Writing { .. } => {
                    ui.horizontal(|ui| {
                        spinner(ui);
                        ui.label(format!("{} of {} rows", copy.rows.len(), copy.total));
                    });
                    open = !ui.button("Cancel").clicked();
                }
                Stage::Refused { why, .. } => {
                    ui.label(format!("Not copied yet: {why}"));
                    ui.horizontal(|ui| {
                        retry = ui.button("Copy now").clicked();
                        open = !ui.button("Cancel").clicked();
                    });
                }
                Stage::Failed(why) => {
                    ui.colored_label(ui.visuals().error_fg_color, why);
                    open = !ui.button("Close").clicked();
                }
            });
    }
    if !open {
        return;
    }
    if proceed {
        copy.stage = Stage::Fetching;
        app.fetch_copy(ctx, &copy);
    }
    if retry && let Stage::Refused { html, text, .. } = &mut copy.stage {
        let (html, text) = (std::mem::take(html), std::mem::take(text));
        app.write_copy(ctx, &html, &text);
        copy.stage = Stage::Writing { html, text };
    }
    app.table_copy = Some(copy);
}

impl PlexureApp {
    /// Starts copying a table, giving up the one being copied.
    pub(crate) fn start_copy(&mut self, ctx: &Context, copy: TableCopy) {
        self.table_copied = None;
        if copy.stage == Stage::Fetching {
            self.fetch_copy(ctx, &copy);
        }
        self.table_copy = Some(copy);
    }

    fn fetch_copy(&mut self, ctx: &Context, copy: &TableCopy) {
        if let Some(backend) = &mut self.backend {
            backend.ask(ctx, UiQuery::Page(copy.query.clone()));
        }
    }

    fn write_copy(&mut self, ctx: &Context, html: &str, text: &str) {
        if let Some(backend) = &mut self.backend {
            backend.copy_table(ctx, html.to_owned(), text.to_owned());
        }
    }

    /// Takes a page which the copy may wait for, and goes on.
    pub(crate) fn copy_receive(&mut self, ctx: &Context, page: &Page) {
        let Some(mut copy) = self.table_copy.take() else {
            return;
        };
        if copy.receive(page, &self.zone) {
            match &copy.stage {
                Stage::Writing { html, text } => self.write_copy(ctx, html, text),
                _ => self.fetch_copy(ctx, &copy),
            }
            ctx.request_repaint();
        }
        self.table_copy = Some(copy);
    }
}

/// The first page of a copy of the table `run` returned.
pub(crate) fn first_query(
    run: u64,
    path: &plexure_core::tree::Path,
    sort: Option<plexure_core::Sort>,
) -> PageQuery {
    PageQuery {
        stored: None,
        run,
        path: path.clone(),
        sort,
        mark: None,
        offset: 0,
        limit: MAX_PAGE,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cells_are_escaped_and_stay_in_their_places() {
        let names = ["a<b", "n"];
        let rows = vec![vec!["x\ty\n&".to_owned(), String::new()]];
        assert_eq!(tsv(&names, &rows), "a<b\tn\nx y &\t\n");
        assert_eq!(
            html(&names, &rows),
            "<meta charset=\"utf-8\"><table><thead><tr><th>a&lt;b</th><th>n</th></tr></thead>\
             <tbody><tr><td>x\ty\n&amp;</td><td></td></tr></tbody></table>"
        );
    }
}
