//! Files which runs say they read (`plexure.track_file`).

use super::*;

/// The disk: what there is at each path.
#[derive(Clone, Debug, Default)]
struct Disk(Arc<Mutex<Files>>);

impl Disk {
    fn write(&self, stamp: &str) {
        let mut files = self.0.lock().unwrap();
        files.insert("/f".into(), Some(stamp.into()));
    }

    /// What a run says which reads the file now.
    fn read(&self) -> Files {
        let files = self.0.lock().unwrap();
        let stamp = files.get("/f").cloned().flatten();
        Files::from([("/f".into(), stamp)])
    }
}

impl FileStamps for Disk {
    fn stamp(&self, path: &str) -> Option<String> {
        self.0.lock().unwrap().get(path).cloned().flatten()
    }
}

fn reading(disk: &Disk, text: &str) -> Output {
    Output {
        files: disk.read(),
        ..output(text)
    }
}

/// `first(x)`, which reads the file, and `second(first)`.
fn of(graph: Graph, disk: &Disk) -> Engine {
    let mut e = Engine::default();
    e.set_file_stamps(Box::new(disk.clone()));
    e.set_graph(graph);
    e
}

/// Computes both nodes, the first one reading the file.
fn compute(e: &mut Engine, disk: &Disk) {
    let first = runs(e);
    assert_eq!(first[0].1, 0);
    e.done(first[0].0, reading(disk, "first"));
    let second = runs(e);
    assert_eq!(second[0].1, 1);
    e.done(second[0].0, output("second"));
}

#[test]
fn a_file_which_was_read_computes_all_which_came_of_it_again() {
    let disk = Disk::default();
    disk.write("1");
    let mut e = of(chain(Some(0), true), &disk);
    set(&mut e, "1");
    compute(&mut e, &disk);
    assert!(!e.check_files());
    assert!(runs(&mut e).is_empty());

    disk.write("2");
    assert!(e.check_files());
    // Not from what is kept of them.
    compute(&mut e, &disk);
    assert!(!e.check_files());

    // What is kept is found by the values, while the file is as it was.
    set(&mut e, "3");
    compute(&mut e, &disk);
    set(&mut e, "1");
    assert!(runs(&mut e).is_empty());
    assert!(results(&e).iter().flatten().all(|r| r.0 == Origin::Cache));
    disk.write("3");
    e.check_files();
    compute(&mut e, &disk);
    set(&mut e, "3");
    compute(&mut e, &disk);
}

#[test]
fn a_kept_result_has_the_files_of_what_it_was_computed_from() {
    // Only the second one is kept, which reads nothing itself.
    let disk = Disk::default();
    disk.write("1");
    let mut e = of(chain(None, true), &disk);
    set(&mut e, "1");
    compute(&mut e, &disk);
    set(&mut e, "2");
    compute(&mut e, &disk);
    disk.write("2");
    set(&mut e, "1");
    e.check_files();
    let first = runs(&mut e);
    assert_eq!(first.last().unwrap().1, 0);
    assert_eq!(results(&e)[1], None);
    e.done(first.last().unwrap().0, reading(&disk, "first"));
    assert_eq!(runs(&mut e).len(), 1);
}

#[test]
fn a_file_which_was_missing_computes_what_failed_again() {
    let disk = Disk::default();
    let mut e = of(chain(None, false), &disk);
    set(&mut e, "1");
    let run = runs(&mut e)[0].0;
    e.failed(
        run,
        Failure {
            files: disk.read(),
            ..failure()
        },
    );
    assert!(matches!(e.node_states()[0], NodeState::Failed { .. }));
    assert!(!e.check_files());
    disk.write("1");
    assert!(e.check_files());
    compute(&mut e, &disk);
}

#[test]
fn a_file_changed_during_the_run_which_read_it_is_read_again_a_few_times() {
    let disk = Disk::default();
    disk.write("0");
    let mut e = of(chain(Some(0), false), &disk);
    set(&mut e, "1");
    for n in 1..=2 {
        let run = runs(&mut e)[0].0;
        let read = reading(&disk, "first");
        disk.write(&n.to_string());
        e.check_files();
        e.done(run, read);
        assert_eq!(results(&e)[0], None);
    }
    let run = runs(&mut e)[0].0;
    let read = reading(&disk, "first");
    disk.write("3");
    e.check_files();
    e.done(run, read);
    assert!(results(&e)[0].is_some());
    assert!(e.warnings()[&NodeId(0)].contains("keeps changing"));
}

#[test]
fn what_acts_does_not_act_again_for_a_file() {
    let disk = Disk::default();
    disk.write("1");
    let mut g = chain(Some(0), false).to_builder();
    g.nodes[0].confirm = true;
    let mut e = of(g.build().unwrap(), &disk);
    set(&mut e, "1");
    let NodeState::Blocked { run, .. } = e.node_states()[0] else {
        panic!("{:?}", e.node_states());
    };
    e.confirm(run);
    compute(&mut e, &disk);
    disk.write("2");
    e.check_files();
    assert!(runs(&mut e).is_empty());

    // Nor because it failed.
    e.recompute(NodeId(0));
    let NodeState::Blocked { run, .. } = e.node_states()[0] else {
        panic!("{:?}", e.node_states());
    };
    e.confirm(run);
    let run = runs(&mut e)[0].0;
    let failure = Failure {
        files: disk.read(),
        ..failure()
    };
    disk.write("3");
    e.failed(run, failure);
    e.check_files();
    assert!(matches!(e.node_states()[0], NodeState::Failed { .. }));
}

#[test]
fn rows_of_an_automatic_version_say_their_files_and_others_do_not() {
    for (version, again) in [("auto", true), ("1", false)] {
        let fake = Fake::default();
        let disk = Disk::default();
        disk.write("1");
        let mut g = chain(None, false).to_builder();
        for node in &mut g.nodes {
            node.code = Some("c".into());
        }
        g.nodes[1].storage = Storage {
            persist: true,
            version: Some(version.into()),
            ..Storage::default()
        };
        let g = g.build().unwrap();
        let table = crate::database::table(&g, NodeId(1), "a.py").unwrap();
        assert_eq!(table.files, again);
        let mut e = Engine::default();
        e.set_file_stamps(Box::new(disk.clone()));
        e.set_database(Some(Database {
            annotations: Default::default(),
            disabled: Default::default(),
            results: Box::new(fake.clone()),
            tables: [(NodeId(1), Ok(table))].into(),
            mismatched: Default::default(),
            data: None,
        }));
        e.set_graph(g);
        set(&mut e, "1");
        let first = runs(&mut e);
        e.done(first[0].0, reading(&disk, "first"));
        let second = runs(&mut e);
        e.done(second[0].0, stored("1.0"));

        set(&mut e, "2");
        e.take_requests();
        set(&mut e, "1");
        let (run, _) = loaded(&mut e).expect("a stored result");
        e.done(run, output("1.0"));

        set(&mut e, "2");
        e.take_requests();
        disk.write("2");
        // Changed as the row is being loaded, and noticed after that.
        set(&mut e, "1");
        let (run, _) = loaded(&mut e).expect("a stored result");
        e.check_files();
        e.done(run, output("1.0"));
        assert_eq!(results(&e)[1].is_none(), again, "{version}");

        set(&mut e, "2");
        e.take_requests();
        set(&mut e, "1");
        assert_eq!(loaded(&mut e).is_none(), again, "{version}");
    }
}

#[test]
fn a_browser_goes_by_what_the_server_says_of_files() {
    let stamps = stamps::Stamps::default();
    let read = Files::from([("/f".into(), Some("1".into()))]);
    assert!(stamps.hold(&Files::new()));
    assert!(!stamps.hold(&read));
    let mut stamps = stamps;
    stamps.follow(read.clone());
    assert!(stamps.hold(&read));
    stamps.follow(Files::from([("/f".into(), Some("2".into()))]));
    assert!(!stamps.hold(&read));
}
