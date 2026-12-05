//! Searching what a popup offers, as the file browser searches its files.

use egui::text::{LayoutJob, TextFormat};
use egui::{Color32, Ui};
use plexure_core::{ParamKey, fuzzy};

/// What was typed into the search field of the popup of a parameter.
#[derive(Debug)]
pub(crate) struct ListSearch {
    key: ParamKey,
    text: String,
    /// The last frame it was drawn in: a popup opened again starts anew.
    frame: u64,
}

/// The search field at the top of the popup of `key`, which has the focus when
/// the popup opens. Returns what is typed, and whether Enter was pressed.
pub(crate) fn field(
    search: &mut Option<ListSearch>,
    ui: &mut Ui,
    key: ParamKey,
    label: &str,
) -> (String, bool) {
    let frame = ui.ctx().cumulative_frame_nr();
    let opened = !search
        .as_ref()
        .is_some_and(|s| s.key == key && s.frame + 1 >= frame);
    if opened {
        *search = None;
    }
    let search = search.get_or_insert_with(|| ListSearch {
        key,
        text: String::new(),
        frame,
    });
    search.frame = frame;
    let edit = egui::TextEdit::singleline(&mut search.text)
        .id(egui::Id::unique(("list search", key)))
        .hint_text("Search")
        .desired_width(f32::INFINITY);
    let response = ui.add(edit);
    response.widget_info(|| {
        egui::WidgetInfo::labeled(egui::Role::TextInput, true, format!("search {label}"))
    });
    if opened {
        response.request_focus();
    }
    let submitted = response.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
    (search.text.clone(), submitted)
}

/// Of `items` those matching `filter`, the best first, by their positions, with
/// the characters which matched; all in their order without a filter.
pub(crate) fn matching(filter: &str, items: &[String]) -> Vec<(usize, Vec<u32>)> {
    if filter.trim().is_empty() {
        return (0..items.len()).map(|i| (i, Vec::new())).collect();
    }
    fuzzy::rank(filter.trim(), items.iter().map(String::as_str))
        .into_iter()
        .filter_map(|found| {
            let at = items.iter().position(|item| item == found.path)?;
            Some((at, found.chars))
        })
        .collect()
}

/// `text` with the characters at `matched` marked.
pub(crate) fn marked(ui: &Ui, text: &str, matched: &[u32]) -> LayoutJob {
    let font = egui::TextStyle::Button.resolve(ui.style());
    let mut job = LayoutJob::default();
    for (i, c) in (0_u32..).zip(text.chars()) {
        let color = match matched.binary_search(&i) {
            Ok(_) => ui.visuals().warn_fg_color,
            Err(_) => Color32::PLACEHOLDER,
        };
        let format = TextFormat::simple(font.clone(), color);
        job.append(c.encode_utf8(&mut [0; 4]), 0.0, format);
    }
    job
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn matches_are_told_by_their_positions() {
        let items = ["model.py".to_owned(), "mode".to_owned(), "other".to_owned()];
        let positions = |filter| -> Vec<usize> {
            matching(filter, &items)
                .into_iter()
                .map(|(i, _)| i)
                .collect()
        };
        assert_eq!(positions(" "), [0, 1, 2]);
        assert_eq!(positions("mod"), [1, 0]);
        assert_eq!(positions("mdl"), [0]);
        assert!(positions("x").is_empty());
    }
}
