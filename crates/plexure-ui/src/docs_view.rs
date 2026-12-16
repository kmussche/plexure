//! The documentation tab: [`GUIDE`], rendered by `egui_commonmark`, with its
//! contents at the side and a search which marks the matches in the text.

use std::sync::LazyLock;

use egui::text::{CCursor, CCursorRange};
use egui::{Id, Key, Modifiers, RichText, ScrollArea, TextEdit, Ui};
use egui_commonmark::{CommonMarkCache, CommonMarkViewer};

/// The user documentation, which the Python package also ships as a file.
pub const GUIDE: &str = include_str!("../../../python/plexure/guide.md");

static DOCUMENT: LazyLock<Document> = LazyLock::new(|| Document::new(GUIDE));

/// A heading below the title, and where its section starts.
struct Section {
    level: usize,
    title: String,
    start: usize,
}

struct Document {
    /// The guide with an id for every section, `s0`, `s1`, ..., to scroll to.
    source: String,
    sections: Vec<Section>,
}

impl Document {
    fn new(guide: &str) -> Self {
        let mut source = String::new();
        let mut sections = Vec::new();
        let mut fenced = false;
        for line in guide.lines() {
            fenced ^= line.starts_with("```");
            let text = line.trim_start_matches('#');
            let level = line.len() - text.len();
            if !fenced && level > 1 && text.starts_with(' ') {
                sections.push(Section {
                    level,
                    title: plain(text),
                    start: source.len(),
                });
                source += &format!("{line} {{#s{}}}\n", sections.len() - 1);
            } else {
                source += line;
                source.push('\n');
            }
        }
        Self { source, sections }
    }

    /// The section a place of the source is in; `None` before the first one.
    fn section_at(&self, offset: usize) -> Option<usize> {
        self.sections
            .partition_point(|s| s.start <= offset)
            .checked_sub(1)
    }

    /// The line around a place of the source, without its markup, starting
    /// late enough to show that place.
    fn line_at(&self, offset: usize) -> String {
        const BEFORE: usize = 24;
        let start = self.source[..offset].rfind('\n').map_or(0, |i| i + 1);
        let end = self.source[offset..]
            .find('\n')
            .map_or(self.source.len(), |i| offset + i);
        let line = &self.source[start..end];
        let line = line.split(" {#").next().unwrap_or(line);
        let before = &self.source[start..offset];
        let cut = before
            .char_indices()
            .rev()
            .nth(BEFORE)
            .and_then(|(i, _)| before[..i].rfind(' '));
        match cut {
            Some(cut) if cut < line.len() => format!("…{}", plain(&line[cut..])),
            _ => plain(line.trim_start_matches(['#', '-', ' '])),
        }
    }
}

/// Markdown of a line as text.
fn plain(line: &str) -> String {
    line.replace('`', "")
        .replace("**", "")
        .replace("\\_", "_")
        .trim()
        .to_owned()
}

#[derive(Default)]
pub(crate) struct DocsView {
    /// Also for the other Markdown of the app.
    pub(crate) cache: CommonMarkCache,
    query: String,
    /// The section last chosen in the contents.
    chosen: Option<usize>,
    /// Whether it was drawn in this frame: it then takes Ctrl+F.
    pub(crate) shown: bool,
}

/// The id of the viewer of the text.
fn text_id() -> Id {
    Id::unique("docs-text")
}

fn search_id() -> Id {
    Id::unique("docs-search")
}

pub(crate) fn show(ui: &mut Ui, view: &mut DocsView) {
    view.shown = true;
    if ui.input_mut(|i| i.consume_key(Modifiers::COMMAND, Key::F)) {
        focus_search(ui, &view.query);
    }
    egui::Panel::left("docs-contents")
        .resizable(true)
        .default_size(260.0)
        .size_range(150.0..=500.0)
        .show(ui, |ui| side(ui, view));
    egui::CentralPanel::default().show(ui, |ui| {
        ScrollArea::vertical()
            .id_salt("docs-scroll")
            .auto_shrink(false)
            .show(ui, |ui| {
                CommonMarkViewer::new()
                    .enable_scroll_to_heading(true)
                    .show_with_id(text_id(), ui, &mut view.cache, &DOCUMENT.source);
            });
    });
}

/// Focuses the search field with all of it selected, as a browser does.
fn focus_search(ui: &Ui, query: &str) {
    let id = search_id();
    ui.memory_mut(|m| m.request_focus(id));
    let mut state = TextEdit::load_state(ui.ctx(), id).unwrap_or_default();
    let all = CCursorRange::two(CCursor::new(0), CCursor::new(query.chars().count()));
    state.cursor.set_char_range(Some(all));
    state.store(ui.ctx(), id);
}

/// The search field, and below it the contents, or what was found.
fn side(ui: &mut Ui, view: &mut DocsView) {
    let id = search_id();
    // Taken before the field sees them, which would give up the focus.
    let mut step = 0;
    if ui.memory(|m| m.has_focus(id)) {
        ui.input_mut(|i| {
            if i.consume_key(Modifiers::SHIFT, Key::Enter) {
                step = -1;
            } else if i.consume_key(Modifiers::NONE, Key::Enter) {
                step = 1;
            }
        });
    }
    let field = TextEdit::singleline(&mut view.query)
        .id(id)
        .hint_text("Search (Ctrl+F)")
        .desired_width(f32::INFINITY);
    let response = ui.add(field);
    ui.ctx()
        .accesskit_node_builder(id, |node| node.set_label("Search the documentation"));
    // egui takes the focus away on Escape, before the field is drawn.
    let cleared = !view.query.is_empty()
        && response.lost_focus()
        && ui.input(|i| i.key_pressed(Key::Escape));
    if cleared {
        view.query.clear();
        response.request_focus();
    }
    if cleared || response.changed() {
        view.cache
            .search_query_mut(&text_id())
            .clone_from(&view.query);
        view.cache
            .update_search_matches(&text_id(), &DOCUMENT.source);
    } else if step != 0 {
        view.cache.go_to_match(&text_id(), step);
    }
    ScrollArea::vertical()
        .id_salt("docs-contents-scroll")
        .auto_shrink(false)
        .show(ui, |ui| {
            if view.query.is_empty() {
                contents(ui, view);
            } else {
                results(ui, view);
            }
        });
}

fn contents(ui: &mut Ui, view: &mut DocsView) {
    for (index, section) in DOCUMENT.sections.iter().enumerate() {
        ui.horizontal(|ui| {
            ui.add_space((section.level - 2) as f32 * ui.spacing().indent * 0.7);
            let mut title = RichText::new(&section.title);
            if section.level == 2 {
                title = title.strong();
            }
            let entry = egui::Button::selectable(view.chosen == Some(index), title).truncate();
            if ui.add(entry).clicked() {
                view.chosen = Some(index);
                view.cache
                    .scroll_to_heading(&text_id(), Some(format!("s{index}")));
            }
        });
    }
}

/// The sections with matches, each with the line of its first one.
fn results(ui: &mut Ui, view: &mut DocsView) {
    let ranges = view.cache.search_ranges(&text_id());
    let Some(active) = view.cache.active_match(&text_id()) else {
        ui.weak("No matches");
        return;
    };
    ui.weak(format!("{} of {} matches", active + 1, ranges.len()));
    let current = ranges
        .get(active)
        .map(|r| DOCUMENT.section_at(r.start))
        .unwrap_or_default();
    let mut found: Vec<(Option<usize>, usize, usize)> = Vec::new();
    for (number, range) in ranges.iter().enumerate() {
        let section = DOCUMENT.section_at(range.start);
        if found.last().is_none_or(|(last, ..)| *last != section) {
            found.push((section, number, range.start));
        }
    }
    let mut go = None;
    for (section, number, offset) in found {
        let title = section.map_or("Plexure reference", |s| &DOCUMENT.sections[s].title);
        let entry =
            egui::Button::selectable(section == current, RichText::new(title).strong()).truncate();
        let mut clicked = ui.add(entry).clicked();
        let line = RichText::new(DOCUMENT.line_at(offset)).weak().small();
        let line = egui::Label::new(line)
            .truncate()
            .selectable(false)
            .sense(egui::Sense::click());
        clicked |= ui.add(line).clicked();
        if clicked {
            go = Some(number);
        }
    }
    if let Some(number) = go {
        let delta = number.cast_signed() - active.cast_signed();
        view.cache.go_to_match(&text_id(), delta);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_guide_covers_every_decorator() {
        for decorator in ["### @node()", "### @bind(", "### @image("] {
            assert!(GUIDE.contains(decorator), "{decorator}");
        }
    }

    #[test]
    fn the_guide_goes_from_the_idea_to_the_advanced() {
        let chapters: Vec<_> = DOCUMENT
            .sections
            .iter()
            .filter(|s| s.level == 2)
            .map(|s| s.title.as_str())
            .collect();
        assert_eq!(
            chapters,
            [
                "Idea",
                "Running",
                "Nodes and parameters",
                "Data types and views",
                "Keeping results and jobs",
                "Advanced",
                "Command line",
            ]
        );
    }

    #[test]
    fn sections_leave_code_alone_and_places_are_told() {
        let document = Document::new("# T\n\n```sh\n## no\n```\n## `a` b\n\nsome **text** here\n");
        assert_eq!(document.sections.len(), 1);
        assert_eq!(document.sections[0].title, "a b");
        assert!(document.source.contains("## `a` b {#s0}\n"));
        assert!(document.source.contains("\n## no\n"));
        let at = document.source.find("text").unwrap();
        assert_eq!(document.section_at(at), Some(0));
        assert_eq!(document.section_at(0), None);
        assert_eq!(document.line_at(at), "some text here");
        let at = document.source.find("`a`").unwrap() + 1;
        assert_eq!(document.line_at(at), "a b");
    }
}
