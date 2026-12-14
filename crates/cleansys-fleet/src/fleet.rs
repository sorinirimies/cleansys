//! Nodes: an agent on every machine, and controllers that ask all of them at once.
//!
//! Both are church-actor [`Node`]s on any [`Transport`] (MQTT between machines, an
//! in-memory network in the tests). Delivery is at-least-once with de-duplication: a
//! question that was resent is still asked once, so a lost frame never runs a clean twice.

use std::sync::Arc;
use std::time::Duration;

use church_actor::{
    ActorHandle, DedupeStore, IncrementalDedupeStore, Monitor, MonitorConfig, Node, NodeConfig,
    NodeHandle, NodeId, RemoteAskError, Transport, spawn,
};
use church_schedule::Schedule;

use crate::agent::{Agent, Asked, Policy, Runner, permitted};
use crate::protocol::{AGENT, Answer, Ask, Json, Question};

/// How long and how often an unacknowledged message is sent again: from 200 ms, doubling up
/// to every 5 s, for a minute. Shared with the simulated network tests.
pub fn resend() -> Schedule<()> {
    Schedule::exponential(Duration::from_millis(200), 2.0)
        .capped(Duration::from_secs(5))
        .within(Duration::from_secs(60))
}

/// Settings for a fleet node: [`resend`], frames up to 4 MiB (a report lists every cleaner of
/// a machine).
pub fn node_config() -> NodeConfig {
    NodeConfig {
        resend: resend(),
        max_frame_bytes: 4 << 20,
        ..NodeConfig::default()
    }
}

/// A running agent: keep it alive as long as the machine should answer.
pub struct AgentHandle {
    _node: NodeHandle,
    _actor: ActorHandle<Asked>,
}

impl std::fmt::Debug for AgentHandle {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AgentHandle").finish_non_exhaustive()
    }
}

/// Most controllers an agent remembers questions of (more would only be strangers: they are
/// not trusted, and a node drops what comes from beyond this many senders).
pub const MAX_CONTROLLERS: usize = 256;

/// Start this machine's agent on `transport`. Questions queue in a mailbox of 8; the
/// agent answers them one at a time. The memory of questions already answered lives in RAM.
pub fn serve<T: Transport>(transport: T, policy: Policy, runner: Arc<dyn Runner>) -> AgentHandle {
    start(transport, policy, runner, None)
}

/// [`serve`], remembering the questions already answered in the file `seen` (one record per
/// controller, bounded, repaired after a torn write): an agent that restarts while a
/// controller still resends a clean does not run that clean twice.
///
/// # Errors
///
/// The file cannot be opened, or is damaged beyond a torn last record.
pub fn serve_with<T: Transport>(
    transport: T,
    policy: Policy,
    runner: Arc<dyn Runner>,
    seen: &std::path::Path,
) -> std::io::Result<AgentHandle> {
    if let Some(d) = seen.parent() {
        std::fs::create_dir_all(d)?;
    }
    let store = IncrementalDedupeStore::open(seen, MAX_CONTROLLERS)?;
    Ok(start(transport, policy, runner, Some(Arc::new(store))))
}

fn start<T: Transport>(
    transport: T,
    policy: Policy,
    runner: Arc<dyn Runner>,
    seen: Option<Arc<dyn DedupeStore>>,
) -> AgentHandle {
    let id = NodeId::new(&policy.name);
    let config = NodeConfig {
        dedupe_store: seen,
        max_senders: MAX_CONTROLLERS,
        ..node_config()
    };
    let node = Node::new(id, transport, config);
    let gate = policy.clone();
    let actor = spawn(Agent::new(policy, runner), 8);
    node.expose_ask_if(
        AGENT,
        &actor.addr(),
        Json::<Question>::new(),
        Json::<Answer>::new(),
        move |from, q| permitted(&gate, from, q),
        |question, reply| Asked { question, reply },
    );
    AgentHandle {
        _node: node.start(),
        _actor: actor,
    }
}

/// One machine's answer, or why there is none.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Reached {
    Answered(Answer),
    /// The machine refused before running anything (cleaning not allowed for this controller).
    Denied,
    /// No answer in time, not delivered, or not understood.
    Unreachable(String),
}

/// A controller: asks every machine of the fleet, side by side.
pub struct Fleet<T: Transport> {
    node: Node<T>,
    _handle: NodeHandle,
    machines: Vec<NodeId>,
}

impl<T: Transport> std::fmt::Debug for Fleet<T> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Fleet")
            .field("machines", &self.machines)
            .finish_non_exhaustive()
    }
}

impl<T: Transport> Fleet<T> {
    /// A controller called `name` for `machines`.
    pub fn new(name: &str, transport: T, machines: Vec<NodeId>) -> Self {
        let node = Node::new(NodeId::new(name), transport, node_config());
        let handle = node.start();
        Self {
            node,
            _handle: handle,
            machines,
        }
    }

    /// The machines asked.
    pub fn machines(&self) -> &[NodeId] {
        &self.machines
    }

    /// Watch every machine: each monitor probes its machine (a small message every node
    /// acknowledges, sealed like everything else) and reports when it goes up or down. A machine
    /// is down when it **cannot be told to be up**: switched off, or cut off, look the same.
    pub fn watch(&self, config: MonitorConfig) -> Vec<(NodeId, Monitor)> {
        self.machines
            .iter()
            .map(|m| (m.clone(), self.node.monitor(m, config)))
            .collect()
    }

    /// Ask every machine `ask` and wait up to `wait` for each; answers in machine order.
    pub async fn ask_all(&self, ask: Ask, wait: Duration) -> Vec<(NodeId, Reached)> {
        self.ask_some(&self.machines, ask, wait).await
    }

    /// [`Self::ask_all`] for just `machines` (names of the fleet or not: an unknown one is
    /// simply unreachable).
    pub async fn ask_some(
        &self,
        machines: &[NodeId],
        ask: Ask,
        wait: Duration,
    ) -> Vec<(NodeId, Reached)> {
        let q = Question::new(ask);
        let asks = machines.iter().map(|m| {
            let asker =
                self.node
                    .remote_ask(m, AGENT, Json::<Question>::new(), Json::<Answer>::new());
            let q = q.clone();
            let m = m.clone();
            async move {
                let r = match asker.ask(&q, wait).await {
                    Ok(a) => Reached::Answered(a),
                    Err(RemoteAskError::Denied) => Reached::Denied,
                    Err(e) => Reached::Unreachable(format!("{e:?}")),
                };
                (m, r)
            }
        });
        let handles: Vec<_> = asks.map(tokio::spawn).collect();
        let mut out = Vec::with_capacity(handles.len());
        for (m, h) in machines.iter().zip(handles) {
            out.push(h.await.unwrap_or_else(|e| {
                (
                    m.clone(),
                    Reached::Unreachable(format!("the ask crashed: {e}")),
                )
            }));
        }
        out
    }
}
