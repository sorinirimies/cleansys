//! Machines and controllers over church-actor's in-memory network: what the fleet promises,
//! with frames lost and repeated, several controllers and a stranger without the key.
#![allow(clippy::unwrap_used, reason = "test helpers: a failure should panic")]

use std::sync::{Arc, Mutex};
use std::time::Duration;

use church_actor::{Authenticated, MemoryNetwork, NodeId};
use cleansys_core::Risk;
use cleansys_fleet::agent::{Policy, Runner};
use cleansys_fleet::fleet::{Fleet, Reached, serve};
use cleansys_fleet::protocol::{Answer, Ask, CleanerReport, Selection};

const KEY: &[u8] = b"a test key of at least thirty-two bytes!";
const WAIT: Duration = Duration::from_secs(10);

/// A machine's engine that only counts what it is asked to run.
#[derive(Default)]
struct Fake {
    cleans: Mutex<u32>,
    scans: Mutex<u32>,
    /// Runs going on right now, and the most there ever were.
    busy: Mutex<(u32, u32)>,
}

impl Runner for Fake {
    fn run(&self, _: &Selection, _: Risk, dry_run: bool) -> anyhow::Result<Vec<CleanerReport>> {
        *if dry_run { &self.scans } else { &self.cleans }
            .lock()
            .unwrap() += 1;
        {
            let mut b = self.busy.lock().unwrap();
            b.0 += 1;
            b.1 = b.1.max(b.0);
        }
        // A clean takes a moment: a second controller must wait for the first.
        std::thread::sleep(Duration::from_millis(30));
        self.busy.lock().unwrap().0 -= 1;
        Ok(vec![CleanerReport {
            id: "dev-cargo".into(),
            name: "Cargo".into(),
            bytes: 1000,
            status: "ok".into(),
        }])
    }
    fn disk(&self) -> (u64, u64) {
        (500, 100)
    }
}

fn policy(name: &str, clean_by: &[&str]) -> Policy {
    Policy {
        cleaners: clean_by.iter().map(|n| NodeId::new(n)).collect(),
        allow_clean: !clean_by.is_empty(),
        ..Policy::read_only(name)
    }
}

/// Transport of node `name` on `net`, signed with `key`.
fn t(net: &MemoryNetwork, name: &str, key: &[u8]) -> Authenticated<church_actor::MemoryTransport> {
    let id = NodeId::new(name);
    Authenticated::new(net.endpoint(&id), &id, key)
}

fn ids(names: &[&str]) -> Vec<NodeId> {
    names.iter().map(|n| NodeId::new(n)).collect()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_controller_scans_and_cleans_every_machine_it_may() {
    let net = MemoryNetwork::new();
    let (laptop, desk) = (Arc::new(Fake::default()), Arc::new(Fake::default()));
    let _a = serve(
        t(&net, "laptop", KEY),
        policy("laptop", &["boss"]),
        laptop.clone(),
    );
    let _b = serve(t(&net, "desk", KEY), policy("desk", &[]), desk.clone());
    let boss = Fleet::new("boss", t(&net, "boss", KEY), ids(&["laptop", "desk"]));

    let hello = boss.ask_all(Ask::Hello, WAIT).await;
    assert_eq!(hello.len(), 2);
    match &hello[0].1 {
        Reached::Answered(Answer::Hello(m)) => {
            assert_eq!(m.name, "laptop");
            assert!(m.allow_clean && m.cleaners == ["boss"]);
            assert_eq!(m.disk_free, 100);
        }
        other => panic!("{other:?}"),
    }

    let scans = boss
        .ask_all(
            Ask::Scan {
                selection: Selection::recommended(),
            },
            WAIT,
        )
        .await;
    for (_, r) in &scans {
        assert!(
            matches!(r, Reached::Answered(Answer::Report(rep)) if rep.dry_run && rep.bytes() == 1000),
            "{r:?}"
        );
    }

    let cleans = boss
        .ask_all(
            Ask::Clean {
                selection: Selection::recommended(),
            },
            WAIT,
        )
        .await;
    assert!(matches!(&cleans[0].1, Reached::Answered(Answer::Report(r)) if !r.dry_run));
    assert_eq!(cleans[1].1, Reached::Denied, "desk never allowed cleaning");
    assert_eq!(*laptop.cleans.lock().unwrap(), 1);
    assert_eq!(
        *desk.cleans.lock().unwrap(),
        0,
        "a denied clean never reaches the engine"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn lost_and_repeated_frames_never_run_a_clean_twice() {
    let net = MemoryNetwork::new();
    let laptop = Arc::new(Fake::default());
    let _a = serve(
        t(&net, "laptop", KEY),
        policy("laptop", &["boss"]),
        laptop.clone(),
    );
    let boss = Fleet::new("boss", t(&net, "boss", KEY), ids(&["laptop"]));
    net.drop_next(1);
    net.duplicate_next(3);
    let r = boss
        .ask_all(
            Ask::Clean {
                selection: Selection::recommended(),
            },
            WAIT,
        )
        .await;
    assert!(
        matches!(&r[0].1, Reached::Answered(Answer::Report(_))),
        "{r:?}"
    );
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(
        *laptop.cleans.lock().unwrap(),
        1,
        "asked once although resent"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn two_controllers_at_once_are_served_one_after_the_other() {
    let net = MemoryNetwork::new();
    let laptop = Arc::new(Fake::default());
    let _a = serve(
        t(&net, "laptop", KEY),
        policy("laptop", &["boss", "phone"]),
        laptop.clone(),
    );
    let boss = Fleet::new("boss", t(&net, "boss", KEY), ids(&["laptop"]));
    let phone = Fleet::new("phone", t(&net, "phone", KEY), ids(&["laptop"]));
    let clean = || Ask::Clean {
        selection: Selection::recommended(),
    };
    let (a, b) = tokio::join!(boss.ask_all(clean(), WAIT), phone.ask_all(clean(), WAIT));
    assert!(matches!(&a[0].1, Reached::Answered(Answer::Report(_))));
    assert!(matches!(&b[0].1, Reached::Answered(Answer::Report(_))));
    assert_eq!(*laptop.cleans.lock().unwrap(), 2);
    assert_eq!(
        laptop.busy.lock().unwrap().1,
        1,
        "never two runs at once on one machine"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn without_the_key_a_node_cannot_even_ask() {
    let net = MemoryNetwork::new();
    let laptop = Arc::new(Fake::default());
    let _a = serve(
        t(&net, "laptop", KEY),
        policy("laptop", &["boss"]),
        laptop.clone(),
    );
    // The stranger even calls itself `boss`: without the key that buys nothing.
    let stranger = Fleet::new(
        "boss",
        t(&net, "boss", b"another key, also thirty-two bytes long"),
        ids(&["laptop"]),
    );
    let r = stranger
        .ask_all(
            Ask::Clean {
                selection: Selection::recommended(),
            },
            Duration::from_secs(2),
        )
        .await;
    assert!(matches!(&r[0].1, Reached::Unreachable(_)), "{r:?}");
    assert_eq!(*laptop.cleans.lock().unwrap(), 0);
    assert_eq!(*laptop.scans.lock().unwrap(), 0);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_machine_that_is_off_is_reported_not_waited_for_forever() {
    let net = MemoryNetwork::new();
    let boss = Fleet::new("boss", t(&net, "boss", KEY), ids(&["gone"]));
    let r = boss.ask_all(Ask::Hello, Duration::from_millis(500)).await;
    assert!(matches!(&r[0].1, Reached::Unreachable(_)), "{r:?}");
}

/// What a restarted agent remembers is church-actor's promise (its `dedupe_store` tests
/// replay the same frames into a restarted node). Here: the agent really keeps that memory
/// in the file, written when it answers.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn an_agent_keeps_its_memory_of_answered_questions_in_a_file() {
    let dir = tempfile::tempdir().unwrap();
    let seen = dir.path().join("seen.bin");
    let net = MemoryNetwork::new();
    let laptop = Arc::new(Fake::default());
    let _agent = cleansys_fleet::fleet::serve_with(
        t(&net, "laptop", KEY),
        policy("laptop", &["boss"]),
        laptop.clone(),
        Some(seen.clone()),
    );
    let boss = Fleet::new("boss", t(&net, "boss", KEY), ids(&["laptop"]));
    assert!(!seen.exists());
    let r = boss
        .ask_all(
            Ask::Clean {
                selection: Selection::recommended(),
            },
            WAIT,
        )
        .await;
    assert!(
        matches!(&r[0].1, Reached::Answered(Answer::Report(_))),
        "{r:?}"
    );
    let first = std::fs::read(&seen).expect("written when the question was taken");
    assert!(!first.is_empty());
    boss.ask_all(Ask::Hello, WAIT).await;
    assert_ne!(
        std::fs::read(&seen).unwrap(),
        first,
        "updated with every question"
    );
}
