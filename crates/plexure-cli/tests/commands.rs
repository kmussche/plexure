//! The commands which talk to sessions, run as they are: with a background
//! process and a real Python worker.

use assert_cmd::Command;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{Duration, Instant};

const MODEL: &str = "
import time
from plexure import Parameter, bind, node

scale = Parameter[float]('scale', min=0, max=10)
word = Parameter[str]('word', default='ha')

@node()
def values(count: int = 3) -> list:
    print('making', count)
    return list(range(count))

@node()
@bind(items=values, factor=scale)
def total(items: list, factor: float) -> float:
    return sum(items) * factor

@node(lazy=True)
def slow(seconds: float = 2.0) -> str:
    time.sleep(seconds)
    return 'slept'

@node()
@bind(w=word)
def echo(w: str, times: int = 1) -> str:
    return w * times
";

/// What lets the worker find the module `build-py` put into the source tree, if
/// there is one.
fn python_path() -> Option<(&'static str, std::ffi::OsString)> {
    let tree = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../python");
    tree.join("plexure/_plexure.abi3.so").exists().then(|| {
        let inherited = std::env::var_os("PYTHONPATH").unwrap_or_default();
        let paths = std::iter::once(tree).chain(std::env::split_paths(&inherited));
        ("PYTHONPATH", std::env::join_paths(paths).unwrap())
    })
}

/// A directory with a model, whose sessions are stopped when it is dropped.
struct Project {
    dir: PathBuf,
}

impl Project {
    fn new() -> Self {
        static COUNTER: AtomicU32 = AtomicU32::new(0);
        let dir = std::env::temp_dir().join(format!(
            "plexure-cmd-{}-{}",
            std::process::id(),
            COUNTER.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let project = Self { dir };
        project.write(MODEL);
        project
    }

    fn write(&self, source: &str) {
        std::fs::write(self.dir.join("model.py"), source).unwrap();
    }

    fn command(&self, args: &[&str]) -> Command {
        let mut command = Command::cargo_bin("plexure").unwrap();
        command
            .args(args)
            .current_dir(&self.dir)
            .env("PLEXURE_RUNTIME_DIR", self.dir.join("run"))
            // Where the session keeps the scopes of the file.
            .env("XDG_DATA_HOME", self.dir.join("data"))
            .timeout(Duration::from_secs(60));
        command.envs(python_path());
        command
    }

    /// The exit code and what was written to stdout and stderr.
    fn run(&self, args: &[&str]) -> (i32, String, String) {
        let output = self.command(args).output().unwrap();
        let text = |bytes| String::from_utf8(bytes).unwrap();
        (
            output.status.code().unwrap_or(-1),
            text(output.stdout),
            text(output.stderr),
        )
    }

    /// What a command which has to succeed printed.
    fn ok(&self, args: &[&str]) -> String {
        let (code, stdout, stderr) = self.run(args);
        assert_eq!(code, 0, "{args:?}\n{stdout}\n{stderr}");
        stdout
    }

    fn sockets(&self) -> usize {
        std::fs::read_dir(self.dir.join("run"))
            .unwrap()
            .filter(|e| {
                e.as_ref()
                    .unwrap()
                    .path()
                    .extension()
                    .is_some_and(|x| x == "sock")
            })
            .count()
    }
}

impl Drop for Project {
    fn drop(&mut self) {
        let _ = self.command(&["stop", "--all"]).output();
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

#[test]
fn a_session_stays_between_commands() {
    let project = Project::new();
    let (code, _, stderr) = project.run(&["status"]);
    assert_eq!(code, 1);
    assert!(stderr.contains("plexure start FILE"), "{stderr}");

    let started = project.ok(&["start", "model.py"]);
    assert!(started.contains("waiting for scale"), "{started}");
    // Again is the same one.
    let (_, _, stderr) = project.run(&["start", "model.py"]);
    assert!(stderr.contains("there already"), "{stderr}");
    assert_eq!(project.sockets(), 1);

    let (code, stdout, _) = project.run(&["show", "total"]);
    assert_eq!(code, 4, "{stdout}");
    // All or none.
    let (code, _, stderr) = project.run(&["set", "values.count=5", "scale=20"]);
    assert_eq!(code, 1);
    assert!(stderr.contains("scale: `20` is not at most"), "{stderr}");
    assert!(
        project
            .ok(&["status"])
            .contains("values.count: int = 3 (default)")
    );

    project.ok(&["set", "values.count=5", "total.factor=2", "word="]);
    assert_eq!(project.ok(&["show", "total"]), "20.0\n");
    assert_eq!(project.ok(&["show", "echo"]), "\n");
    // A value is not taken away.
    let (code, _, stderr) = project.run(&["set", "scale="]);
    assert_eq!(code, 1);
    assert!(stderr.contains("scale: it cannot be left without a value"), "{stderr}");

    let listed = project.ok(&["sessions"]);
    assert!(
        listed.contains("headless") && listed.contains("model.py"),
        "{listed}"
    );
    project.ok(&["stop"]);
    assert_eq!(project.sockets(), 0);
}

#[test]
fn waiting_ends_with_the_timeout_and_lazy_nodes_are_computed_when_asked_for() {
    let project = Project::new();
    let started = project.ok(&["start", "model.py"]);
    assert!(started.contains("idle"), "{started}");
    let (code, stdout, _) = project.run(&["show", "slow", "--timeout", "0.1"]);
    assert_eq!(code, 5, "{stdout}");
    assert!(stdout.contains("running"), "{stdout}");
    project.ok(&["wait", "slow"]);
    let shown = project.ok(&["show", "slow", "--json"]);
    assert!(shown.contains("\"text\": \"slept\""), "{shown}");
}

#[test]
fn edits_are_picked_up_and_failures_say_so() {
    let project = Project::new();
    project.ok(&["start", "model.py"]);
    project.ok(&["set", "scale=2"]);
    assert_eq!(project.ok(&["show", "total"]), "6.0\n");

    project.write(&MODEL.replace("* factor", "* factor +"));
    let (code, stdout, stderr) = project.run(&["show", "total"]);
    assert_eq!((code, stdout.as_str()), (1, ""), "{stderr}");
    assert!(stderr.contains("SyntaxError"), "{stderr}");

    // Fixed, with another node, which asking how things are shows right away.
    project.write(&format!(
        "{MODEL}\n@node()\ndef added() -> int:\n    return 1\n"
    ));
    assert!(project.ok(&["status"]).contains("added() -> int"));

    // Values stay, and an exception is told of.
    project.write(&MODEL.replace("* factor", "* factor / 0"));
    let (code, stdout, _) = project.run(&["show", "total"]);
    assert_eq!(code, 3, "{stdout}");
    assert!(stdout.contains("ZeroDivisionError"), "{stdout}");
}

/// Starts the model, whose node does not end, and asks for reports until one has
/// `part`: the node may not have got there yet.
fn diagnosed(project: &Project, part: &str) -> String {
    // Waiting for the node ends with the timeout.
    project.run(&["start", "model.py", "--timeout", "1"]);
    let deadline = Instant::now() + Duration::from_secs(60);
    loop {
        let report = project.ok(&["diagnose"]);
        if report.contains(part) || Instant::now() > deadline {
            return report;
        }
        std::thread::sleep(Duration::from_millis(200));
    }
}

#[test]
fn diagnose_says_where_a_node_which_does_not_end_is() {
    let project = Project::new();
    project.write(
        "
import time
from plexure import node

@node()
def stuck() -> int:
    time.sleep(600)
    return 1
",
    );
    let report = diagnosed(&project, "time.sleep(600)");
    assert!(report.contains("`stuck`"), "{report}");
    assert!(report.contains("running (run "), "{report}");
    assert!(report.contains("sent to the worker"), "{report}");
    assert!(report.contains(": stuck':"), "{report}");
    assert!(report.contains("time.sleep(600)"), "{report}");
    assert!(!report.contains("did not answer"), "{report}");
}

/// Nothing of a worker whose node keeps the interpreter to itself runs, so that
/// its stacks are printed by a signal.
#[cfg(target_os = "linux")]
#[test]
fn diagnose_gets_the_stacks_of_a_worker_which_does_not_answer() {
    let project = Project::new();
    project.write(
        "
import ctypes
from plexure import node

@node()
def frozen() -> int:
    # Unlike ``CDLL``, ``PyDLL`` keeps the GIL.
    ctypes.PyDLL(None).sleep(600)
    return 1
",
    );
    let report = diagnosed(&project, "did not answer");
    assert!(report.contains("did not answer within 5 s"), "{report}");
    assert!(report.contains("on SIGUSR1"), "{report}");
    assert!(report.contains("in frozen"), "{report}");
    assert!(report.contains("running (run "), "{report}");
}

#[test]
fn an_idle_session_ends() {
    let project = Project::new();
    project.ok(&["start", "model.py", "--idle-timeout", "0.01"]);
    let deadline = Instant::now() + Duration::from_secs(20);
    while project.sockets() > 0 {
        assert!(Instant::now() < deadline, "it did not end");
        std::thread::sleep(Duration::from_millis(100));
    }
}

/// A process which is killed when dropped.
struct Running(std::process::Child);

impl Drop for Running {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

#[test]
fn commands_go_to_the_session_of_a_web_server() {
    let project = Project::new();
    let mut server = std::process::Command::new(env!("CARGO_BIN_EXE_plexure"));
    server
        .args(["web", "--port", "0", "model.py"])
        .current_dir(&project.dir)
        .env("PLEXURE_RUNTIME_DIR", project.dir.join("run"))
        .env("XDG_DATA_HOME", project.dir.join("data"))
        .envs(python_path())
        .stdout(std::process::Stdio::null());
    let _server = Running(server.spawn().unwrap());
    let deadline = Instant::now() + Duration::from_secs(30);
    while !project.run(&["sessions"]).1.contains("web") {
        assert!(Instant::now() < deadline, "no session of the server");
        std::thread::sleep(Duration::from_millis(100));
    }
    // No browser has said what to restore yet.
    assert!(
        project
            .ok(&["status"])
            .contains("wait for the UI to restore")
    );
    // Nothing to wait for until then.
    assert!(project.ok(&["wait"]).contains("wait for the UI to restore"));
    let started = project.run(&["start", "model.py"]);
    assert!(started.2.contains("there already, in"), "{started:?}");
    project.ok(&["set", "scale=2"]);
    assert_eq!(project.ok(&["show", "total"]), "6.0\n");
    // Not ended from here.
    let (code, _, stderr) = project.run(&["stop"]);
    assert_eq!(code, 1);
    assert!(
        stderr.contains("not stopped from the command line"),
        "{stderr}"
    );
    project.ok(&["stop", "--all"]);
    assert_eq!(project.sockets(), 1);
}

const RESULTS: &str = "
import logging
import numpy
import polars
from plexure import image, node

log = logging.getLogger(__name__)

@node()
def frame(size: int = 30) -> polars.DataFrame:
    log.info('making %s rows', size)
    return polars.DataFrame({'n': list(range(size))})

@node()
@image('BxHxW', vmin=0, vmax=1)
def pictures() -> numpy.ndarray:
    return numpy.zeros((2, 4, 5))

@node()
def nested() -> dict:
    return {'a': [1, 2], 'b': polars.DataFrame({'x': [7]})}
";

#[test]
fn show_with_other_values_leaves_those_of_the_session() {
    let project = Project::new();
    project.ok(&["start", "model.py"]);
    project.ok(&["set", "scale=1"]);
    assert_eq!(project.ok(&["show", "total"]), "3.0\n");

    assert_eq!(project.ok(&["show", "total", "--with", "scale=2"]), "6.0\n");
    let both = [
        "show",
        "total",
        "--with",
        "scale=2",
        "--with",
        "values.count=5",
    ];
    assert_eq!(project.ok(&both), "20.0\n");
    // A value which is not set elsewhere, and one which is no parameter.
    assert_eq!(
        project.ok(&["show", "echo", "--with", "echo.times=3"]),
        "hahaha\n"
    );
    let (code, _, stderr) = project.run(&["show", "total", "--with", "scale=20"]);
    assert_eq!(code, 1);
    assert!(stderr.contains("scale: `20` is not at most"), "{stderr}");
    let (code, _, stderr) = project.run(&["show", "total", "--with", "nothing=1"]);
    assert_eq!(code, 1);
    assert!(stderr.contains("nothing"), "{stderr}");

    // The session still has its values, and its result.
    let status = project.ok(&["status"]);
    assert!(status.contains("scale: float = 1"), "{status}");
    assert!(
        status.contains("values.count: int = 3 (default)"),
        "{status}"
    );
    assert_eq!(project.ok(&["show", "total"]), "3.0\n");
}

#[test]
fn scopes_are_made_given_values_and_computed_in_from_the_command_line() {
    let project = Project::new();
    project.ok(&["start", "model.py"]);
    // Without a scope, values go into `Default`.
    project.ok(&["set", "scale=1"]);
    // Elsewhere nothing computes unless asked for, and the report is of it.
    // None is made if a name is wrong.
    let (code, _, stderr) = project.run(&["set", "--scope", "Sweep/a", "scale=3", "nothing=1"]);
    assert_eq!(code, 1);
    assert!(stderr.contains("no parameter `nothing`"), "{stderr}");
    assert_eq!(project.ok(&["scope"]), "Default (main)  echo.times=1, scale=1, slow.seconds=2.0, values.count=3, word=ha\n");
    let said = project.ok(&["set", "--scope", "Sweep", "scale=3"]);
    assert!(said.contains("scale: float = 3"), "{said}");
    assert_eq!(project.ok(&["show", "total"]), "3.0\n");
    assert_eq!(project.ok(&["show", "total", "--scope", "Sweep"]), "9.0\n");
    // `--with` is below the scope, for that command only.
    let with = ["show", "total", "--scope", "Sweep", "--with", "values.count=5"];
    assert_eq!(project.ok(&with), "30.0\n");
    let listed = project.ok(&["scope"]);
    assert_eq!(
        listed,
        "Default (main)  echo.times=1, scale=1, slow.seconds=2.0, values.count=3, word=ha\n\
         Sweep  echo.times=1, scale=3, slow.seconds=2.0, values.count=3, word=ha\n"
    );
    // Showing makes no scope.
    let (code, _, stderr) = project.run(&["show", "total", "--scope", "/Nothing"]);
    assert_eq!(code, 1);
    assert!(stderr.contains("no scope `/Nothing`"), "{stderr}");
    assert_eq!(project.ok(&["scope"]), listed);

    // A scope takes what it does not set from the one above it.
    project.ok(&["scope", "create", "Sweep/fine"]);
    assert_eq!(project.ok(&["show", "total", "--scope", "Sweep/fine"]), "9.0\n");
    project.ok(&["set", "--scope", "Sweep/fine", "values.count=4"]);
    assert_eq!(project.ok(&["show", "total", "--scope", "Sweep/fine"]), "18.0\n");
    // Moving it, it takes the values of its new parent.
    project.ok(&["scope", "move", "Sweep/fine", "Default"]);
    assert_eq!(project.ok(&["show", "total", "--scope", "Default/fine"]), "6.0\n");
    let (code, _, stderr) = project.run(&["scope", "move", "Default", "Default/fine"]);
    assert_eq!(code, 1);
    assert!(stderr.contains("below itself"), "{stderr}");
    let (code, _, stderr) = project.run(&["scope", "create", "Sweep"]);
    assert_eq!(code, 1);
    assert!(stderr.contains("already"), "{stderr}");
    project.ok(&["scope", "rename", "Default/fine", "finer"]);
    project.ok(&["scope", "delete", "Sweep"]);
    assert_eq!(
        project.ok(&["scope"]),
        "Default (main)  echo.times=1, scale=1, slow.seconds=2.0, values.count=3, word=ha\n  finer  values.count=4\n"
    );
    let json = project.ok(&["scope", "--json"]);
    assert!(json.contains("\"Default/finer\""), "{json}");
    // The session's results were those of `Default` all along.
    assert_eq!(project.ok(&["show", "total"]), "3.0\n");
}

#[test]
fn show_with_other_values_fetches_data_frames_before_they_go() {
    let project = Project::new();
    project.write(RESULTS);
    project.ok(&["start", "model.py"]);
    let shown = project.ok(&[
        "show",
        "frame",
        "--with",
        "frame.size=3",
        "--desc",
        "--sort",
        "n",
    ]);
    assert_eq!(
        shown,
        "rows 0 to 2 of 3 (the first is 0)\nn (Int64)\n2\n1\n0\n"
    );
    let shown = project.ok(&["show", "frame", "--rows", "1"]);
    assert!(shown.contains("of 30"), "{shown}");
}

#[test]
fn data_frames_images_values_logs_and_runs_are_shown() {
    let project = Project::new();
    project.write(RESULTS);
    project.ok(&["start", "model.py"]);

    let shown = project.ok(&["show", "frame", "--rows", "2", "--sort", "n", "--desc"]);
    assert_eq!(
        shown,
        "rows 0 to 1 of 30 (the first is 0)\nn (Int64)\n29\n28\n"
    );
    let (code, _, stderr) = project.run(&["show", "frame", "--sort", "m"]);
    assert_eq!(code, 1);
    assert!(stderr.contains("no column `m`"), "{stderr}");

    let png = project.dir.join("one.png");
    let shown = project.ok(&[
        "show",
        "pictures",
        "--index",
        "1",
        "--png",
        png.to_str().unwrap(),
    ]);
    assert!(
        shown.contains("image of 5x4") && shown.contains("1 of 2"),
        "{shown}"
    );
    assert!(std::fs::read(&png).unwrap().starts_with(b"\x89PNG"));
    // Without a name it is next to the socket, and goes with the session.
    let json = project.ok(&["show", "pictures", "--json"]);
    assert!(json.contains("-pictures-0.png"), "{json}");
    assert!(
        project
            .run(&["show", "pictures", "--index", "2"])
            .2
            .contains("there are 2")
    );

    assert!(project.ok(&["show", "nested"]).starts_with('{'));
    let tree = project.ok(&["show", "nested", "--tree"]);
    assert!(tree.contains("0: 'a' (list)"), "{tree}");
    assert!(tree.contains("[a data frame of 1 rows]"), "{tree}");
    let part = project.ok(&["show", "nested", "--at", "0"]);
    assert!(part.contains("1: 1 (int) = 2"), "{part}");
    let inner = project.ok(&["show", "nested", "--at", "1"]);
    assert!(inner.contains("x (Int64)\n7\n"), "{inner}");

    let logs = project.ok(&["logs", "--node", "frame"]);
    assert!(
        logs.contains("INFO") && logs.contains("making 30 rows"),
        "{logs}"
    );
    assert_eq!(project.ok(&["logs", "--level", "error"]), "");
    let runs = project.ok(&["runs"]);
    assert!(
        runs.contains("frame(frame.size=30)") && runs.contains("done"),
        "{runs}"
    );

    project.ok(&["stop"]);
    let left = std::fs::read_dir(project.dir.join("run")).unwrap().count();
    assert_eq!(left, 0);
}

const ACTIONS: &str = "
import dataclasses
import time
import numpy
from plexure import Rectangle, ShouldStop, bind, image, metadata, node

@metadata(keys=[], many=True)
@dataclasses.dataclass
class Box:
    area: Rectangle

@node(confirm=True)
def costly(x: int = 2) -> int:
    return x * 10

@node()
@bind(v=costly)
def after(v: int) -> int:
    return v + 1

@node()
def endless(stop: ShouldStop, seconds: float) -> str:
    until = time.monotonic() + seconds
    while time.monotonic() < until:
        if stop():
            break
        time.sleep(0.01)
    return 'over'

@node()
def stubborn(pause: float) -> float:
    time.sleep(pause)
    return pause

@node(persist=True, version='1')
def kept(n: int) -> int:
    return n * n

@node()
@image('HxW', annotate=Box)
def drawn_on() -> numpy.ndarray:
    return numpy.zeros((4, 5))
";

#[test]
fn a_call_asked_for_by_an_override_is_confirmed_by_the_name_of_its_node() {
    let project = Project::new();
    project.write(
        "\
from plexure import Parameter, bind, node, override

@node(confirm=True)
@bind(method=Parameter[str]('method'))
def costly(method: str = 'fast') -> str:
    return method

@node()
@bind(x=costly)
def doubled(x: str) -> str:
    return x + x

@node()
@bind(x=override(doubled, method='exact'))
def exact(x: str) -> str:
    return x
",
    );
    project.ok(&["start", "model.py"]);
    project.ok(&["confirm", "costly"]);
    assert_eq!(project.ok(&["show", "doubled"]), "fastfast\n");
    assert_eq!(project.run(&["show", "exact"]).0, 4);
    // The call of the override, which no node shows as its own.
    project.ok(&["confirm", "costly"]);
    assert_eq!(project.ok(&["show", "exact"]), "exactexact\n");
}

#[test]
fn nodes_are_confirmed_cancelled_recomputed_and_their_history_read() {
    let project = Project::new();
    project.write(ACTIONS);
    let database = project.dir.join("results.sqlite");
    let started = project.ok(&[
        "start",
        "model.py",
        "--database",
        database.to_str().unwrap(),
    ]);
    assert!(started.contains("`plexure confirm costly`"), "{started}");

    assert_eq!(project.run(&["show", "after"]).0, 4);
    project.ok(&["confirm", "after"]);
    assert_eq!(project.ok(&["show", "after"]), "21\n");
    assert!(
        project
            .run(&["confirm", "after"])
            .2
            .contains("does not wait")
    );
    // Computed again, so to be confirmed again.
    assert!(
        project
            .ok(&["recompute", "costly"])
            .contains("has to be confirmed")
    );

    assert!(
        project
            .run(&["cancel", "endless"])
            .2
            .contains("is not running")
    );
    project.run(&["set", "endless.seconds=30", "--timeout", "0.1"]);
    project.ok(&["cancel", "endless"]);
    assert_eq!(project.run(&["show", "endless"]).0, 3);
    project.run(&["set", "stubborn.pause=2", "--timeout", "0.1"]);
    assert!(
        project
            .run(&["cancel", "stubborn"])
            .2
            .contains("cannot be told to stop")
    );
    // It runs again, until the timeout.
    assert_eq!(project.run(&["resume", "endless", "--timeout", "0.1"]).0, 5);
    project.ok(&["cancel", "endless"]);

    // Of all nodes, one of which stays cancelled.
    assert_eq!(project.run(&["set", "kept.n=3"]).0, 3);
    assert_eq!(project.run(&["set", "kept.n=4"]).0, 3);
    let history = project.ok(&["history", "kept", "--sort", "n", "--desc"]);
    assert!(
        history.contains("of 2 (") && history.contains("16"),
        "{history}"
    );
    assert!(
        project
            .run(&["history", "after"])
            .2
            .contains("not a `persist` node")
    );

    assert_eq!(project.ok(&["annotations", "drawn_on"]), "Box: 0\n");
    assert!(
        project
            .run(&["annotations", "after"])
            .2
            .contains("cannot be annotated")
    );
    assert_eq!(
        project.ok(&["metadata"]),
        "Box: kept by all values; many per key, rectangle; 0 saved; edited in drawn_on\n"
    );
}

const CHOOSING: &str = "
from typing import Literal
from plexure import Parameter, bind, conditional, node

mode = Parameter[Literal['quick', 'exact']]('mode', default='quick')
quick_n = Parameter[int]('quick_n', default=10)
exact_n = Parameter[int]('exact_n', default=1000)
size = Parameter[int]('size', default=5)

@node()
@bind(n=quick_n)
def quick(n: int) -> float:
    return n * 0.5

@node()
@bind(n=exact_n)
def exact(n: int) -> float:
    return n * 0.25

@node()
@bind(n=size)
def method(n: int) -> Literal['quick', 'exact']:
    return 'quick' if n < 50 else 'exact'

@node(persist=True, version='1')
@bind(est=conditional({'quick': quick, 'exact': exact}, mode))
def by_mode(est: float) -> float:
    return est + 1

@node(persist=True, version='1')
@bind(est=conditional({'quick': quick, 'exact': exact}, method))
def by_result(est: float) -> float:
    return est + 2
";

#[test]
fn conditional_bindings_are_driven_and_inspected_from_the_command_line() {
    let project = Project::new();
    project.write(CHOOSING);
    let database = project.dir.join("results.sqlite");
    let start = || {
        project.ok(&[
            "start",
            "model.py",
            "--database",
            database.to_str().unwrap(),
        ])
    };
    let status = |project: &Project| project.ok(&["status"]);

    let started = start();
    // Which branch is in use, and where the results came from.
    assert!(
        started.contains("est=one of quick|exact by mode (in use: quick)"),
        "{started}"
    );
    assert!(
        started.contains("by the result of method (in use: quick)"),
        "{started}"
    );
    assert!(
        started.contains("done: 6.0") && started.contains("done: 7.0"),
        "{started}"
    );
    // What is not in use is not computed.
    assert!(
        started.contains("exact(n=exact_n) -> float\n      idle"),
        "{started}"
    );

    // Two results, each with the parameters of its branch alone.
    project.ok(&["set", "mode=exact"]);
    assert_eq!(project.ok(&["show", "by_mode"]), "251.0\n");
    let history = project.ok(&["history", "by_mode", "--sort", "mode"]);
    assert!(history.contains("of 2 ("), "{history}");
    let lines: Vec<&str> = history.lines().collect();
    assert_eq!(
        lines[1].split_whitespace().collect::<Vec<_>>(),
        [
            "quick_n",
            "(Int64)",
            "exact_n",
            "(Int64)",
            "mode",
            "(String)",
            "result",
            "(Float64)"
        ],
        "{history}"
    );
    assert_eq!(
        lines[2].split_whitespace().collect::<Vec<_>>(),
        ["1000", "exact", "251.0"],
        "{history}"
    );
    assert_eq!(
        lines[3].split_whitespace().collect::<Vec<_>>(),
        ["10", "quick", "6.0"],
        "{history}"
    );

    // What the result of a node decides takes the same ways.
    project.ok(&["set", "size=60"]);
    assert_eq!(project.ok(&["show", "by_result"]), "252.0\n");
    assert!(status(&project).contains("by the result of method (in use: exact)"));
    project.ok(&["set", "size=5"]);
    assert_eq!(project.ok(&["show", "by_result"]), "7.0\n");

    // After a restart the values are those of the scope and all of it comes
    // from the database.
    project.ok(&["stop"]);
    let again = start();
    assert!(again.contains("mode: Literal['quick', 'exact'] = exact"), "{again}");
    assert!(again.contains("done (from the database): 251.0"), "{again}");
    assert!(again.contains("done (from the database): 7.0"), "{again}");
    project.ok(&["set", "mode=quick"]);
    assert!(status(&project).contains("done (from the database): 6.0"));
    project.ok(&["set", "mode=exact", "size=60"]);
    let text = status(&project);
    assert!(text.contains("done (from the database): 251.0"), "{text}");
    assert!(text.contains("done (from the database): 252.0"), "{text}");

    // Removed, it is computed again.
    project.ok(&["clear", "by_mode"]);
    assert!(project.ok(&["history", "by_mode"]).contains("no rows"));
    project.ok(&["recompute", "by_mode"]);
    assert_eq!(project.ok(&["show", "by_mode"]), "251.0\n");
    let text = status(&project);
    assert!(!text.contains("persistence is off"), "{text}");
    assert!(project.ok(&["history", "by_mode"]).contains("of 1 ("));
    // The other node was not touched.
    assert!(project.ok(&["history", "by_result"]).contains("of 2 ("));
}

const BOXES: &str = "
import dataclasses
import numpy
from plexure import Rectangle, bind, image, metadata, node, query

@metadata(keys=[], many=True)
@dataclasses.dataclass
class Box:
    area: Rectangle
    EXTRA

@node()
@image('HxW', annotate=Box)
def drawn_on() -> numpy.ndarray:
    return numpy.zeros((4, 5))

@node()
@bind(boxes=query(Box))
def counted(boxes: list[Box]) -> int:
    return len(boxes)
";

#[test]
fn a_model_which_changed_is_disabled_until_it_is_migrated_or_put_aside() {
    let project = Project::new();
    let database = project.dir.join("results.sqlite");
    let database = database.to_str().unwrap();
    let boxes = |extra: &str| BOXES.replace("EXTRA", extra);
    project.write(&boxes("note: str = 'none'"));
    project.ok(&["start", "model.py", "--database", database]);
    assert_eq!(project.ok(&["show", "counted"]), "0\n");
    project.ok(&["stop"]);

    // A record, as the UI saves them, made while no session is there.
    let connection = rusqlite::Connection::open(database).unwrap();
    let table: String = connection
        .query_row(
            "SELECT name FROM sqlite_master WHERE name LIKE '%@metadata@%' AND name NOT LIKE '%draft'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    let insert = format!(
        "INSERT INTO \"{table}\" (\"index\", x, y, w, h, \"f:note\") VALUES (NULL, 1, 2, 3, 4, 'a note')"
    );
    connection.execute(&insert, []).unwrap();
    drop(connection);

    // The same model: its record is there.
    project.ok(&["start", "model.py", "--database", database]);
    assert_eq!(project.ok(&["show", "counted"]), "1\n");
    let listed = project.ok(&["annotations", "drawn_on"]);
    assert!(
        listed.contains("Box: 1") && listed.contains("note=\"a note\""),
        "{listed}"
    );
    project.ok(&["stop"]);

    // Another model: nothing is lost, and nothing which needs it works.
    project.write(&boxes("note: str = 'none'\n    more: int = 7"));
    // Starts, with a node which failed.
    assert_eq!(
        project
            .run(&["start", "model.py", "--database", database])
            .0,
        3
    );
    let (code, out, error) = project.run(&["show", "counted"]);
    assert_ne!(code, 0);
    let text = format!("{out}{error}");
    assert!(
        text.contains("cannot read the records") && text.contains("another model"),
        "{text}"
    );
    let status = project.ok(&["metadata"]);
    assert!(
        status.contains("cannot be used") && status.contains("added: more"),
        "{status}"
    );
    assert!(status.contains("plexure metadata migrate Box"), "{status}");
    let listed = project.ok(&["annotations", "drawn_on"]);
    assert!(listed.contains("cannot be used"), "{listed}");
    assert!(
        project
            .run(&["metadata", "migrate", "Nothing"])
            .2
            .contains("no table of metadata")
    );

    // Migrated: the record is there, with the default.
    let said = project.ok(&["metadata", "migrate", "Box"]);
    assert!(said.contains("added the fields more"), "{said}");
    assert_eq!(project.ok(&["show", "counted"]), "1\n");
    let listed = project.ok(&["annotations", "drawn_on"]);
    assert!(
        listed.contains("more=\"7\"") && listed.contains("note=\"a note\""),
        "{listed}"
    );
    assert!(!project.ok(&["metadata"]).contains("cannot be used"));

    // Put aside: it starts anew, and the old records are in the database.
    project.write(&boxes("kind: str = 'x'"));
    assert_eq!(project.run(&["reload"]).0, 3);
    assert!(project.ok(&["metadata"]).contains("cannot be used"));
    let said = project.ok(&["metadata", "archive", "Box"]);
    assert!(said.contains("@archived@"), "{said}");
    assert_eq!(project.ok(&["show", "counted"]), "0\n");
    assert!(
        project
            .ok(&["metadata"])
            .contains("Box: kept by all values; many per key, rectangle; 0 saved")
    );
    let connection = rusqlite::Connection::open(database).unwrap();
    let old: i64 = connection
        .query_row(
            "SELECT count(*) FROM sqlite_master WHERE name LIKE '%@archived@%' AND name NOT LIKE '%draft%'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(old, 1);
    let archived: String = connection
        .query_row(
            "SELECT name FROM sqlite_master WHERE name LIKE '%@archived@%' AND name NOT LIKE '%draft%'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    drop(connection);

    // The database lists them; what users entered is only deleted once put aside.
    let listed = project.ok(&["database"]);
    assert!(
        listed.contains("Archived metadata:")
            && listed.contains(&format!("  {table}: 0 rows; in use")),
        "{listed}"
    );
    assert!(
        listed.contains(&format!("{archived}: 1 rows; not used")),
        "{listed}"
    );
    let (code, _, error) = project.run(&["database", "drop", &table]);
    assert_ne!(code, 0);
    assert!(error.contains("not deleted"), "{error}");
    let said = project.ok(&["database", "drop", &archived]);
    assert!(said.contains("deleted"), "{said}");
    assert!(!project.ok(&["database"]).contains(&archived));
}

/// What a server answers a `GET` with.
fn get(url: &str, path: &str) -> String {
    use std::io::{Read, Write};
    let address = url.trim().strip_prefix("http://").unwrap();
    let mut stream = std::net::TcpStream::connect(address).unwrap();
    write!(
        stream,
        "GET {path} HTTP/1.1\r\nHost: {address}\r\nConnection: close\r\n\r\n"
    )
    .unwrap();
    let mut answer = String::new();
    stream.read_to_string(&mut answer).unwrap();
    answer
}

#[test]
fn a_headless_session_serves_the_web_ui_too() {
    let project = Project::new();
    project.ok(&["start", "model.py"]);
    let url = project.ok(&["web", "--attach", "--port", "0"]);
    assert!(url.starts_with("http://127.0.0.1:"), "{url}");
    // Once is enough.
    assert_eq!(project.ok(&["web", "--attach", "model.py"]), url);

    project.ok(&["set", "scale=7"]);
    let state = get(&url, "/state.json");
    assert!(state.contains("\"computes_browser_nodes\":true"), "{state}");
    assert!(state.contains("\"text\":\"7\""), "{state}");
    project.ok(&["stop"]);
}

const PIPELINES: &str = r#"
import gi
gi.require_version("Gst", "1.0")
from gi.repository import Gst
Gst.init(None)

import plexure
from plexure.ext import gstreamer

@plexure.node()
def refused() -> Gst.Pipeline:
    # Linked while they accept anything, which they stop doing after.
    pipeline = Gst.Pipeline.new("refused")
    names = [("videotestsrc", "source"), ("capsfilter", "first"),
             ("capsfilter", "second"), ("fakesink", "sink")]
    elements = [Gst.ElementFactory.make(factory, name) for factory, name in names]
    for element in elements:
        pipeline.add(element)
    for one, other in zip(elements, elements[1:]):
        one.link(other)
    source, first, second, sink = elements
    first.set_property("caps", Gst.Caps.from_string("video/x-raw,format=I420"))
    second.set_property("caps", Gst.Caps.from_string("video/x-raw,format=RGBA"))
    return pipeline

@plexure.node()
@gstreamer.pipeline()
def mistyped() -> str:
    return "videotestsrc ! vidoeconvert ! fakesink"
"#;

/// Whether the worker's Python has GStreamer, which the plain cargo check has not.
fn has_gstreamer() -> bool {
    std::process::Command::new("python3")
        .args(["-c", "import gi; gi.require_version('Gst', '1.0')"])
        .envs(python_path())
        .output()
        .is_ok_and(|o| o.status.success())
}

#[test]
fn pipelines_are_told_in_words() {
    if !has_gstreamer() {
        return;
    }
    let project = Project::new();
    project.write(PIPELINES);
    project.ok(&["start", "model.py"]);

    // What is wrong with a description is told without a pipeline.
    let shown = project.ok(&["show", "mistyped"]);
    assert!(
        shown.contains("error: there is no element 'vidoeconvert'"),
        "{shown}"
    );
    assert!(shown.contains("did you mean videoconvert"), "{shown}");

    // Where the caps of two pads are at odds, before and without playing.
    let shown = project.ok(&["show", "refused"]);
    assert!(
        shown.contains("negotiation fails at first.src -> second.sink"),
        "{shown}"
    );
    assert!(shown.contains("differ in format"), "{shown}");
    assert!(
        shown.contains("not started") || shown.contains("NO COMMON CAPS"),
        "{shown}"
    );

    // Played, it says what the elements say, and is stopped again.
    let shown = project.ok(&["show", "refused", "-o", "play=5"]);
    assert!(shown.contains("error from"), "{shown}");
    assert!(shown.contains("not-negotiated"), "{shown}");
    let shown = project.ok(&["show", "refused", "-o", "element=first"]);
    assert!(
        shown.contains("pads:") && shown.contains("pad templates:"),
        "{shown}"
    );
    assert!(shown.contains("pipeline of 4 elements, null"), "{shown}");

    project.ok(&["stop"]);
}

#[test]
fn jobs_of_the_code_are_marked_and_run_paused_and_stopped_from_the_command_line() {
    let project = Project::new();
    project.write(
        "import plexure\n\
         from plexure import Parameter, bind, node\n\
         scale = Parameter[float]('scale', min=0, max=10)\n\
         @node(cache=True)\n@bind(factor=scale)\n\
         def total(factor: float, count: int = 3) -> float:\n    return factor * count\n\
         plexure.job('totals', targets=[total], axes={scale: plexure.Range(0, 1, 0.5)})\n",
    );
    let database = project.dir.join("jobs.sqlite3");
    let database = database.to_str().unwrap();
    project.ok(&["start", "model.py", "--database", database]);
    // Listed, marked, and waiting to be started.
    let listed = project.ok(&["job"]);
    assert!(listed.contains("job 1 (once, from the code, not started)"), "{listed}");
    assert!(listed.contains("totals: 0/3 done"), "{listed}");
    let json = project.ok(&["job", "--json"]);
    assert!(json.contains("\"from_code\": true"), "{json}");
    // Paused before it runs, it starts no combination.
    project.ok(&["job", "pause", "1"]);
    let started = project.ok(&["job", "run", "1"]);
    assert!(started.contains("job 1 (once, from the code"), "{started}");
    let deadline = Instant::now() + Duration::from_secs(30);
    loop {
        let listed = project.ok(&["job"]);
        if listed.contains("finished") {
            assert!(listed.contains("3/3 done, 0 failed"), "{listed}");
            break;
        }
        assert!(Instant::now() < deadline, "{listed}");
        std::thread::sleep(Duration::from_millis(50));
    }
    let again = project.ok(&["job", "run", "1"]);
    assert!(again.contains("job 1"), "{again}");
    project.ok(&["job", "pause", "1"]);
    project.ok(&["job", "resume", "1"]);
    // Ending it stops it only: the file has it.
    let stopped = project.ok(&["job", "--cancel", "1"]);
    assert!(stopped.contains("job 1 (once, from the code, not started)"), "{stopped}");
    for command in ["run", "pause", "resume"] {
        let (code, _, stderr) = project.run(&["job", command, "9"]);
        assert_eq!(code, 1);
        assert!(stderr.contains("no job 9"), "{command}: {stderr}");
    }
    project.ok(&["stop"]);
}

#[test]
fn jobs_are_started_listed_and_cancelled_from_the_command_line() {
    let project = Project::new();
    project.write(
        "from plexure import Parameter, bind, node\n\
         scale = Parameter[float]('scale', min=0, max=10)\n\
         @node(cache=True)\n@bind(factor=scale)\n\
         def total(factor: float, count: int = 3) -> float:\n    return factor * count\n\
         @node(confirm=True)\n\
         def risky(x: int) -> int:\n    return x\n\
         @node(cache=True)\n@bind(value=risky)\n\
         def kept(value: int) -> int:\n    return value\n",
    );
    let database = project.dir.join("jobs.sqlite3");
    let database = database.to_str().unwrap();
    project.ok(&["start", "model.py", "--database", database]);
    assert_eq!(project.ok(&["job"]), "no jobs\n");
    // The old name of the command still works.
    assert_eq!(project.ok(&["sweep"]), "no jobs\n");
    let started = project.ok(&["job", "total", "scale=0:1:0.5", "total.count=1,2"]);
    assert!(started.contains("job 1 (once"), "{started}");
    let deadline = Instant::now() + Duration::from_secs(30);
    loop {
        let listed = project.ok(&["job"]);
        if listed.contains("finished") {
            assert!(listed.contains("6/6 done, 0 failed"), "{listed}");
            break;
        }
        assert!(Instant::now() < deadline, "{listed}");
        std::thread::sleep(Duration::from_millis(50));
    }
    // The session's values are as they were.
    assert!(project.ok(&["status"]).contains("scale: float is unset"));

    // What refuses a value, what needs confirming, and too many.
    let (code, _, stderr) = project.run(&["job", "total", "scale=5,20"]);
    assert_eq!(code, 1);
    assert!(stderr.contains("scale: `20` is not at most"), "{stderr}");
    let (code, _, stderr) = project.run(&["job", "kept", "risky.x=1,2"]);
    assert_eq!(code, 1);
    assert!(stderr.contains("`risky`"), "{stderr}");
    let (code, _, stderr) = project.run(&["job", "total", "total.count=0:2000:1"]);
    assert_eq!(code, 1);
    assert!(stderr.contains("--yes"), "{stderr}");

    let confirmed = project.ok(&[
        "job",
        "kept",
        "risky.x=1,2",
        "--confirm",
        "risky",
        "--json",
    ]);
    assert!(confirmed.contains("\"automatic\": false"), "{confirmed}");
    let cancelled = project.ok(&["job", "--cancel", "1"]);
    assert!(!cancelled.contains("job 1 "), "{cancelled}");
    let (code, _, stderr) = project.run(&["job", "--cancel", "7"]);
    assert_eq!(code, 1);
    assert!(stderr.contains("no job 7"), "{stderr}");
    // Files waiting to be overwritten are confirmed or discarded by job and path.
    for what in ["confirm", "discard"] {
        let (code, _, stderr) = project.run(&["job", what, "2", "a/b.png"]);
        assert_eq!(code, 1);
        assert!(stderr.contains("job 2 has no such file waiting"), "{what}: {stderr}");
    }

    // Saved, a job is an automatic one, in the database: a new session has it.
    let saved = project.ok(&["job", "total", "total.count=1,2", "--save"]);
    assert!(saved.contains("(automatic"), "{saved}");
    project.ok(&["stop"]);
    project.ok(&["start", "model.py", "--database", database]);
    let listed = project.ok(&["job"]);
    assert!(listed.contains("(automatic"), "{listed}");
    let id = listed.strip_prefix("job ").unwrap().split(' ').next().unwrap();
    project.ok(&["job", "--cancel", id]);
    project.ok(&["stop"]);
    project.ok(&["start", "model.py", "--database", database]);
    assert_eq!(project.ok(&["job"]), "no jobs\n");

    // In a scope, which is made if it is missing and cannot be deleted meanwhile.
    let (code, _, stderr) = project.run(&["job", "nothing", "--scope", "/Never"]);
    assert_eq!(code, 1, "{stderr}");
    assert!(!project.ok(&["scope"]).contains("/Never"));
    let saved = project.ok(&["job", "total", "total.count=1,2", "--scope", "Sweep", "--save"]);
    assert!(saved.contains("in Sweep"), "{saved}");
    assert!(project.ok(&["scope"]).contains("Sweep"));
    let (code, _, stderr) = project.run(&["scope", "delete", "Sweep"]);
    assert_eq!(code, 1);
    assert!(stderr.contains("used by the jobs `total`"), "{stderr}");
    project.ok(&["job", "--cancel", "1"]);
    assert!(!project.ok(&["scope", "delete", "Sweep"]).contains("Sweep"));
}
