//! The controller every front-end uses, driven like a UI drives it: ask, then poll `snapshot()`.
#![allow(clippy::unwrap_used, reason = "test helpers: a failure should panic")]

mod common;

use std::sync::Arc;
use std::time::{Duration, Instant};

use church_actor::{MemoryNetwork, MonitorConfig, PeerState};
use cleansys_fleet::client::{Controller, Kind, Outcome, Snapshot};
use cleansys_fleet::fleet::serve;
use cleansys_fleet::protocol::Selection;
use common::{Fake, policy, t};

fn fast() -> MonitorConfig {
    MonitorConfig {
        interval: Duration::from_millis(150),
        timeout: Duration::from_millis(50),
        down_after: 2,
    }
}

fn names(n: &[&str]) -> Vec<String> {
    n.iter().map(|s| (*s).to_string()).collect()
}

/// Poll like a UI until `ok(snapshot)`.
fn until(c: &Controller, what: &str, ok: impl Fn(&Snapshot) -> bool) -> Snapshot {
    let deadline = Instant::now() + Duration::from_secs(30);
    loop {
        let s = c.snapshot();
        if ok(&s) {
            return s;
        }
        assert!(Instant::now() < deadline, "never: {what}: {s:?}");
        std::thread::sleep(Duration::from_millis(20));
    }
}

fn view<'a>(s: &'a Snapshot, name: &str) -> &'a cleansys_fleet::client::MachineView {
    s.machines.iter().find(|m| m.name == name).unwrap()
}

#[test]
fn machines_come_up_describe_themselves_and_go_down() {
    let net = MemoryNetwork::new();
    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .unwrap();
    let c =
        Controller::with_transport("boss", t(&net, "boss"), &names(&["laptop", "gone"]), fast())
            .unwrap();
    let s = c.snapshot();
    assert_eq!(s.machines.len(), 2);
    assert!(
        s.machines
            .iter()
            .all(|m| m.state == PeerState::Unknown || m.state == PeerState::Down)
    );

    // Nobody is there: `gone` stays down, the laptop too until its agent starts.
    until(&c, "both down", |s| {
        s.machines.iter().all(|m| m.state == PeerState::Down)
    });
    let agent = {
        let _g = rt.enter();
        serve(
            t(&net, "laptop"),
            policy("laptop", &["boss"]),
            Arc::new(Fake::default()),
        )
    };
    // Up, and it describes itself without being asked.
    let s = until(&c, "laptop up with its description", |s| {
        view(s, "laptop").state == PeerState::Up && view(s, "laptop").info.is_some()
    });
    let info = view(&s, "laptop").info.clone().unwrap();
    assert_eq!(
        (info.name.as_str(), info.disk_free, info.allow_clean),
        ("laptop", 100, true)
    );
    assert_eq!(view(&s, "gone").state, PeerState::Down);
    assert_eq!(s.up(), 1);

    drop(agent);
    until(&c, "laptop down again", |s| {
        view(s, "laptop").state == PeerState::Down
    });
}

#[test]
fn scan_and_clean_report_per_machine_and_never_run_twice_at_once() {
    let net = MemoryNetwork::new();
    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .unwrap();
    let (laptop, nas) = (Arc::new(Fake::default()), Arc::new(Fake::default()));
    let _a = {
        let _g = rt.enter();
        (
            serve(
                t(&net, "laptop"),
                policy("laptop", &["boss"]),
                laptop.clone(),
            ),
            serve(t(&net, "desk"), policy("desk", &[]), nas.clone()),
        )
    };
    let c =
        Controller::with_transport("boss", t(&net, "boss"), &names(&["laptop", "desk"]), fast())
            .unwrap();
    until(&c, "both up", |s| s.up() == 2);
    let all = names(&["laptop", "desk"]);

    // A refresh is a light background action: it never blocks the scan that follows at once.
    c.refresh(&all);
    assert!(!c.busy(), "a refresh marks nothing busy");
    assert_eq!(c.scan(&all, &Selection::recommended()), 2, "both asked");
    assert!(c.busy(), "marked busy at once, before any answer");
    assert_eq!(
        c.scan(&all, &Selection::recommended()),
        0,
        "busy machines are skipped, and it says so"
    );
    let s = until(&c, "scans done", |s| {
        s.machines
            .iter()
            .all(|m| m.busy.is_none() && m.last.is_some())
    });
    assert_eq!(s.bytes(Kind::Scan), 2000);
    assert!(
        matches!(&view(&s, "laptop").last, Some((Kind::Scan, Outcome::Report(r))) if r.dry_run)
    );
    assert_eq!(*laptop.cleans.lock().unwrap(), 0, "a scan deletes nothing");

    // A second ask while one runs is ignored, not queued: exactly one clean runs.
    c.clean(&all, &Selection::recommended());
    c.clean(&all, &Selection::recommended());
    let s = until(&c, "cleans done", |s| {
        s.machines
            .iter()
            .all(|m| m.busy.is_none() && matches!(m.last, Some((Kind::Clean, _))))
    });
    assert!(
        matches!(&view(&s, "laptop").last, Some((Kind::Clean, Outcome::Report(r))) if !r.dry_run)
    );
    assert_eq!(
        view(&s, "desk").last,
        Some((Kind::Clean, Outcome::Denied)),
        "desk never allowed boss"
    );
    assert_eq!(
        *laptop.cleans.lock().unwrap(),
        1,
        "the second request was ignored"
    );
    assert_eq!(
        *nas.cleans.lock().unwrap(),
        0,
        "a denied clean never reaches the engine"
    );
    assert_eq!(s.bytes(Kind::Clean), 1000);
}

#[test]
fn a_machine_that_is_off_is_reported_and_the_others_are_not_held_up() {
    let net = MemoryNetwork::new();
    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .unwrap();
    let _a = {
        let _g = rt.enter();
        serve(
            t(&net, "laptop"),
            policy("laptop", &[]),
            Arc::new(Fake::default()),
        )
    };
    let c =
        Controller::with_transport("boss", t(&net, "boss"), &names(&["laptop", "gone"]), fast())
            .unwrap();
    until(&c, "laptop up", |s| {
        view(s, "laptop").state == PeerState::Up
    });
    // Only the laptop is asked: the controller is not hostage to a machine that is off.
    c.scan(&names(&["laptop"]), &Selection::recommended());
    let s = until(&c, "laptop scanned", |s| view(s, "laptop").last.is_some());
    assert!(view(&s, "gone").last.is_none());
    // Unknown names are ignored, not an error.
    c.scan(&names(&["nobody"]), &Selection::recommended());
    c.refresh(&names(&["nobody"]));
    assert!(!c.busy());
}

#[test]
fn the_generation_lets_a_screen_redraw_only_when_something_changed() {
    let net = MemoryNetwork::new();
    let c = Controller::with_transport("boss", t(&net, "boss"), &names(&["gone"]), fast()).unwrap();
    until(&c, "down", |s| view(s, "gone").state == PeerState::Down);
    let g = c.snapshot().generation;
    assert_eq!(c.generation(), g, "the cheap read agrees with the snapshot");
    std::thread::sleep(Duration::from_millis(600)); // several probes, no change
    assert_eq!(c.generation(), g, "idle: nothing to redraw");
}

#[test]
fn dropping_a_controller_does_not_block_the_caller() {
    let net = MemoryNetwork::new();
    let c = Controller::with_transport("boss", t(&net, "boss"), &names(&["gone"]), fast()).unwrap();
    c.scan(&names(&["gone"]), &Selection::recommended()); // an ask that waits minutes
    let t0 = Instant::now();
    drop(c);
    assert!(
        t0.elapsed() < Duration::from_secs(2),
        "a UI must be able to close at once"
    );
}

#[test]
fn a_panel_confirms_before_cleaning_and_only_cleans_where_it_may() {
    use cleansys_fleet::config::FleetConfig;
    use cleansys_fleet::panel::Panel;
    let net = MemoryNetwork::new();
    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .unwrap();
    let (laptop, desk) = (Arc::new(Fake::default()), Arc::new(Fake::default()));
    let _a = {
        let _g = rt.enter();
        (
            serve(
                t(&net, "laptop"),
                policy("laptop", &["boss"]),
                laptop.clone(),
            ),
            serve(t(&net, "desk"), policy("desk", &[]), desk.clone()),
        )
    };
    let ctl = Controller::with_transport(
        "boss",
        t(&net, "boss"),
        &names(&["laptop", "desk", "gone"]),
        fast(),
    )
    .unwrap();
    let config = FleetConfig {
        broker: "memory".into(),
        name: Some("boss".into()),
        machines: names(&["laptop", "desk", "gone"]),
        ..FleetConfig::default()
    };
    let mut p = Panel::with_controller(config, ctl);
    assert_eq!(p.me(), "boss");
    // Wait until both agents described themselves (a clean is only offered for known machines).
    let deadline = Instant::now() + Duration::from_secs(30);
    while p
        .snapshot()
        .machines
        .iter()
        .filter(|m| m.info.is_some())
        .count()
        < 2
    {
        assert!(Instant::now() < deadline, "{:?}", p.snapshot());
        std::thread::sleep(Duration::from_millis(20));
    }
    // Cursor movement is clamped, selection ignores out of range.
    p.move_cursor(10);
    assert_eq!(p.cursor, 2);
    p.move_cursor(-10);
    assert_eq!(p.cursor, 0);
    p.select(99);
    assert_eq!(p.cursor, 0);
    p.select(1);
    assert_eq!(p.selected().unwrap().name, "desk");

    // Asking to clean offers only the machine that is up AND allows boss: nothing ran yet.
    p.request_clean();
    assert_eq!(p.pending.as_ref().unwrap().machines, ["laptop"]);
    assert_eq!(*laptop.cleans.lock().unwrap(), 0, "asking is not cleaning");
    p.cancel();
    assert!(p.pending.is_none());
    p.request_clean();
    p.confirm_clean();
    assert!(
        p.pending.is_none()
            && p.message
                .as_deref()
                .is_some_and(|m| m.contains("Cleaning laptop"))
    );
    let deadline = Instant::now() + Duration::from_secs(30);
    while p.busy() {
        assert!(Instant::now() < deadline);
        std::thread::sleep(Duration::from_millis(20));
    }
    assert_eq!(*laptop.cleans.lock().unwrap(), 1);
    assert_eq!(
        *desk.cleans.lock().unwrap(),
        0,
        "the machine that does not allow boss was never asked"
    );
    assert_eq!(p.totals().1, 1000);

    // Scanning is always open, to every machine (the one that is off just does not answer).
    p.scan_all();
    let deadline = Instant::now() + Duration::from_secs(30);
    while *desk.scans.lock().unwrap() == 0 {
        assert!(Instant::now() < deadline);
        std::thread::sleep(Duration::from_millis(20));
    }
    assert!(p.generation() > 1);
}

#[test]
fn a_machine_that_is_off_never_holds_up_the_answers_of_the_others() {
    let net = MemoryNetwork::new();
    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .unwrap();
    let _a = {
        let _g = rt.enter();
        serve(
            t(&net, "laptop"),
            policy("laptop", &[]),
            Arc::new(Fake::default()),
        )
    };
    let c =
        Controller::with_transport("boss", t(&net, "boss"), &names(&["gone", "laptop"]), fast())
            .unwrap();
    until(&c, "laptop up", |s| {
        view(s, "laptop").state == PeerState::Up
    });
    // `gone` first in the list: its ask waits minutes; the laptop must still report at once.
    c.scan(&names(&["gone", "laptop"]), &Selection::recommended());
    let s = until(
        &c,
        "the laptop reported while gone is still being asked",
        |s| view(s, "laptop").last.is_some(),
    );
    assert_eq!(
        view(&s, "gone").busy,
        Some(Kind::Scan),
        "the dead machine is still being waited for"
    );
    assert!(view(&s, "gone").last.is_none());
}

#[test]
fn a_panel_selects_only_real_rows_refreshes_and_offers_cleans_only_where_every_condition_holds() {
    use cleansys_fleet::config::FleetConfig;
    use cleansys_fleet::panel::Panel;
    let net = MemoryNetwork::new();
    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .unwrap();
    let stub = Arc::new(Fake::default());
    // `open`: up, allows `boss`. `closed`: up, cleaning off. `other`: up, allows someone else only.
    let _a = {
        let _g = rt.enter();
        (
            serve(t(&net, "laptop"), policy("laptop", &["boss"]), stub.clone()),
            serve(
                t(&net, "desk"),
                policy("desk", &[]),
                Arc::new(Fake::default()),
            ),
            serve(
                t(&net, "phone"),
                policy("phone", &["somebody-else"]),
                Arc::new(Fake::default()),
            ),
        )
    };
    let ms = names(&["laptop", "desk", "phone"]);
    let ctl = Controller::with_transport("boss", t(&net, "boss"), &ms, fast()).unwrap();
    let config = FleetConfig {
        broker: "mqtt.lan".into(),
        name: Some("boss".into()),
        machines: ms,
        ..FleetConfig::default()
    };
    let mut p = Panel::with_controller(config, ctl);
    assert_eq!((p.broker(), p.me().as_str()), ("mqtt.lan", "boss"));
    let deadline = Instant::now() + Duration::from_secs(30);
    while p
        .snapshot()
        .machines
        .iter()
        .filter(|m| m.info.is_some())
        .count()
        < 3
    {
        assert!(Instant::now() < deadline);
        std::thread::sleep(Duration::from_millis(20));
    }
    // `select` accepts the last row and rejects the one past it (three machines: 0..=2).
    p.select(2);
    assert_eq!(p.cursor, 2);
    p.select(3);
    assert_eq!(p.cursor, 2, "one past the end is not a row");

    // Every condition matters: up AND cleaning allowed AND `boss` named. Only the laptop has all three.
    p.request_clean();
    assert_eq!(p.pending.as_ref().unwrap().machines, ["laptop"]);

    // A refresh really asks again: the machine's disk changes, and only a refresh shows it.
    let free = |p: &Panel| {
        view(&p.snapshot(), "laptop")
            .info
            .as_ref()
            .map(|i| i.disk_free)
    };
    let deadline = Instant::now() + Duration::from_secs(30);
    p.refresh();
    while free(&p) != Some(100) {
        assert!(Instant::now() < deadline, "{:?}", p.snapshot());
        std::thread::sleep(Duration::from_millis(20));
    }
    // The machine's disk changes. Nothing is polling the description, so the view keeps the old
    // figure until something asks again (a machine coming up describes itself; so does Refresh).
    stub.free.store(7, std::sync::atomic::Ordering::SeqCst);
    p.refresh();
    assert!(p.message.is_none(), "refresh clears the last message");
    while free(&p) != Some(7) {
        assert!(
            Instant::now() < deadline,
            "the refresh never asked: {:?}",
            p.snapshot()
        );
        std::thread::sleep(Duration::from_millis(20));
    }

    // Scanning while every machine is busy says so instead of claiming to scan.
    assert!(p.scan_all_and_report(), "idle: all asked");
    p.scan_all();
    assert!(
        p.message.as_deref().unwrap().contains("busy"),
        "{:?}",
        p.message
    );
}
