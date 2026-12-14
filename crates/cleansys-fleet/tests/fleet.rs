//! Machines and controllers over church-actor's in-memory network: what the fleet promises,
//! with frames lost and repeated, several controllers and strangers (another identity, even
//! one that claims a trusted name).
#![allow(clippy::unwrap_used, reason = "test helpers: a failure should panic")]

use std::sync::{Arc, Mutex};
use std::time::Duration;

use church_actor::{Identity, MemoryNetwork, MemoryTransport, NodeId, Sealed};
use cleansys_core::Risk;
use cleansys_fleet::agent::{Policy, Runner};
use cleansys_fleet::fleet::{Fleet, Reached, serve};
use cleansys_fleet::identity::{Peers, secure};
use cleansys_fleet::protocol::{Answer, Ask, CleanerReport, Selection};

const NAMES: [&str; 5] = ["laptop", "desk", "boss", "phone", "gone"];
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

/// One identity per machine, made once (a key exchange is not free).
fn identity(name: &str) -> Identity {
    static ALL: std::sync::OnceLock<Vec<[u8; 96]>> = std::sync::OnceLock::new();
    let all = ALL.get_or_init(|| {
        NAMES
            .iter()
            .map(|_| Identity::generate().secret_bytes())
            .collect()
    });
    let at = NAMES.iter().position(|n| *n == name).unwrap();
    Identity::from_secret_bytes(&all[at])
}

/// Every machine trusts every other (their real identities).
fn everyone() -> Peers {
    let mut p = Peers::default();
    for n in NAMES {
        p.trust(n, identity(n).public()).unwrap();
    }
    p
}

type Sealed_ = Arc<Sealed<MemoryTransport>>;

/// The sealed transport of machine `name` on `net`.
fn t(net: &MemoryNetwork, name: &str) -> Sealed_ {
    secure(
        net.endpoint(&NodeId::new(name)),
        name,
        identity(name),
        &everyone(),
        None,
    )
    .unwrap()
}

/// A stranger: some other identity, **calling itself** `name`, trusting the real machines.
fn stranger(net: &MemoryNetwork, name: &str) -> Sealed_ {
    secure(
        net.endpoint(&NodeId::new(name)),
        name,
        Identity::generate(),
        &everyone(),
        None,
    )
    .unwrap()
}

fn ids(names: &[&str]) -> Vec<NodeId> {
    names.iter().map(|n| NodeId::new(n)).collect()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_controller_scans_and_cleans_every_machine_it_may() {
    let net = MemoryNetwork::new();
    let (laptop, desk) = (Arc::new(Fake::default()), Arc::new(Fake::default()));
    let _a = serve(
        t(&net, "laptop"),
        policy("laptop", &["boss"]),
        laptop.clone(),
    );
    let _b = serve(t(&net, "desk"), policy("desk", &[]), desk.clone());
    let boss = Fleet::new("boss", t(&net, "boss"), ids(&["laptop", "desk"]));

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
        t(&net, "laptop"),
        policy("laptop", &["boss"]),
        laptop.clone(),
    );
    let boss = Fleet::new("boss", t(&net, "boss"), ids(&["laptop"]));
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
        t(&net, "laptop"),
        policy("laptop", &["boss", "phone"]),
        laptop.clone(),
    );
    let boss = Fleet::new("boss", t(&net, "boss"), ids(&["laptop"]));
    let phone = Fleet::new("phone", t(&net, "phone"), ids(&["laptop"]));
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
async fn a_stranger_cannot_ask_even_under_the_name_of_a_trusted_controller() {
    let net = MemoryNetwork::new();
    let laptop = Arc::new(Fake::default());
    let _a = serve(
        t(&net, "laptop"),
        policy("laptop", &["boss"]),
        laptop.clone(),
    );
    // The stranger calls itself `boss`, the very controller that may clean: it holds some
    // other identity, so the laptop drops everything it sends.
    let imposter = Fleet::new("boss", stranger(&net, "boss"), ids(&["laptop"]));
    for ask in [
        Ask::Hello,
        Ask::Clean {
            selection: Selection::recommended(),
        },
    ] {
        let r = imposter.ask_all(ask, Duration::from_secs(2)).await;
        assert!(matches!(&r[0].1, Reached::Unreachable(_)), "{r:?}");
    }
    assert_eq!(*laptop.cleans.lock().unwrap(), 0);
    assert_eq!(*laptop.scans.lock().unwrap(), 0);
    // The real boss is heard.
    let boss = Fleet::new("boss", t(&net, "boss"), ids(&["laptop"]));
    let r = boss.ask_all(Ask::Hello, WAIT).await;
    assert!(
        matches!(&r[0].1, Reached::Answered(Answer::Hello(_))),
        "{r:?}"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_machine_trusts_only_the_machines_it_was_told_about() {
    let net = MemoryNetwork::new();
    let laptop = Arc::new(Fake::default());
    // The laptop was told about `boss` only: `phone` is a real fleet machine, but not trusted here.
    let mut only_boss = Peers::default();
    only_boss.trust("boss", identity("boss").public()).unwrap();
    let id = NodeId::new("laptop");
    let sealed = secure(
        net.endpoint(&id),
        "laptop",
        identity("laptop"),
        &only_boss,
        None,
    )
    .unwrap();
    let _a = serve(sealed, policy("laptop", &["boss", "phone"]), laptop.clone());
    let phone = Fleet::new("phone", t(&net, "phone"), ids(&["laptop"]));
    let r = phone.ask_all(Ask::Hello, Duration::from_secs(2)).await;
    assert!(
        matches!(&r[0].1, Reached::Unreachable(_)),
        "naming it a controller is not enough: {r:?}"
    );
    let boss = Fleet::new("boss", t(&net, "boss"), ids(&["laptop"]));
    assert!(matches!(
        &boss.ask_all(Ask::Hello, WAIT).await[0].1,
        Reached::Answered(_)
    ));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_machine_that_is_off_is_reported_not_waited_for_forever() {
    let net = MemoryNetwork::new();
    let boss = Fleet::new("boss", t(&net, "boss"), ids(&["gone"]));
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
    let agent = cleansys_fleet::fleet::serve_with(
        t(&net, "laptop"),
        policy("laptop", &["boss"]),
        laptop.clone(),
        &seen,
    )
    .unwrap();
    let boss = Fleet::new("boss", t(&net, "boss"), ids(&["laptop"]));
    // Opened (and so created, or failing, or repaired) when the agent starts, not at the first
    // question: a bad path is known at once.
    assert!(seen.exists());
    let empty = std::fs::metadata(&seen).unwrap().len();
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
    let first = std::fs::metadata(&seen).unwrap().len();
    assert!(first > empty, "written when the question was taken");
    boss.ask_all(Ask::Hello, WAIT).await;
    assert!(
        std::fs::metadata(&seen).unwrap().len() > first,
        "updated with every question"
    );
    // A crash can tear the last record: the agent starts anyway (the torn bit is cut off).
    drop(agent);
    let len = std::fs::metadata(&seen).unwrap().len();
    let f = std::fs::OpenOptions::new().write(true).open(&seen).unwrap();
    f.set_len(len - 3).unwrap();
    drop(f);
    let net2 = MemoryNetwork::new();
    let again = cleansys_fleet::fleet::serve_with(
        t(&net2, "laptop"),
        policy("laptop", &[]),
        Arc::new(Fake::default()),
        &seen,
    );
    assert!(again.is_ok(), "a torn last record is repaired");
}

/// Wait (bounded) until `monitor` says `want`.
async fn until(monitor: &mut church_actor::Monitor, want: church_actor::PeerState) {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(20);
    while monitor.state() != want {
        assert!(
            tokio::time::Instant::now() < deadline,
            "never became {want:?}, stuck at {:?}",
            monitor.state()
        );
        let _ = tokio::time::timeout(Duration::from_millis(200), monitor.changed()).await;
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn watching_machines_reports_up_down_and_up_again() {
    let net = MemoryNetwork::new();
    let boss = Fleet::new("boss", t(&net, "boss"), ids(&["laptop", "gone"]));
    let config = church_actor::MonitorConfig {
        interval: Duration::from_millis(200),
        timeout: Duration::from_millis(60),
        down_after: 2,
    };
    let mut monitors = boss.watch(config);
    let (_, mut gone) = monitors.pop().unwrap();
    let (_, mut laptop) = monitors.pop().unwrap();

    // A machine that was never there goes down; the laptop is not running yet either.
    until(&mut gone, church_actor::PeerState::Down).await;
    until(&mut laptop, church_actor::PeerState::Down).await;

    // It starts: up. Probes are sealed like everything else, so this also shows that a
    // trusted machine answers them.
    let agent = serve(
        t(&net, "laptop"),
        policy("laptop", &[]),
        Arc::new(Fake::default()),
    );
    until(&mut laptop, church_actor::PeerState::Up).await;
    assert_eq!(
        gone.state(),
        church_actor::PeerState::Down,
        "the others are unaffected"
    );

    // It stops (switched off): down again, and back up when it returns.
    drop(agent);
    until(&mut laptop, church_actor::PeerState::Down).await;
    let _again = serve(
        t(&net, "laptop"),
        policy("laptop", &[]),
        Arc::new(Fake::default()),
    );
    until(&mut laptop, church_actor::PeerState::Up).await;
}
