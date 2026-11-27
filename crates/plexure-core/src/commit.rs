//! Keeps the web page and the server it talks to at the same build: a page left open
//! while the server is replaced has to be loaded again.

/// The commit this was built from; `<commit>-dirty` for nix builds with uncommitted
/// changes, `unknown` if it could not be determined.
pub const COMMIT: &str = env!("PLEXURE_COMMIT");

/// HTTP response header in which the server states its [`COMMIT`].
pub const COMMIT_HEADER: &str = "x-plexure-commit";

/// The server-sent event with which the server states its [`COMMIT`], as the browser
/// does not tell a page the headers of an event stream.
pub const COMMIT_EVENT: &str = "commit";

/// What a page has to do about the commit of the server.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PageAction {
    /// They match.
    Keep,
    /// Load the page again, to get the one belonging to the server.
    Reload,
    /// They differ although the page was reloaded for this server: warn instead of
    /// reloading forever.
    Warn,
}

/// What a page built from `page` does when the server was built from `server`.
/// `reloaded_for` is the server commit the page was last reloaded for.
pub fn page_action(page: &str, server: &str, reloaded_for: Option<&str>) -> PageAction {
    if page == server {
        PageAction::Keep
    } else if reloaded_for == Some(server) {
        PageAction::Warn
    } else {
        PageAction::Reload
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reloads_once_per_server_commit() {
        assert_eq!(page_action("a", "a", None), PageAction::Keep);
        assert_eq!(page_action("a", "a", Some("a")), PageAction::Keep);
        assert_eq!(page_action("a", "b", None), PageAction::Reload);
        assert_eq!(page_action("a", "b", Some("b")), PageAction::Warn);
        // The server was replaced again since.
        assert_eq!(page_action("a", "c", Some("b")), PageAction::Reload);
    }
}
