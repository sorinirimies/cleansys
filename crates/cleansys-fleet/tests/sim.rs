//! The fleet's delivery promises, on church-sim's simulated network: a virtual clock and a
//! network that loses, repeats, delays and partitions frames, **all from one seed** — a failing
//! run is a number to paste into a test. What the fleet relies on is that a `clean` question
//! reaches an agent's actor **once** however the network misbehaves, and that a machine that
//! stays unreachable is reported instead of waited for.
#![allow(clippy::unwrap_used, reason = "test helpers: a failure should panic")]

use church_actor::delivery::CoreConfig;
use church_sim::{Fault, Scenario, Sim};

/// A controller `ctl` and an agent `laptop` whose actor is `cleansys`, with **the fleet's own
/// resend schedule**.
fn fleet(seed: u64) -> Sim {
    let mut sim = Sim::new(seed);
    sim.node_config(|| CoreConfig {
        resend: cleansys_fleet::fleet::resend(),
        ..CoreConfig::default()
    });
    sim.add_node("ctl");
    sim.add_node("laptop").expose("cleansys");
    sim
}

fn payloads(sim: &Sim) -> Vec<u8> {
    let mut p: Vec<u8> = sim
        .received("laptop")
        .iter()
        .map(|r| r.payload[0])
        .collect();
    p.sort_unstable();
    p
}

#[test]
fn every_clean_question_reaches_the_agent_once_whatever_the_network_does() {
    // 300 seeds, each a different mess: a third of the frames lost, a fifth repeated, delays
    // up to 80 ms (so frames overtake each other).
    for seed in 0..300 {
        let mut sim = fleet(seed);
        sim.link_all()
            .loss_percent(33)
            .duplicate_percent(20)
            .delay_ms(1, 80);
        for n in 0..6u8 {
            sim.send("ctl", "laptop", "cleansys", vec![n]);
        }
        assert!(sim.run_until_idle(120_000), "seed {seed}: never went quiet");
        assert_eq!(payloads(&sim), [0, 1, 2, 3, 4, 5], "seed {seed}: once each");
        assert_eq!(sim.acked("ctl"), 6, "seed {seed}: the controller knows");
        assert_eq!(sim.undelivered("ctl"), 0, "seed {seed}");
    }
}

#[test]
fn a_cut_shorter_than_the_resend_window_is_survived() {
    let mut sim = fleet(7);
    sim.partition("ctl", "laptop");
    sim.send("ctl", "laptop", "cleansys", vec![1]);
    sim.run_until(20_000);
    assert!(
        sim.received("laptop").is_empty(),
        "nothing crosses a partition"
    );
    sim.heal();
    assert!(sim.run_until_idle(120_000));
    assert_eq!(
        payloads(&sim),
        [1],
        "delivered once after the network came back"
    );
    assert_eq!(sim.acked("ctl"), 1);
}

#[test]
fn a_cut_longer_than_the_resend_window_is_reported_not_waited_for_forever() {
    let mut sim = fleet(8);
    sim.partition("ctl", "laptop");
    sim.send("ctl", "laptop", "cleansys", vec![1]);
    // The fleet gives up on a message after about a minute (`resend`): the controller is told.
    assert!(sim.run_until_idle(300_000), "it must stop trying");
    assert_eq!(sim.undelivered("ctl"), 1);
    assert_eq!(sim.acked("ctl"), 0);
    assert!(sim.received("laptop").is_empty());
    // Healing later does not resurrect it: a clean that was reported as failed never runs by surprise.
    sim.heal();
    sim.run_until_idle(300_000);
    assert!(
        sim.received("laptop").is_empty(),
        "a given-up question is not delivered later"
    );
}

#[test]
fn the_same_seed_is_the_same_run() {
    let run = |seed| {
        let mut sim = fleet(seed);
        sim.link_all()
            .loss_percent(40)
            .duplicate_percent(30)
            .delay_ms(1, 50);
        for n in 0..5u8 {
            sim.send("ctl", "laptop", "cleansys", vec![n]);
        }
        sim.run_until_idle(120_000);
        sim.received("laptop")
            .iter()
            .map(|r| (r.payload[0], r.at))
            .collect::<Vec<_>>()
    };
    assert_eq!(run(99), run(99), "repeatable to the millisecond");
    assert_ne!(run(99), run(100), "and a different seed is a different run");
}

#[test]
fn a_recorded_scenario_replays_and_still_delivers_once() {
    // What a failing fuzz run would hand over: a seed and the faults, replayed from scratch.
    let scenario = Scenario::new(
        4242,
        vec![
            Fault::Loss {
                from: "ctl".into(),
                to: "laptop".into(),
                percent: 60,
            },
            Fault::Advance(2_000),
            Fault::Partition("ctl".into(), "laptop".into()),
            Fault::Advance(10_000),
            Fault::Heal,
            Fault::Advance(60_000),
        ],
    )
    .unwrap();
    let sim = scenario.replay(
        |sim| {
            sim.node_config(|| CoreConfig {
                resend: cleansys_fleet::fleet::resend(),
                ..CoreConfig::default()
            });
            sim.add_node("ctl");
            sim.add_node("laptop").expose("cleansys");
            sim.send("ctl", "laptop", "cleansys", vec![9]);
        },
        |_, _| {},
    );
    let got: Vec<u8> = sim
        .received("laptop")
        .iter()
        .map(|r| r.payload[0])
        .collect();
    assert!(got.len() <= 1, "never twice: {got:?}");
}
