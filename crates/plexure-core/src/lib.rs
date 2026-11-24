//! Core logic of plexure. Everything that does not depend on a frontend
//! (Python, CLI, native or web UI) lives here.

/// Returns the plexure version.
pub fn version() -> &'static str {
    env!("CARGO_PKG_VERSION")
}

/// Adds two integers (placeholder until real functionality lands).
pub fn add(a: i64, b: i64) -> i64 {
    a + b
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn adds() {
        assert_eq!(add(2, 3), 5);
    }

    #[test]
    fn has_version() {
        assert!(!version().is_empty());
    }
}
