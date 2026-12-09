//! What a web page knows of its server: the snapshots it is told, which arrive both
//! as events and as answers to requests, so not always in order, and whether the
//! server can be reached at all.

use crate::state::Snapshot;

#[derive(Debug, Default)]
pub struct Connection {
    /// The latest snapshot of the server, and when it arrived.
    latest: Snapshot,
    arrived: f64,
    /// The server cannot be reached, until it says something again.
    offline: bool,
    /// What went wrong asking it, though it can be reached.
    trouble: Option<String>,
    /// Something wrong with this server, however well it can be reached.
    warning: Option<String>,
    /// [`Self::take`] has something new to say.
    changed: bool,
}

impl Connection {
    /// Takes in a snapshot of the server, arriving at `now` seconds. An older one of
    /// the same session is ignored.
    pub fn receive(&mut self, snapshot: Snapshot, now: f64) {
        self.offline = false;
        self.changed |= self.trouble.take().is_some();
        let same = snapshot.session == self.latest.session;
        // Everything changing a snapshot gives it another revision (except for the
        // time that runs took, which is counted on from when it arrived).
        if same && snapshot.revision <= self.latest.revision {
            return;
        }
        self.latest = snapshot;
        self.arrived = now;
        self.changed = true;
    }

    /// The server cannot be reached. What there was stays, and is not an error to
    /// show: see [`Self::offline`].
    pub fn disconnect(&mut self) {
        self.offline = true;
    }

    /// Whether the server could not be reached since it last said something.
    pub fn offline(&self) -> bool {
        self.offline
    }

    /// Asking the server failed; what there was stays, with `error` on top.
    pub fn fail(&mut self, error: String) {
        if self.trouble.as_ref() != Some(&error) {
            self.trouble = Some(error);
            self.changed = true;
        }
    }

    /// Says what is wrong with the server, if anything.
    pub fn warn(&mut self, warning: Option<String>) {
        if self.warning != warning {
            self.warning = warning;
            self.changed = true;
        }
    }

    /// What is to be shown at `now` seconds, if that changed since the last call.
    pub fn take(&mut self, now: f64) -> Option<Snapshot> {
        if !std::mem::take(&mut self.changed) {
            return None;
        }
        let mut snapshot = self.latest.clone();
        // It may have waited, as in a tab in the background.
        for run in &mut snapshot.running {
            let waited = (now - self.arrived).max(0.0);
            run.elapsed_secs += waited;
            run.sent_secs = run.sent_secs.map(|sent| sent + waited);
            if let Some(progress) = &mut run.progress {
                progress.remaining_secs = progress.remaining_secs.map(|r| (r - waited).max(0.0));
            }
        }
        snapshot.error = match &self.trouble {
            // What is wrong with the server says more, if anything is.
            Some(trouble) => self.warning.clone().or_else(|| Some(trouble.clone())),
            None => snapshot.error.or_else(|| self.warning.clone()),
        };
        Some(snapshot)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::graph::NodeId;
    use crate::state::Run;

    fn snapshot(session: u64, revision: u64) -> Snapshot {
        Snapshot {
            session,
            revision,
            ..Snapshot::default()
        }
    }

    fn revision(connection: &mut Connection) -> Option<u64> {
        connection.take(0.0).map(|s| s.revision)
    }

    #[test]
    fn older_snapshots_are_ignored_unless_of_another_session() {
        let mut connection = Connection::default();
        connection.receive(snapshot(1, 5), 0.0);
        assert_eq!(revision(&mut connection), Some(5));
        // An answer overtaken by an event, and the same told twice.
        connection.receive(snapshot(1, 4), 0.0);
        connection.receive(snapshot(1, 5), 0.0);
        assert_eq!(revision(&mut connection), None);
        // A restarted server counts from the start again.
        connection.receive(snapshot(2, 1), 0.0);
        assert_eq!(revision(&mut connection), Some(1));
    }

    #[test]
    fn trouble_is_shown_until_the_server_answers_again() {
        let mut connection = Connection::default();
        let error = |c: &mut Connection| c.take(0.0).map(|s| s.error);
        let shown = |text: &str| Some(Some(text.to_owned()));
        let failing = || Snapshot {
            error: Some("boom".into()),
            ..snapshot(1, 1)
        };
        connection.receive(failing(), 0.0);
        assert_eq!(error(&mut connection), shown("boom"));
        connection.fail("gone".into());
        assert_eq!(error(&mut connection), shown("gone"));
        connection.fail("gone".into());
        assert_eq!(error(&mut connection), None);
        // Answering with nothing new is enough.
        connection.receive(failing(), 0.0);
        assert_eq!(error(&mut connection), shown("boom"));

        // A warning is less than the server's error, and more than trouble.
        connection.warn(Some("mismatch".into()));
        assert_eq!(error(&mut connection), shown("boom"));
        connection.fail("gone".into());
        assert_eq!(error(&mut connection), shown("mismatch"));
        connection.receive(snapshot(1, 2), 0.0);
        assert_eq!(error(&mut connection), shown("mismatch"));
    }

    #[test]
    fn a_server_which_cannot_be_reached_is_offline_until_it_says_something() {
        let mut connection = Connection::default();
        connection.receive(snapshot(1, 1), 0.0);
        connection.take(0.0);
        assert!(!connection.offline());
        connection.disconnect();
        assert!(connection.offline());
        // That is no error, and there is nothing new to show.
        assert!(connection.take(0.0).is_none());
        // Also what was shown before is enough.
        connection.receive(snapshot(1, 1), 0.0);
        assert!(!connection.offline());
    }

    #[test]
    fn runs_have_taken_longer_when_shown_later() {
        let mut connection = Connection::default();
        let running = Snapshot {
            running: vec![Run {
                id: 0,
                node: NodeId(0),
                elapsed_secs: 2.0,
                stale: false,
                cancellable: false,
                cancelling: false,
                progress: None,
                params: Vec::new(),
                started: String::new(),
                job: None,
                context: Default::default(),
                hidden: false,
                worker: 0,
                sent_secs: Some(2.0),
            }],
            ..snapshot(1, 1)
        };
        connection.receive(running, 10.0);
        assert_eq!(connection.take(13.0).unwrap().running[0].elapsed_secs, 5.0);
    }
}
