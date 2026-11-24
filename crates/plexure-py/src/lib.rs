//! Python bindings (module `plexure._plexure`). Thin wrappers around `plexure-core`.

use pyo3::prelude::*;

/// Returns the plexure version.
#[pyfunction]
fn version() -> &'static str {
    plexure_core::version()
}

/// Adds two integers (placeholder to prove the bindings work).
#[pyfunction]
fn add(a: i64, b: i64) -> i64 {
    plexure_core::add(a, b)
}

#[pymodule]
fn _plexure(m: &Bound<'_, PyModule>) -> PyResult<()> {
    m.add_function(wrap_pyfunction!(version, m)?)?;
    m.add_function(wrap_pyfunction!(add, m)?)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    #[test]
    fn delegates_to_core() {
        assert_eq!(super::add(2, 3), 5);
        assert_eq!(super::version(), plexure_core::version());
    }
}
