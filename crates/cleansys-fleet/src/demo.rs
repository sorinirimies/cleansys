//! A small fleet in memory, for tests and screenshots of the Machines screens: no broker, no
//! identities, no files touched. Three machines — `laptop` (this controller may clean it),
//! `nas` (scan only) and `gone` (never starts, so it shows as down) — and a controller called
//! `desk` that is already watching them.

use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::Duration;

use church_actor::{MemoryNetwork, MonitorConfig, NodeId};
use cleansys_core::Risk;

use crate::agent::{Policy, Runner};
use crate::client::Controller;
use crate::config::FleetConfig;
use crate::fleet::{AgentHandle, serve};
use crate::panel::Panel;
use crate::protocol::{CleanerReport, Selection};

/// Pretends to clean: reports the same two cleaners every time and counts the real runs.
#[derive(Debug, Default)]
pub struct FakeRunner {
    /// Real (not dry) runs so far.
    pub cleans: AtomicU32,
    /// Dry runs so far.
    pub scans: AtomicU32,
}

impl Runner for FakeRunner {
    fn run(&self, _: &Selection, _: Risk, dry_run: bool) -> anyhow::Result<Vec<CleanerReport>> {
        if dry_run { &self.scans } else { &self.cleans }.fetch_add(1, Ordering::SeqCst);
        Ok(vec![
            CleanerReport {
                id: "dev-cargo".into(),
                name: "Cargo registry cache".into(),
                bytes: 1_500_000_000,
                status: "ok".into(),
            },
            CleanerReport {
                id: "proj-rust".into(),
                name: "Rust target/ Directories".into(),
                bytes: 800_000_000,
                status: "ok".into(),
            },
        ])
    }

    fn disk(&self) -> (u64, u64) {
        (500_000_000_000, 120_000_000_000)
    }
}

/// The demo fleet: keep it alive as long as the panel is used.
pub struct Demo {
    /// The panel, over a controller named `desk`.
    pub panel: Panel,
    /// What the `laptop` machine was asked to run.
    pub laptop: Arc<FakeRunner>,
    /// What the `nas` machine was asked to run.
    pub nas: Arc<FakeRunner>,
    _agents: (AgentHandle, AgentHandle),
    rt: Option<tokio::runtime::Runtime>,
}

impl Drop for Demo {
    fn drop(&mut self) {
        // May be dropped inside an async test: never block on the runtime.
        if let Some(rt) = self.rt.take() {
            rt.shutdown_background();
        }
    }
}

impl std::fmt::Debug for Demo {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Demo").finish_non_exhaustive()
    }
}

/// Start the demo fleet.
///
/// # Panics
///
/// When the small runtimes cannot be started (out of threads): there is nothing to demo then.
pub fn demo() -> Demo {
    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .expect("a runtime for the demo agents");
    let net = MemoryNetwork::new();
    let (laptop, nas) = (
        Arc::new(FakeRunner::default()),
        Arc::new(FakeRunner::default()),
    );
    let agents = {
        let _in = rt.enter();
        let mut open = Policy::read_only("laptop");
        open.allow_clean = true;
        open.cleaners.insert(NodeId::new("desk"));
        (
            serve(
                net.endpoint(&NodeId::new("laptop")),
                open,
                Arc::clone(&laptop) as Arc<dyn Runner>,
            ),
            serve(
                net.endpoint(&NodeId::new("nas")),
                Policy::read_only("nas"),
                Arc::clone(&nas) as Arc<dyn Runner>,
            ),
        )
    };
    let machines: Vec<String> = ["laptop", "nas", "gone"].map(String::from).to_vec();
    let ctl = Controller::with_transport(
        "desk",
        net.endpoint(&NodeId::new("desk")),
        &machines,
        MonitorConfig {
            interval: Duration::from_millis(200),
            timeout: Duration::from_millis(80),
            down_after: 2,
        },
    )
    .expect("a controller for the demo");
    let config = FleetConfig {
        broker: "demo".into(),
        name: Some("desk".into()),
        machines,
        ..FleetConfig::default()
    };
    Demo {
        panel: Panel::with_controller(config, ctl),
        laptop,
        nas,
        _agents: agents,
        rt: Some(rt),
    }
}

impl Demo {
    /// Hand the panel to the screen under test; the fleet keeps running while `self` lives.
    pub fn take_panel(&mut self) -> Panel {
        std::mem::replace(&mut self.panel, Panel::with_problem(String::new()))
    }

    /// Wait (bounded) until `ok(&panel)`; `false` when it never became true.
    pub fn wait_for(&self, secs: u64, ok: impl Fn(&Panel) -> bool) -> bool {
        let end = std::time::Instant::now() + Duration::from_secs(secs);
        while std::time::Instant::now() < end {
            if ok(&self.panel) {
                return true;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        ok(&self.panel)
    }

    /// Wait until `laptop` and `nas` are up and have described themselves.
    pub fn settle(&self) -> bool {
        self.wait_for(30, |p| {
            p.snapshot()
                .machines
                .iter()
                .filter(|m| m.info.is_some())
                .count()
                == 2
        })
    }
}
