//! The report of diagnostics (`plexure diagnose` and the "Diagnose" button of
//! the Runs panel), for when something does not finish: what the engine has and
//! the last messages ([`plexure_core::Driver::diagnose`]), and of each worker the
//! threads and where they are.
//!
//! A worker answers on the thread which reads its requests. One which does not
//! is sent `SIGUSR1`, upon which Python's `faulthandler` prints the stacks of
//! its threads to stderr, where they are taken from.

use super::{Computed, Session, State, Worker};
use plexure_core::ContextId;
use plexure_core::protocol::Request;
use std::fmt::Write;
use std::sync::mpsc::{Receiver, channel};
use std::sync::{Mutex, MutexGuard};
use std::time::{Duration, Instant};

/// How long the workers have to answer, all together.
const ANSWER_WAIT: Duration = Duration::from_secs(5);
/// How long a worker which was signalled has to write its stacks.
const SIGNAL_WAIT: Duration = Duration::from_millis(500);

/// The last of what a worker wrote to stderr.
#[derive(Debug, Default)]
pub(super) struct Stderr {
    kept: Vec<u8>,
    /// How many bytes it wrote altogether.
    total: u64,
}

impl Stderr {
    pub(super) fn push(&mut self, bytes: &[u8]) {
        self.total += bytes.len() as u64;
        self.kept.extend_from_slice(bytes);
        let over = self.kept.len().saturating_sub(super::STDERR_TAIL);
        self.kept.drain(..over);
    }

    /// What was written after the first `seen` bytes, as far as it is kept.
    pub(super) fn since(&self, seen: u64) -> String {
        let new = usize::try_from(self.total - seen).unwrap_or(usize::MAX);
        let from = self.kept.len().saturating_sub(new);
        String::from_utf8_lossy(&self.kept[from..]).into_owned()
    }
}

pub(super) fn lock(stderr: &Mutex<Stderr>) -> MutexGuard<'_, Stderr> {
    stderr.lock().unwrap_or_else(|e| e.into_inner())
}

/// A worker which was asked.
struct Asked {
    id: u64,
    title: String,
    answer: Receiver<String>,
}

impl Session {
    /// A report of what the session and its workers are doing, as text. Takes a
    /// few seconds if a worker does not answer.
    pub fn diagnose(&self) -> String {
        let mut out = format!("Plexure {}\n", env!("CARGO_PKG_VERSION"));
        let asked = {
            let mut state = self.lock();
            let state = &mut *state;
            let mut asked = Vec::new();
            let now = state.now();
            let mut files: Vec<(&Computed, &str)> = vec![(&state.shown, "shown")];
            files.extend(state.parked.values().map(|p| (&p.computed, "not shown")));
            let mut workers: Vec<(String, &Worker)> = Vec::new();
            if let Some(error) = &state.error {
                let _ = writeln!(out, "error: {error}");
            }
            for (computed, which) in files {
                let Some(path) = computed.path() else {
                    continue;
                };
                let file = path.display();
                let _ = writeln!(out, "\n== {file} ({which})");
                let scope = |context: ContextId| {
                    let jobs = computed.jobs.label(context);
                    let scope = || {
                        let id = computed.scopes.scope_of(context)?;
                        computed.scopes.path(id)
                    };
                    jobs.map(|job| format!("job {job}")).or_else(scope)
                };
                out.push_str(&computed.driver.diagnose(now, scope));
                if let Some(worker) = &computed.worker {
                    workers.push((format!("worker of {file}"), worker));
                }
                for (name, worker) in &computed.workers {
                    workers.push((format!("worker `{name}` of {file}"), worker));
                }
            }
            if let Some(worker) = &state.loading {
                let title = "worker which is importing the file".to_owned();
                workers.push((title, worker));
            }
            for (title, worker) in workers {
                state.next_diagnosis += 1;
                let id = state.next_diagnosis;
                let (to, answer) = channel();
                state.diagnoses.insert(id, to);
                let _ = worker.requests.send(Request::Diagnose { id });
                asked.push((
                    id,
                    Asked {
                        id: worker.id,
                        title: format!("{title}, process {}", worker.child.id()),
                        answer,
                    },
                ));
            }
            asked
        };
        // Not with the state locked: that is where the answers go through.
        let deadline = Instant::now() + ANSWER_WAIT;
        if asked.is_empty() {
            out.push_str("\nthere is no worker\n");
        }
        for (question, worker) in asked {
            let _ = writeln!(out, "\n== {}", worker.title);
            let left = deadline.saturating_duration_since(Instant::now());
            match worker.answer.recv_timeout(left) {
                Ok(report) => {
                    out.push_str(&report);
                    out.push('\n');
                }
                Err(_) => {
                    let wait = ANSWER_WAIT.as_secs();
                    let _ = writeln!(out, "did not answer within {wait} s");
                    out.push_str(&self.signalled(worker.id));
                }
            }
            self.lock().diagnoses.remove(&question);
        }
        out
    }

    /// Has the worker `id` print the stacks of its threads, and returns them.
    fn signalled(&self, id: u64) -> String {
        let (stderr, seen) = {
            let mut state = self.lock();
            let Some(worker) = worker_of(&mut state, id) else {
                return "it is gone\n".into();
            };
            // Not one which ended: its number may be another's by now.
            if !matches!(worker.child.try_wait(), Ok(None)) {
                return "it has exited\n".into();
            }
            let pid = worker.child.id();
            let stderr = worker.stderr.clone();
            let seen = lock(&stderr).total;
            if !catches_usr1(pid) || !send_usr1(pid) {
                return format!(
                    "`kill -USR1 {pid}` prints where its threads are to the terminal of \
                     Plexure\n"
                );
            }
            (stderr, seen)
        };
        std::thread::sleep(SIGNAL_WAIT);
        let written = lock(&stderr).since(seen);
        format!("its stacks, as it wrote them to stderr on SIGUSR1:\n{written}")
    }
}

/// The worker with the id `id`, of any file.
fn worker_of(state: &mut State, id: u64) -> Option<&mut Worker> {
    let parked = state.parked.values_mut().map(|p| &mut p.computed);
    let of_files = std::iter::once(&mut state.shown)
        .chain(parked)
        .flat_map(|c| c.worker.iter_mut().chain(c.workers.values_mut()));
    state
        .loading
        .iter_mut()
        .chain(of_files)
        .find(|w| w.id == id)
}

/// Whether the process handles `SIGUSR1`, which ends one which does not.
fn catches_usr1(pid: u32) -> bool {
    let Ok(status) = std::fs::read_to_string(format!("/proc/{pid}/status")) else {
        return false;
    };
    let caught = status
        .lines()
        .find_map(|line| line.strip_prefix("SigCgt:"))
        .and_then(|mask| u64::from_str_radix(mask.trim(), 16).ok());
    let bit = rustix::process::Signal::USR1.as_raw() - 1;
    caught.is_some_and(|mask| mask & (1 << bit) != 0)
}

fn send_usr1(pid: u32) -> bool {
    let pid = i32::try_from(pid).ok().and_then(rustix::process::Pid::from_raw);
    pid.is_some_and(|pid| {
        rustix::process::kill_process(pid, rustix::process::Signal::USR1).is_ok()
    })
}
