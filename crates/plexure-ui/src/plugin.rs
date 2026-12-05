//! The egui half of plugins (see `docs/plugins.md`). A plugin is an object owned
//! by [`PlexureApp`], with the state of its views; the app asks it to draw its
//! tabs, panels and what the list of outputs shows of its results, and lends it
//! a [`Host`] for what it needs of the app.
//!
//! The app knows no plugin by name: tabs are [`Tab::Plugin`] (a document, named
//! by a key of the plugin's choosing) and [`Tab::Panel`].

use crate::dock::Tab;
use crate::image_view::ShownImage;
use crate::value_view::{self, NotThere};
use crate::{PlexureApp, Request};
use egui::{Context, Ui};
use plexure_core::UiQuery;
use plexure_core::protocol::Output;
use plexure_core::{NodeId, PluginAllData, PluginAllQuery, PluginData, PluginQuery, Snapshot};
use serde_json::Value as Json;

/// A tab of a plugin which is open: a document, like a table.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PluginTab {
    /// Names it among the tabs of the plugin; kept with the file.
    pub key: String,
    /// The node whose result it shows, which lazy nodes are computed for.
    pub node: Option<String>,
}

/// A panel of a plugin, listed in the "View" menu and kept with the other
/// panels (those of logging and runs), like the list of all pipelines.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PluginPanel {
    pub id: &'static str,
    /// As the "View" menu and the tab say it.
    pub title: &'static str,
    pub icon: &'static str,
}

/// What a plugin draws in the frames of a view instead of a picture (an
/// interactive plot whose `ImageInfo::source` is the plugin).
pub trait FrameDrawing {
    /// A frame came, with what the plugin drew (`Frame::drawn`) and the bytes
    /// which came along.
    fn receive(&mut self, content: Json, data: Vec<u8>);
    /// What is held of what was drawn: told with the next request
    /// (`InteractQuery::held`).
    fn held(&self) -> Json;
    /// Nothing was received to paint.
    fn is_empty(&self) -> bool;
    /// Makes what was received what is painted.
    fn update(&mut self, ctx: &Context);
    /// Paints it, its top left at that of `area`.
    fn paint(&self, painter: &egui::Painter, area: egui::Rect);
}

/// What the app asks of a plugin; see `docs/plugins.md`.
pub trait UiPlugin {
    /// The name of the plugin, as its worker half and the graph have it.
    fn name(&self) -> &'static str;

    /// The open document tabs.
    fn tabs(&self) -> Vec<PluginTab>;
    fn is_open(&self, key: &str) -> bool;
    /// Opens or closes a tab, creating its state when it is opened.
    fn set_open(&mut self, key: &str, open: bool);
    /// The title of a tab, with its icon.
    fn title(&self, key: &str) -> String;
    fn show_tab(&mut self, host: &mut Host, ui: &mut Ui, key: &str);

    fn panels(&self) -> &'static [PluginPanel] {
        &[]
    }
    fn show_panel(&mut self, _host: &mut Host, _ui: &mut Ui, _panel: &str) {}

    /// What the list of outputs shows under the row of a node whose result has
    /// something of this plugin (`entry` is in `Output::plugin`).
    fn output(&mut self, _host: &mut Host, _ui: &mut Ui, _node: &str, _run: u64, _entry: &Json) {}
    /// The button of a node's row which opens its tab: with the entry of its
    /// result, or without if the node is lazy and there is no result yet.
    fn button(&mut self, _host: &mut Host, _ui: &mut Ui, _node: &str, _entry: Option<&Json>) {}
    /// Why its result cannot be shown, to be listed with other warnings.
    fn warning(&self, _entry: &Json) -> Option<String> {
        None
    }

    /// An answer to a [`PluginQuery`] arrived: for the view which asked.
    fn receive(&mut self, _data: &PluginData) {}
    fn receive_all(&mut self, _data: &PluginAllData) {}

    /// The tabs have just been matched with what is open: unload what is not.
    fn sync(&mut self) {}
    /// The session cannot be reached: what was asked will not be answered.
    fn stop_waiting(&mut self) {}
    /// The session can be reached again, perhaps another one: ask anew.
    fn unload(&mut self) {}
    /// Another file is shown.
    fn clear(&mut self) {}
    /// The pictures of images shown have to be sent again.
    fn forget_shown(&mut self) {}
    /// What the tabs in view showed last frame, for tests.
    fn shown_images(&self) -> Vec<ShownImage> {
        Vec::new()
    }

    /// What draws the frames of a view whose `ImageInfo::source` is this plugin.
    fn drawing(&self) -> Option<Box<dyn FrameDrawing>> {
        None
    }

    /// What is kept for the file: entries by key, of open tabs.
    fn save(&self) -> Vec<(String, Json)> {
        Vec::new()
    }
    fn restore(&mut self, _entries: Vec<(String, Json)>) {}
}

/// What a plugin may use of the app, while it draws.
pub struct Host<'a> {
    app: &'a mut PlexureApp,
}

impl<'a> Host<'a> {
    pub(crate) fn new(app: &'a mut PlexureApp) -> Self {
        Self { app }
    }

    pub fn snapshot(&self) -> &Snapshot {
        &self.app.snapshot
    }

    /// Whether something can be asked of the run, or done with it.
    pub fn reaches(&self, run: u64) -> bool {
        self.app.reaches(run)
    }

    /// Whether there is a session at all.
    pub fn connected(&self) -> bool {
        self.app.backend.is_some()
    }

    /// Whether the session was lost.
    pub fn offline(&self) -> bool {
        self.app.offline
    }

    /// The run and output of a node which is done.
    pub fn done(&self, node: &str) -> Option<(u64, &Output)> {
        value_view::done(self.app, node)
    }

    /// Why a node has no result.
    pub fn not_done(&self, node: NodeId) -> NotThere {
        value_view::not_done(self.app, node)
    }

    /// Asks the worker of the file shown; the answer comes to
    /// [`UiPlugin::receive`].
    pub fn request(&mut self, ctx: &Context, query: PluginQuery) {
        if let Some(backend) = &mut self.app.backend {
            backend.ask(ctx, UiQuery::Plugin(query));
        }
    }

    /// Asks the workers of all files; the answer comes to
    /// [`UiPlugin::receive_all`].
    pub fn request_all(&mut self, ctx: &Context, query: PluginAllQuery) {
        if let Some(backend) = &mut self.app.backend {
            backend.ask(ctx, UiQuery::PluginAll(query));
        }
    }

    /// Opens a document tab of the plugin, or closes it if it is in view, like
    /// a button of the list of outputs does.
    pub fn toggle_tab(&mut self, plugin: &str, key: &str) {
        self.app.requests.push(Request {
            tab: Tab::Plugin {
                plugin: plugin.to_owned(),
                key: key.to_owned(),
            },
            figure: false,
        });
    }

    /// Whether the user chose not to have tooltips with pixel values.
    pub fn hide_pixel_tooltip(&mut self) -> &mut bool {
        &mut self.app.hide_pixel_tooltip
    }

    /// A button of a row of the outputs, an icon pressed while what it shows is
    /// open; whether it was clicked. `what` and `label` name it for tests and
    /// screen readers (`show pipeline of video`).
    pub fn show_button(
        &mut self,
        ui: &mut Ui,
        open: bool,
        icon: &str,
        what: &str,
        label: &str,
    ) -> bool {
        crate::live_view::show_icon_button(ui, &mut self.app.value_buttons, open, icon, what, label)
    }
}

impl PlexureApp {
    /// Lends a plugin and the app to `f`: the plugin is taken out of the app
    /// meanwhile.
    pub(crate) fn with_plugin<R>(
        &mut self,
        name: &str,
        f: impl FnOnce(&mut Host, &mut dyn UiPlugin) -> R,
    ) -> Option<R> {
        let at = self.plugins.iter().position(|p| p.name() == name)?;
        let mut taken = std::mem::take(&mut self.plugins);
        let result = f(&mut Host::new(self), &mut *taken[at]);
        self.plugins = taken;
        Some(result)
    }

    /// The plugin of this name.
    pub fn plugin(&self, name: &str) -> Option<&(dyn UiPlugin + '_)> {
        self.plugins.iter().find(|p| p.name() == name).map(|p| &**p)
    }

    /// The plugin of this name, to change.
    pub fn plugin_mut(&mut self, name: &str) -> Option<&mut (dyn UiPlugin + 'static)> {
        self.plugins
            .iter_mut()
            .find(|p| p.name() == name)
            .map(|p| &mut **p)
    }

    /// Shows a panel of a plugin where panels are by default, as the "View"
    /// menu does.
    pub fn show_panel(&mut self, plugin: &str, id: &str) {
        self.docking.add_panel(Tab::Panel {
            plugin: plugin.to_owned(),
            id: id.to_owned(),
        });
    }

    /// The panels of the plugins, as tabs with their names.
    pub(crate) fn plugin_panels(&self) -> Vec<(Tab, &'static str)> {
        self.plugins
            .iter()
            .flat_map(|plugin| {
                plugin.panels().iter().map(move |panel| {
                    let tab = Tab::Panel {
                        plugin: plugin.name().to_owned(),
                        id: panel.id.to_owned(),
                    };
                    (tab, panel.title)
                })
            })
            .collect()
    }
}
