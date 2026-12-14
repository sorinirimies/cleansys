//! Machines and controllers over church-actor's in-memory network: what the fleet promises,
//! with frames lost and repeated, several controllers and strangers (another identity, even
//! one that claims a trusted name).
#![allow(clippy::unwrap_used, reason = "test helpers: a failure should panic")]

use std::sync::Arc;
use std::time::Duration;

use church_actor::{MemoryNetwork, NodeId};
use cleansys_fleet::fleet::{Fleet, Reached, serve};
use cleansys_fleet::identity::{Peers, secure};
use cleansys_fleet::protocol::{Answer, Ask, Selection};

mod common;
use common::{Fake, WAIT, identity, ids, policy, stranger, t};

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
        let r = imposter.ask_all(ask, Duration::from_millis(700)).await;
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
    let r = phone.ask_all(Ask::Hello, Duration::from_millis(700)).await;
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

/// The promise the whole fleet leans on, with a **real restart in the middle**: the agent ran a
/// clean, its acknowledgement never reached the controller, the agent restarted, and the
/// controller sent the same question again. With the answered-questions file the new life
/// knows it already ran it. (Plain transport: a sealed session does not survive a restart
/// without its saved channel state, which would hide what is being tested here.)
async fn restart_mid_clean(with_file: bool) -> u32 {
    let dir = tempfile::tempdir().unwrap();
    let seen = dir.path().join("seen.log");
    let net = MemoryNetwork::new();
    let laptop = Arc::new(Fake::default());
    let start = |net: &MemoryNetwork| {
        if with_file {
            cleansys_fleet::fleet::serve_with(
                net.endpoint(&NodeId::new("laptop")),
                policy("laptop", &["boss"]),
                laptop.clone(),
                &seen,
            )
            .unwrap()
        } else {
            serve(
                net.endpoint(&NodeId::new("laptop")),
                policy("laptop", &["boss"]),
                laptop.clone(),
            )
        }
    };
    let first = start(&net);
    let boss = Fleet::new("boss", net.endpoint(&NodeId::new("boss")), ids(&["laptop"]));
    // Every acknowledgement is lost: the controller keeps resending.
    net.drop_next_acks(1_000_000);
    let ask = tokio::spawn(async move {
        boss.ask_all(
            Ask::Clean {
                selection: Selection::recommended(),
            },
            Duration::from_millis(1200),
        )
        .await
    });
    for _ in 0..500 {
        if *laptop.cleans.lock().unwrap() >= 1 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert_eq!(*laptop.cleans.lock().unwrap(), 1, "the first life ran it");
    // The machine restarts; the network recovers; the controller's resend arrives.
    drop(first);
    let _second = start(&net);
    net.drop_next_acks(0);
    // The report of that clean is lost with the old life (the deduplicated resend gets no second
    // answer): the controller times out and must scan to learn what happened. What matters is
    // that the clean itself did not run again.
    let _ = ask.await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    *laptop.cleans.lock().unwrap()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_clean_is_not_run_again_by_an_agent_that_restarted_before_the_controller_heard() {
    assert_eq!(
        restart_mid_clean(true).await,
        1,
        "remembered across the restart"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn without_the_answered_questions_file_the_same_restart_runs_the_clean_twice() {
    // The negative control: it shows the test above can fail, and so what the file buys.
    assert_eq!(restart_mid_clean(false).await, 2);
}
