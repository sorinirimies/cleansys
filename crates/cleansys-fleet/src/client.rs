//! One controller, for any front-end: what the TUI, the GUI and the web UI show on their
//! "Machines" screen, from the same code.
//!
//! A [`Controller`] owns a small tokio runtime of its own, so a synchronous UI needs no
//! runtime: it asks (`refresh`, `scan`, `clean`) and **polls** [`Controller::snapshot`]. The
//! controller watches every machine (church `Monitor`: up / down, live), fetches a machine's
//! description when it comes up, and keeps the last scan or clean of each. At most one
//! question per machine is in flight at a time.

use std::future::Future;
use std::pin::Pin;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use anyhow::{Context, Result};
pub use church_actor::PeerState;
use church_actor::{MonitorConfig, NodeId, Transport};

use crate::config::FleetConfig;
use crate::fleet::{Fleet, Reached};
use crate::identity::Home;
use crate::protocol::{Answer, Ask, Machine, Report, Selection};

/// How long a scan or clean may take on one machine before it is reported unreachable.
pub const ASK_WAIT: Duration = Duration::from_secs(300);
/// How long a `hello` may take.
const HELLO_WAIT: Duration = Duration::from_secs(20);

/// What was asked of a machine.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// A description of the machine (disk, version, what it allows).
    Status,
    /// A dry run: nothing is deleted.
    Scan,
    /// A real clean.
    Clean,
}

/// How a question ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome {
    Report(Report),
    /// The machine does not allow this controller to clean (nothing ran).
    Denied,
    /// The machine refused, and says why.
    Refused(String),
    /// No answer in time, or not delivered.
    Unreachable(String),
}

/// One machine, as a screen shows it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MachineView {
    pub name: String,
    pub state: PeerState,
    /// Its own description, once it has answered a `hello`.
    pub info: Option<Machine>,
    /// What is being asked of it right now.
    pub busy: Option<Kind>,
    /// The last scan or clean (and what it was).
    pub last: Option<(Kind, Outcome)>,
}

impl MachineView {
    /// `up`, `DOWN`, `…`: how the state reads on every screen.
    pub fn state_word(&self) -> &'static str {
        match self.state {
            PeerState::Up => "up",
            PeerState::Down => "DOWN",
            _ => "…",
        }
    }

    /// Disk and what this controller may do, once the machine has described itself.
    pub fn about(&self, me: &str) -> String {
        let Some(i) = &self.info else {
            return String::new();
        };
        let may = i.allow_clean && i.cleaners.iter().any(|c| c == me);
        format!(
            "{} free of {} · {} · v{}{}",
            cleansys_core::format_size(i.disk_free),
            cleansys_core::format_size(i.disk_total),
            i.os,
            i.version,
            if may {
                " · you may clean"
            } else {
                " · scan only"
            }
        )
    }

    /// What is happening or happened last, in a few words.
    pub fn status_line(&self) -> String {
        if let Some(k) = self.busy {
            return match k {
                Kind::Status => "asking…".into(),
                Kind::Scan => "scanning…".into(),
                Kind::Clean => "cleaning…".into(),
            };
        }
        match &self.last {
            None => String::new(),
            Some((k, Outcome::Report(r))) => {
                let n = cleansys_core::format_size(r.bytes());
                match k {
                    Kind::Clean => format!("freed {n}"),
                    _ => format!("{n} reclaimable"),
                }
            }
            Some((_, Outcome::Denied)) => "does not allow you to clean it".into(),
            Some((_, Outcome::Refused(why))) => format!("refused: {why}"),
            Some((_, Outcome::Unreachable(_))) => "no answer".into(),
        }
    }
}

/// Everything a screen needs, in one cheap copy.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Snapshot {
    pub machines: Vec<MachineView>,
    /// Goes up with every change: redraw only when it moved.
    pub generation: u64,
}

impl Snapshot {
    /// Machines that are up.
    pub fn up(&self) -> usize {
        self.machines
            .iter()
            .filter(|m| m.state == PeerState::Up)
            .count()
    }

    /// Bytes that the last scans found (or the last cleans freed) over all machines.
    pub fn bytes(&self, kind: Kind) -> u64 {
        self.machines
            .iter()
            .filter_map(|m| match &m.last {
                Some((k, Outcome::Report(r))) if *k == kind => Some(r.bytes()),
                _ => None,
            })
            .sum()
    }
}

type Reply<'a> = Pin<Box<dyn Future<Output = Vec<(NodeId, Reached)>> + Send + 'a>>;

/// A [`Fleet`] with its transport type erased.
trait Asker: Send + Sync {
    fn ask<'a>(&'a self, machines: &'a [NodeId], ask: Ask, wait: Duration) -> Reply<'a>;
}

impl<T: Transport + 'static> Asker for Fleet<T> {
    fn ask<'a>(&'a self, machines: &'a [NodeId], ask: Ask, wait: Duration) -> Reply<'a> {
        Box::pin(self.ask_some(machines, ask, wait))
    }
}

struct Inner {
    machines: Vec<MachineView>,
    generation: u64,
}

impl Inner {
    fn get(&mut self, name: &str) -> Option<&mut MachineView> {
        self.machines.iter_mut().find(|m| m.name == name)
    }
}

struct Shared {
    inner: Mutex<Inner>,
}

impl Shared {
    fn lock(&self) -> MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Change one machine; the generation moves only when something really changed.
    fn update(&self, name: &str, f: impl FnOnce(&mut MachineView)) {
        let mut g = self.lock();
        let Some(m) = g.get(name) else { return };
        let before = m.clone();
        f(m);
        if *m != before {
            g.generation += 1;
        }
    }
}

/// Watches a fleet and asks it things; see the module docs.
pub struct Controller {
    shared: Arc<Shared>,
    asker: Arc<dyn Asker>,
    rt: Option<tokio::runtime::Runtime>,
    wait: Duration,
}

impl std::fmt::Debug for Controller {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Controller")
            .field("machines", &self.shared.lock().machines.len())
            .finish_non_exhaustive()
    }
}

impl Drop for Controller {
    fn drop(&mut self) {
        // Never block a UI on the network: stop the tasks and let go.
        if let Some(rt) = self.rt.take() {
            rt.shutdown_background();
        }
    }
}

impl Controller {
    /// Connect to the fleet in `config` over MQTT, as this machine's saved identity.
    ///
    /// # Errors
    ///
    /// The fleet is not set up (the message says which command to run), or the identity or
    /// the trusted machines cannot be read.
    pub fn open(config: &FleetConfig, home: &Home) -> Result<Self> {
        config.validate(home)?;
        let rt = runtime()?;
        let name = config.node_name();
        let transport = {
            let _in = rt.enter();
            crate::identity::mqtt_transport(&config.broker, config.tls, &name, home)
                .context("the connection to the broker")?
        };
        Ok(Self::start(
            rt,
            &name,
            transport,
            &config.machines,
            MonitorConfig::default(),
        ))
    }

    /// A controller on any transport (the tests use the in-memory network).
    ///
    /// # Errors
    ///
    /// The runtime could not be started.
    pub fn with_transport<T: Transport + 'static>(
        name: &str,
        transport: T,
        machines: &[String],
        monitor: MonitorConfig,
    ) -> Result<Self> {
        Ok(Self::start(runtime()?, name, transport, machines, monitor))
    }

    fn start<T: Transport + 'static>(
        rt: tokio::runtime::Runtime,
        name: &str,
        transport: T,
        machines: &[String],
        monitor: MonitorConfig,
    ) -> Self {
        let ids: Vec<NodeId> = machines.iter().map(|m| NodeId::new(m)).collect();
        let shared = Arc::new(Shared {
            inner: Mutex::new(Inner {
                machines: machines
                    .iter()
                    .map(|m| MachineView {
                        name: m.clone(),
                        state: PeerState::Unknown,
                        info: None,
                        busy: None,
                        last: None,
                    })
                    .collect(),
                generation: 1,
            }),
        });
        let (fleet, watched) = {
            let _in = rt.enter();
            let fleet = Fleet::new(name, transport, ids);
            let watched = fleet.watch(monitor);
            (Arc::new(fleet), watched)
        };
        let asker: Arc<dyn Asker> = fleet;
        for (id, mut mon) in watched {
            let (shared, asker) = (Arc::clone(&shared), Arc::clone(&asker));
            rt.spawn(async move {
                let name = id.as_str().to_string();
                while let Some(state) = mon.changed().await {
                    shared.update(&name, |m| m.state = state);
                    // A machine that has just come up describes itself.
                    if state == PeerState::Up {
                        describe(&shared, asker.as_ref(), &id).await;
                    }
                }
            });
        }
        Self {
            shared,
            asker,
            rt: Some(rt),
            wait: ASK_WAIT,
        }
    }

    /// The machines now.
    pub fn snapshot(&self) -> Snapshot {
        let g = self.shared.lock();
        Snapshot {
            machines: g.machines.clone(),
            generation: g.generation,
        }
    }

    /// Changes whenever [`Self::snapshot`] would: a cheap read for a screen that polls every tick.
    pub fn generation(&self) -> u64 {
        self.shared.lock().generation
    }

    /// Ask every machine in `names` to describe itself again. A light background action: it
    /// never marks a machine busy, so a scan or clean can follow at once.
    pub fn refresh(&self, names: &[String]) {
        let known = self
            .shared
            .lock()
            .machines
            .iter()
            .map(|m| m.name.clone())
            .collect::<Vec<_>>();
        for n in names.iter().filter(|n| known.contains(n)) {
            let (shared, asker, id) = (
                Arc::clone(&self.shared),
                Arc::clone(&self.asker),
                NodeId::new(n),
            );
            self.spawn(async move { describe(&shared, asker.as_ref(), &id).await });
        }
    }

    /// Scan `selection` on the machines in `names` (a dry run). Machines that are busy are
    /// skipped; returns how many were asked.
    pub fn scan(&self, names: &[String], selection: &Selection) -> usize {
        self.run(
            names,
            Kind::Scan,
            Ask::Scan {
                selection: selection.clone(),
            },
        )
    }

    /// Clean `selection` on the machines in `names`. Machines that do not allow this controller
    /// answer `Denied`; busy ones are skipped. Returns how many were asked.
    pub fn clean(&self, names: &[String], selection: &Selection) -> usize {
        self.run(
            names,
            Kind::Clean,
            Ask::Clean {
                selection: selection.clone(),
            },
        )
    }

    /// Is anything being asked right now?
    pub fn busy(&self) -> bool {
        self.shared.lock().machines.iter().any(|m| m.busy.is_some())
    }

    fn run(&self, names: &[String], kind: Kind, ask: Ask) -> usize {
        let claimed = self.claim(names, kind);
        let started = claimed.len();
        // One task per machine: a machine that is off keeps *its* row busy until it times out,
        // and never holds up the answers of the others.
        for id in claimed {
            let (shared, asker, wait, ask) = (
                Arc::clone(&self.shared),
                Arc::clone(&self.asker),
                self.wait,
                ask.clone(),
            );
            self.spawn(async move {
                let one = [id];
                for (id, reached) in asker.ask(&one, ask, wait).await {
                    let outcome = outcome(reached);
                    shared.update(id.as_str(), |m| {
                        m.busy = None;
                        m.last = Some((kind, outcome));
                    });
                }
            });
        }
        started
    }

    /// Mark the machines in `names` that are idle as busy with `kind`; the ones that were.
    fn claim(&self, names: &[String], kind: Kind) -> Vec<NodeId> {
        let mut g = self.shared.lock();
        let mut out = Vec::new();
        for n in names {
            if let Some(m) = g.get(n)
                && m.busy.is_none()
            {
                m.busy = Some(kind);
                out.push(NodeId::new(n));
            }
        }
        if !out.is_empty() {
            g.generation += 1;
        }
        out
    }

    fn spawn(&self, f: impl Future<Output = ()> + Send + 'static) {
        if let Some(rt) = &self.rt {
            rt.spawn(f);
        }
    }
}

/// A small runtime for the controller's network tasks.
fn runtime() -> Result<tokio::runtime::Runtime> {
    tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .thread_name("cleansys-fleet")
        .enable_all()
        .build()
        .context("could not start the fleet runtime")
}

fn outcome(r: Reached) -> Outcome {
    match r {
        Reached::Answered(Answer::Report(r)) => Outcome::Report(r),
        Reached::Answered(Answer::Refused { reason }) => Outcome::Refused(reason),
        Reached::Answered(Answer::Hello(_)) => Outcome::Refused("unexpected answer".into()),
        Reached::Denied => Outcome::Denied,
        Reached::Unreachable(why) => Outcome::Unreachable(why),
    }
}

/// Ask `id` who it is and store the answer.
async fn describe(shared: &Shared, asker: &dyn Asker, id: &NodeId) {
    let one = [id.clone()];
    for (_, r) in asker.ask(&one, Ask::Hello, HELLO_WAIT).await {
        if let Reached::Answered(Answer::Hello(info)) = r {
            shared.update(id.as_str(), |m| m.info = Some(info));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_generation_moves_only_when_something_changed() {
        let shared = Shared {
            inner: Mutex::new(Inner {
                machines: vec![MachineView {
                    name: "a".into(),
                    state: PeerState::Unknown,
                    info: None,
                    busy: None,
                    last: None,
                }],
                generation: 1,
            }),
        };
        shared.update("a", |m| m.state = PeerState::Up);
        assert_eq!(shared.lock().generation, 2);
        shared.update("a", |m| m.state = PeerState::Up);
        assert_eq!(shared.lock().generation, 2, "same value: no redraw");
        shared.update("missing", |m| m.state = PeerState::Down);
        assert_eq!(
            shared.lock().generation,
            2,
            "an unknown name changes nothing"
        );
    }

    #[test]
    fn snapshots_add_up_per_kind() {
        let report = |b| {
            Outcome::Report(Report {
                machine: "x".into(),
                dry_run: true,
                cleaners: vec![crate::protocol::CleanerReport {
                    id: "i".into(),
                    name: "n".into(),
                    bytes: b,
                    status: "ok".into(),
                }],
            })
        };
        let mv = |n: &str, st, last| MachineView {
            name: n.into(),
            state: st,
            info: None,
            busy: None,
            last,
        };
        let s = Snapshot {
            machines: vec![
                mv("a", PeerState::Up, Some((Kind::Scan, report(10)))),
                mv("b", PeerState::Down, Some((Kind::Scan, report(5)))),
                mv("c", PeerState::Up, Some((Kind::Clean, report(7)))),
                mv("d", PeerState::Up, Some((Kind::Scan, Outcome::Denied))),
            ],
            generation: 1,
        };
        assert_eq!(s.up(), 3);
        assert_eq!((s.bytes(Kind::Scan), s.bytes(Kind::Clean)), (15, 7));
    }

    #[test]
    fn views_read_the_same_on_every_screen() {
        let mut m = MachineView {
            name: "nas".into(),
            state: PeerState::Up,
            info: None,
            busy: None,
            last: None,
        };
        assert_eq!(
            (
                m.state_word(),
                m.about("desk").as_str(),
                m.status_line().as_str()
            ),
            ("up", "", "")
        );
        m.state = PeerState::Down;
        assert_eq!(m.state_word(), "DOWN");
        m.state = PeerState::Unknown;
        assert_eq!(m.state_word(), "…");
        m.info = Some(Machine {
            name: "nas".into(),
            os: "linux".into(),
            version: "1.2.3".into(),
            disk_total: 2_000_000_000,
            disk_free: 500_000_000,
            allow_clean: true,
            cleaners: vec!["desk".into()],
            max_risk: "safe".into(),
        });
        assert!(
            m.about("desk").contains("you may clean"),
            "{}",
            m.about("desk")
        );
        assert!(
            m.about("phone").contains("scan only"),
            "named controllers only"
        );
        m.info.as_mut().unwrap().allow_clean = false;
        assert!(
            m.about("desk").contains("scan only"),
            "named but cleaning is off"
        );
        for (busy, want) in [
            (Kind::Status, "asking…"),
            (Kind::Scan, "scanning…"),
            (Kind::Clean, "cleaning…"),
        ] {
            m.busy = Some(busy);
            assert_eq!(m.status_line(), want);
        }
        m.busy = None;
        let rep = |dry| {
            Outcome::Report(Report {
                machine: "nas".into(),
                dry_run: dry,
                cleaners: vec![],
            })
        };
        m.last = Some((Kind::Scan, rep(true)));
        assert!(m.status_line().ends_with("reclaimable"));
        m.last = Some((Kind::Clean, rep(false)));
        assert!(m.status_line().starts_with("freed"));
        m.last = Some((Kind::Clean, Outcome::Denied));
        assert!(m.status_line().contains("does not allow"));
        m.last = Some((Kind::Scan, Outcome::Refused("nothing selected".into())));
        assert_eq!(m.status_line(), "refused: nothing selected");
        m.last = Some((Kind::Scan, Outcome::Unreachable("x".into())));
        assert_eq!(m.status_line(), "no answer");
    }

    #[test]
    fn answers_become_outcomes() {
        assert_eq!(outcome(Reached::Denied), Outcome::Denied);
        assert_eq!(
            outcome(Reached::Answered(Answer::Refused {
                reason: "no".into()
            })),
            Outcome::Refused("no".into())
        );
        assert!(matches!(
            outcome(Reached::Unreachable("x".into())),
            Outcome::Unreachable(_)
        ));
    }
}
