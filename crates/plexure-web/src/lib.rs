//! WebAssembly entry point: runs the plexure UI inside a `<canvas>`.

#[cfg(target_arch = "wasm32")]
mod web {
    use plexure_ui::PlexureApp;
    use wasm_bindgen::prelude::*;

    /// Starts the app on the canvas element with the given id.
    #[wasm_bindgen]
    pub async fn start(canvas_id: String) -> Result<(), JsValue> {
        let canvas = web_sys::window()
            .and_then(|w| w.document())
            .and_then(|d| d.get_element_by_id(&canvas_id))
            .ok_or_else(|| JsValue::from_str(&format!("no element with id `{canvas_id}`")))?
            .dyn_into::<web_sys::HtmlCanvasElement>()?;

        eframe::WebRunner::new()
            .start(
                canvas,
                eframe::WebOptions::default(),
                Box::new(|_cc| Ok(Box::new(PlexureApp::default()))),
            )
            .await
    }
}
