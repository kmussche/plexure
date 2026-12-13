//! How much memory is used, shown in the toolbar: the answer to `GET /stats`.

use serde::{Deserialize, Serialize};

/// Memory in use, in bytes. `None` where there is no telling.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Stats {
    /// RAM of the Plexure process: the native app, or the web server.
    pub app: Option<u64>,
    /// RAM of all Python workers.
    pub python: Option<u64>,
    /// GPU memory of all Python workers.
    pub vram: Option<u64>,
    /// Memory of the browser page, filled in by the web UI itself.
    #[serde(default)]
    pub browser: Option<BrowserMemory>,
    /// WebAssembly memory of the Pyodide worker of the page and of its spare,
    /// filled in by the web UI too. A measurement of the whole page has them.
    #[serde(default)]
    pub pyodide: Option<u64>,
    #[serde(default)]
    pub pyodide_spare: Option<u64>,
    /// What each file's session uses of the above, ordered by name.
    #[serde(default)]
    pub sessions: Vec<SessionMemory>,
}

/// The memory of the session of one file.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SessionMemory {
    /// As [`crate::OpenSession::file`] names it.
    pub file: String,
    /// RAM of its Python workers (and of one replacing the main one).
    pub python: Option<u64>,
    /// What each named worker uses of that.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub workers: Vec<(String, u64)>,
    /// WebAssembly memory of the Pyodide worker the page has for it, filled in by
    /// the web UI.
    #[serde(default)]
    pub pyodide: Option<u64>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct BrowserMemory {
    pub bytes: u64,
    /// Only the WebAssembly memory of the page: the browser cannot say more.
    pub wasm_only: bool,
}

impl Stats {
    /// All the RAM known of.
    pub fn ram(&self) -> Option<u64> {
        // Unless the browser counts them already.
        let apart = self.browser.is_none_or(|b| b.wasm_only);
        let workers = [self.pyodide, self.pyodide_spare].map(|w| w.filter(|_| apart));
        let parts = [self.app, self.python, self.browser.map(|b| b.bytes)];
        let parts = parts.into_iter().chain(workers);
        parts.flatten().reduce(u64::saturating_add)
    }
}

/// E.g. `85 MB` or `1.2 GB` (of 1024 × 1024 and 1024 × 1024 × 1024 bytes).
pub fn format_bytes(bytes: u64) -> String {
    let mb = bytes as f64 / (1024.0 * 1024.0);
    if mb < 1023.5 {
        format!("{mb:.0} MB")
    } else {
        format!("{:.1} GB", mb / 1024.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bytes_are_shown_in_mb_or_gb() {
        assert_eq!(format_bytes(0), "0 MB");
        assert_eq!(format_bytes(85 << 20), "85 MB");
        assert_eq!(format_bytes(1023 << 20), "1023 MB");
        assert_eq!(format_bytes((1 << 30) - 1), "1.0 GB");
        assert_eq!(format_bytes(3 << 29), "1.5 GB");
    }

    #[test]
    fn ram_adds_up_what_is_known() {
        assert_eq!(Stats::default().ram(), None);
        let stats = Stats {
            app: Some(1),
            python: Some(2),
            vram: Some(100),
            browser: Some(BrowserMemory {
                bytes: 4,
                wasm_only: false,
            }),
            pyodide: Some(8),
            pyodide_spare: Some(16),
            sessions: Vec::new(),
        };
        assert_eq!(stats.ram(), Some(7));
        let wasm_only = Some(BrowserMemory {
            bytes: 4,
            wasm_only: true,
        });
        let stats = Stats {
            browser: wasm_only,
            ..stats
        };
        assert_eq!(stats.ram(), Some(31));
    }
}
