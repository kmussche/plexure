//! WebAssembly entry point: runs the plexure UI inside a `<canvas>`.

#[cfg(target_arch = "wasm32")]
mod web {
    use plexure_core::{Graph, LoadState};
    use plexure_ui::{Loader, PlexureApp};
    use std::cell::{Cell, RefCell};
    use std::rc::Rc;
    use wasm_bindgen::prelude::*;
    use wasm_bindgen_futures::JsFuture;
    use web_sys::{HtmlCanvasElement, RequestInit, Response};

    /// POSTs to the plexure server and parses the [`LoadState`] it answers with.
    async fn post_state(path: &str) -> Result<LoadState, String> {
        let describe = |e: JsValue| format!("cannot reach the plexure server: {e:?}");
        let init = RequestInit::new();
        init.set_method("POST");
        let window = web_sys::window().ok_or("no window")?;
        let response = JsFuture::from(window.fetch_with_str_and_init(path, &init))
            .await
            .map_err(describe)?
            .dyn_into::<Response>()
            .map_err(describe)?;
        if !response.ok() {
            return Err(format!(
                "the plexure server answered `{path}` with {} {}",
                response.status(),
                response.status_text()
            ));
        }
        let text = JsFuture::from(response.text().map_err(describe)?)
            .await
            .map_err(describe)?;
        LoadState::from_json(&text.as_string().unwrap_or_default()).map_err(|e| e.to_string())
    }

    /// Reloads through the plexure server, which loads (and watches) the graph file.
    #[derive(Default)]
    struct ServerLoader {
        busy: Rc<Cell<bool>>,
        /// Version of the latest state that was handed to the app.
        version: Rc<Cell<u64>>,
        done: Rc<RefCell<Option<Result<Graph, String>>>>,
    }

    impl ServerLoader {
        fn request(&self, path: &'static str, ctx: &eframe::egui::Context) {
            if self.busy.replace(true) {
                return;
            }
            let (busy, version, done, ctx) = (
                self.busy.clone(),
                self.version.clone(),
                self.done.clone(),
                ctx.clone(),
            );
            wasm_bindgen_futures::spawn_local(async move {
                let outcome = post_state(path).await;
                busy.set(false);
                match outcome {
                    // Nothing new, e.g. a check that found no changes.
                    Ok(state) if state.version == version.get() => {}
                    Ok(state) => {
                        version.set(state.version);
                        *done.borrow_mut() = Some(match state.error {
                            Some(error) => Err(error),
                            None => Ok(state.graph),
                        });
                    }
                    Err(error) => *done.borrow_mut() = Some(Err(error)),
                }
                ctx.request_repaint();
            });
        }
    }

    impl Loader for ServerLoader {
        fn reload(&mut self, ctx: &eframe::egui::Context) {
            self.request("/reload", ctx);
        }
        fn reload_if_changed(&mut self, ctx: &eframe::egui::Context) {
            self.request("/check", ctx);
        }
        fn poll(&mut self) -> Option<Result<Graph, String>> {
            self.done.borrow_mut().take()
        }
    }

    /// Wraps the app to mirror what it shows into `data-*` attributes of the canvas,
    /// which a canvas does not expose otherwise (used by the browser tests):
    /// `data-nodes`, `data-error`, `data-watch`, and the center of the toolbar
    /// widgets as `data-reload-pos` / `data-watch-pos` (CSS pixels, `x,y`) with
    /// `data-reload-enabled`.
    struct WebApp {
        app: PlexureApp,
        canvas: HtmlCanvasElement,
    }

    impl WebApp {
        fn mirror(&self) {
            let app = &self.app;
            let bar = app.toolbar_rects();
            let set = |name: &str, value: Option<String>| {
                let _ = match value {
                    Some(v) => self.canvas.set_attribute(name, &v),
                    None => self.canvas.remove_attribute(name),
                };
            };
            let pos = |r: eframe::egui::Rect| format!("{},{}", r.center().x, r.center().y);
            set("data-nodes", Some(app.graph().nodes.len().to_string()));
            set("data-error", app.error().map(str::to_owned));
            set("data-watch", Some(app.watching().to_string()));
            set("data-reload-pos", Some(pos(bar.reload)));
            set("data-watch-pos", Some(pos(bar.watch)));
            set("data-reload-enabled", Some((!app.watching()).to_string()));
        }
    }

    impl eframe::App for WebApp {
        fn ui(&mut self, ui: &mut eframe::egui::Ui, frame: &mut eframe::Frame) {
            self.app.ui(ui, frame);
            self.mirror();
        }
    }

    /// Starts the app on the canvas element with the given id, showing the graph
    /// state (JSON of a `LoadState`, as served at `/state.json`; no state shows an
    /// empty graph).
    #[wasm_bindgen]
    pub async fn start(canvas_id: String, state_json: Option<String>) -> Result<(), JsValue> {
        let canvas = web_sys::window()
            .and_then(|w| w.document())
            .and_then(|d| d.get_element_by_id(&canvas_id))
            .ok_or_else(|| JsValue::from_str(&format!("no element with id `{canvas_id}`")))?
            .dyn_into::<HtmlCanvasElement>()?;

        let app = match state_json {
            Some(json) => match LoadState::from_json(&json) {
                Ok(state) => {
                    let loader = ServerLoader::default();
                    loader.version.set(state.version);
                    PlexureApp::from_state(state).with_loader(loader)
                }
                Err(e) => PlexureApp::from_json(&format!("invalid state: {e}")),
            },
            None => PlexureApp::default(),
        };

        eframe::WebRunner::new()
            .start(
                canvas.clone(),
                eframe::WebOptions::default(),
                Box::new(|_cc| Ok(Box::new(WebApp { app, canvas }))),
            )
            .await
    }
}
