//! The documentation tab: [`GUIDE`], rendered by `egui_commonmark`.

use egui::Ui;
use egui_commonmark::{CommonMarkCache, CommonMarkViewer};

/// The user documentation, which the Python package also ships as a file.
pub const GUIDE: &str = include_str!("../../../python/plexure/guide.md");

pub(crate) fn show(ui: &mut Ui, cache: &mut CommonMarkCache) {
    CommonMarkViewer::new().show(ui, cache, GUIDE);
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
}
