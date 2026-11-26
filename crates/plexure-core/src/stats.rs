//! How much memory is used, shown in the toolbar: the answer to `GET /stats`.

use serde::{Deserialize, Serialize};

/// Memory in use, in bytes. `None` where there is no telling.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Stats {
    /// RAM of the plexure process: the native app, or the web server.
    pub app: Option<u64>,
    /// RAM of the Python worker.
    pub python: Option<u64>,
    /// GPU memory of the Python worker.
    pub vram: Option<u64>,
    /// Memory of the browser page, filled in by the web UI itself.
    #[serde(default)]
    pub browser: Option<BrowserMemory>,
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
        let parts = [self.app, self.python, self.browser.map(|b| b.bytes)];
        parts.into_iter().flatten().reduce(u64::saturating_add)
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
        };
        assert_eq!(stats.ram(), Some(7));
    }
}
