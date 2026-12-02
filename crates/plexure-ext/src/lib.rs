//! The plugins built into plexure, and the only place which lists them (see
//! `docs/plugins.md`). Whoever starts the program calls [`register`]; frontends
//! with a UI also take [`ui_plugins`] (feature `ui`).

use plexure_core::Plugin;

/// The plugins which are built in.
pub fn plugins() -> Vec<&'static dyn Plugin> {
    vec![
        #[cfg(feature = "gstreamer")]
        &plexure_gstreamer::GSTREAMER,
        #[cfg(feature = "imgui")]
        &plexure_imgui::IMGUI_PLUGIN,
    ]
}

/// Makes the plugins known to the core; call it before anything reads a graph.
/// Calling it again does nothing.
pub fn register() {
    plexure_core::plugin::register(&plugins());
}

/// The egui halves of the plugins, for [`plexure_ui::PlexureApp::with_plugins`].
#[cfg(feature = "ui")]
pub fn ui_plugins() -> Vec<Box<dyn plexure_ui::UiPlugin>> {
    vec![
        #[cfg(feature = "gstreamer")]
        plexure_gstreamer::ui::ui_plugin(),
        #[cfg(feature = "imgui")]
        plexure_imgui::ui::ui_plugin(),
    ]
}
