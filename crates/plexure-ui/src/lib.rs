//! The plexure user interface, shared by the native and web apps.
//!
//! The UI is a plain [`egui`] widget tree ([`PlexureApp::show`]) so it can be
//! tested headlessly with `egui_kittest`, and is wrapped in an
//! [`eframe::App`] for actually running it.

/// Window / page title.
pub const APP_TITLE: &str = "plexure";

/// Application state of the plexure UI.
#[derive(Debug, Default)]
pub struct PlexureApp {
    clicks: u32,
}

impl PlexureApp {
    /// Draws the whole UI into `ui`.
    pub fn show(&mut self, ui: &mut egui::Ui) {
        ui.vertical_centered(|ui| {
            ui.add_space(24.0);
            ui.heading("Hello, plexure!");
            ui.label(format!("plexure v{}", plexure_core::version()));
            ui.add_space(12.0);
            if ui.button("Click me").clicked() {
                self.clicks += 1;
            }
            ui.label(format!("Clicked {} times", self.clicks));
        });
    }

    /// Number of times the button was clicked.
    pub fn clicks(&self) -> u32 {
        self.clicks
    }
}

impl eframe::App for PlexureApp {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        egui::CentralPanel::default().show(ui, |ui| self.show(ui));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui_kittest::Harness;
    use egui_kittest::kittest::Queryable;

    fn harness() -> Harness<'static, PlexureApp> {
        Harness::new_ui_state(|ui, app: &mut PlexureApp| app.show(ui), PlexureApp::default())
    }

    #[test]
    fn shows_greeting() {
        let harness = harness();
        harness.get_by_label("Hello, plexure!");
        harness.get_by_label("Clicked 0 times");
    }

    #[test]
    fn button_counts_clicks() {
        let mut harness = harness();
        harness.get_by_label("Click me").click();
        harness.run();
        harness.get_by_label("Click me").click();
        harness.run();
        harness.get_by_label("Clicked 2 times");
        assert_eq!(harness.state().clicks(), 2);
    }
}
