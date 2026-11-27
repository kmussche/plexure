//! The web page can mirror what it shows into the page's elements, for the browser
//! tests. That is work for every frame, so it only does when asked in its address.

/// Whether the query of the page's address, such as `?mirror`, asks for it.
pub fn wants_mirror(query: &str) -> bool {
    query
        .trim_start_matches('?')
        .split('&')
        .any(|part| part == "mirror")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_when_asked_for() {
        assert!(wants_mirror("?mirror"));
        assert!(wants_mirror("?other=1&mirror"));
        assert!(!wants_mirror(""));
        assert!(!wants_mirror("?mirrored"));
    }
}
