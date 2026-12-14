//! Shared by the fleet tests: a fake engine, one identity per machine, sealed transports.
#![allow(
    dead_code,
    clippy::unwrap_used,
    reason = "each test file uses some of these"
)]

use std::sync::{Arc, Mutex};
use std::time::Duration;

use church_actor::{Identity, MemoryNetwork, MemoryTransport, NodeId, Sealed};
use cleansys_core::Risk;
use cleansys_fleet::agent::{Policy, Runner};
use cleansys_fleet::identity::{Peers, secure};
use cleansys_fleet::protocol::{CleanerReport, Selection};

pub(crate) const NAMES: [&str; 5] = ["laptop", "desk", "boss", "phone", "gone"];
pub(crate) const WAIT: Duration = Duration::from_secs(10);

/// A machine's engine that only counts what it is asked to run.
pub(crate) struct Fake {
    /// Free disk the machine reports (changes by itself in the tests that need it).
    pub free: std::sync::atomic::AtomicU64,
    pub cleans: Mutex<u32>,
    pub scans: Mutex<u32>,
    /// Runs going on right now, and the most there ever were.
    pub busy: Mutex<(u32, u32)>,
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
        (500, self.free.load(std::sync::atomic::Ordering::SeqCst))
    }
}

pub(crate) fn policy(name: &str, clean_by: &[&str]) -> Policy {
    Policy {
        cleaners: clean_by.iter().map(|n| NodeId::new(n)).collect(),
        allow_clean: !clean_by.is_empty(),
        ..Policy::read_only(name)
    }
}

/// One identity per machine, made once (a key exchange is not free).
pub(crate) fn identity(name: &str) -> Identity {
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
pub(crate) fn everyone() -> Peers {
    let mut p = Peers::default();
    for n in NAMES {
        p.trust(n, identity(n).public()).unwrap();
    }
    p
}

pub(crate) type Sealed_ = Arc<Sealed<MemoryTransport>>;

/// The sealed transport of machine `name` on `net`.
pub(crate) fn t(net: &MemoryNetwork, name: &str) -> Sealed_ {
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
pub(crate) fn stranger(net: &MemoryNetwork, name: &str) -> Sealed_ {
    secure(
        net.endpoint(&NodeId::new(name)),
        name,
        Identity::generate(),
        &everyone(),
        None,
    )
    .unwrap()
}

pub(crate) fn ids(names: &[&str]) -> Vec<NodeId> {
    names.iter().map(|n| NodeId::new(n)).collect()
}

impl Default for Fake {
    fn default() -> Self {
        Self {
            free: std::sync::atomic::AtomicU64::new(100),
            cleans: Mutex::default(),
            scans: Mutex::default(),
            busy: Mutex::default(),
        }
    }
}
