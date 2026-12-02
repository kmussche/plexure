//! The egui half of the plugin: it paints what Dear ImGui draws.

mod drawing;
#[cfg(test)]
mod tests;

use crate::NAME;
use drawing::Drawing;
use plexure_ui::{FrameDrawing, PluginTab, UiPlugin};

/// The plugin to give to the app (see `plexure-ext`).
pub fn ui_plugin() -> Box<dyn UiPlugin> {
    Box::new(Imgui)
}

struct Imgui;

impl UiPlugin for Imgui {
    fn name(&self) -> &'static str {
        NAME
    }

    // Its views are the interactive plots of the app, drawn with `drawing`.
    fn tabs(&self) -> Vec<PluginTab> {
        Vec::new()
    }

    fn is_open(&self, _key: &str) -> bool {
        false
    }

    fn set_open(&mut self, _key: &str, _open: bool) {}

    fn title(&self, key: &str) -> String {
        key.to_owned()
    }

    fn show_tab(&mut self, _host: &mut plexure_ui::Host, _ui: &mut egui::Ui, _key: &str) {}

    fn drawing(&self) -> Option<Box<dyn FrameDrawing>> {
        Some(Box::new(Drawing::default()))
    }
}
