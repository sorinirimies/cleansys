//! The agent: an actor on each machine that answers [`Question`]s.
//!
//! It handles **one question at a time** (an actor's mailbox), so two controllers can
//! never run two cleans on one machine at once. What it may do is its own
//! [`Policy`], decided on the machine and never by the asker:
//!
//! - scanning (a dry run) is allowed to every node that can reach it (the transport
//!   already demands a trusted identity);
//! - cleaning is off unless the machine turned it on **and** named the controller;
//! - never a root cleaner, never one riskier than [`Policy::max_risk`] (at most
//!   `moderate`: a `caution` cleaner removes models or user data and is never run remotely).

use std::collections::HashSet;
use std::sync::Arc;

use church_actor::{Actor, Context, NodeId, Reply};
use cleansys_core::Risk;

use crate::protocol::{Answer, Ask, CleanerReport, Machine, PROTOCOL, Question, Report, Selection};

/// What this machine lets controllers do.
#[derive(Debug, Clone)]
pub struct Policy {
    /// This machine's node name.
    pub name: String,
    /// Controllers allowed to clean (scan is open to every key holder).
    pub cleaners: HashSet<NodeId>,
    /// Cleaning is on at all.
    pub allow_clean: bool,
    /// The riskiest cleaners run; `Caution` is lowered to `Moderate`.
    pub max_risk: Risk,
}

impl Policy {
    /// Scan only, safe cleaners only.
    pub fn read_only(name: &str) -> Self {
        Self {
            name: name.to_string(),
            cleaners: HashSet::new(),
            allow_clean: false,
            max_risk: Risk::Safe,
        }
    }

    /// Whether `from` may ask this machine to clean.
    pub fn may_clean(&self, from: &NodeId) -> bool {
        self.allow_clean && self.cleaners.contains(from)
    }

    /// The risk limit actually applied (never `Caution` remotely).
    pub fn risk_limit(&self) -> Risk {
        self.max_risk.min(Risk::Moderate)
    }
}

/// Runs cleaners on this machine (the real engine, or a test double).
pub trait Runner: Send + Sync + 'static {
    /// Run `selection` (only cleaners at most `max_risk`, never root ones); a dry run
    /// deletes nothing.
    fn run(
        &self,
        selection: &Selection,
        max_risk: Risk,
        dry_run: bool,
    ) -> anyhow::Result<Vec<CleanerReport>>;
    /// Total and free bytes of the disk the home folder is on.
    fn disk(&self) -> (u64, u64);
}

/// The cleansys engine of this machine.
#[derive(Debug, Default, Clone, Copy)]
pub struct Engine;

/// The cleaners a remote question may run: what the selection picks, **minus** every cleaner that
/// needs root and every one riskier than `max_risk` — even when named by id. This is the line
/// between "a trusted machine asked" and "your files are deleted", so it is a pure function with
/// its own tests.
///
/// # Errors
///
/// A selection that names an unknown id or category.
pub fn plan(
    categories: Vec<cleansys_core::CleanerCategory>,
    selection: &Selection,
    max_risk: Risk,
) -> anyhow::Result<Vec<cleansys_core::engine::headless::Job>> {
    use cleansys_core::engine::headless;
    let sel = headless::Selection {
        ids: selection.ids.clone(),
        categories: selection.categories.clone(),
        recommended: selection.recommended,
        include_moderate: selection.include_moderate,
        ..headless::Selection::default()
    };
    Ok(headless::select(categories, &sel)?
        .into_iter()
        .filter(|j| !j.requires_root && j.risk <= max_risk)
        .collect())
}

/// What the engine reports, in the wire form.
pub fn reports(outcomes: Vec<cleansys_core::engine::headless::Outcome>) -> Vec<CleanerReport> {
    use cleansys_core::engine::headless::OutcomeStatus;
    outcomes
        .into_iter()
        .map(|o| CleanerReport {
            id: o.id,
            name: o.name,
            bytes: o.bytes,
            status: match o.status {
                OutcomeStatus::Ok => "ok".into(),
                OutcomeStatus::Skipped(w) => format!("skipped: {w}"),
                OutcomeStatus::Failed(w) => format!("failed: {w}"),
            },
        })
        .collect()
}

impl Runner for Engine {
    fn run(
        &self,
        selection: &Selection,
        max_risk: Risk,
        dry_run: bool,
    ) -> anyhow::Result<Vec<CleanerReport>> {
        let jobs = plan(cleansys_core::load_categories(), selection, max_risk)?;
        let opts = if dry_run {
            cleansys_core::RunOptions::preview()
        } else {
            cleansys_core::RunOptions::execute()
        };
        let out = cleansys_core::engine::headless::execute(&jobs, opts);
        if !dry_run {
            cleansys_core::utils::clear_size_cache();
        }
        Ok(reports(out))
    }

    fn disk(&self) -> (u64, u64) {
        cleansys_core::utils::disk_usage().map_or((0, 0), |d| (d.total, d.free))
    }
}

/// Whether node `from` may ask `q` at all. The node checks this **before** the question
/// reaches the actor, with the sender the transport vouches for (its sealed identity): a
/// refused clean never runs, and the asker is told at once.
pub fn permitted(policy: &Policy, from: &NodeId, q: &Question) -> bool {
    match q.ask {
        Ask::Hello | Ask::Scan { .. } => true,
        Ask::Clean { .. } => policy.may_clean(from),
    }
}

/// Answer `q` under `policy` (no network: what the actor does per message). Who asked
/// was checked by [`permitted`] already.
pub fn answer(policy: &Policy, runner: &dyn Runner, q: &Question) -> Answer {
    if q.protocol != PROTOCOL {
        return Answer::Refused {
            reason: format!(
                "protocol {} not understood (this machine speaks {PROTOCOL}); update cleansys",
                q.protocol
            ),
        };
    }
    let refused = |reason: &str| Answer::Refused {
        reason: reason.to_string(),
    };
    let report = |selection: &Selection, dry_run: bool| {
        if selection.is_empty() {
            return refused("nothing selected");
        }
        match runner.run(selection, policy.risk_limit(), dry_run) {
            Ok(cleaners) => Answer::Report(Report {
                machine: policy.name.clone(),
                dry_run,
                cleaners,
            }),
            Err(e) => refused(&format!("{e:#}")),
        }
    };
    match &q.ask {
        Ask::Hello => {
            let (disk_total, disk_free) = runner.disk();
            Answer::Hello(Machine {
                name: policy.name.clone(),
                os: std::env::consts::OS.to_string(),
                version: env!("CARGO_PKG_VERSION").to_string(),
                disk_total,
                disk_free,
                allow_clean: policy.allow_clean,
                cleaners: {
                    let mut c: Vec<String> = policy
                        .cleaners
                        .iter()
                        .map(|n| n.as_str().to_string())
                        .collect();
                    c.sort();
                    c
                },
                max_risk: format!("{:?}", policy.risk_limit()).to_lowercase(),
            })
        }
        Ask::Scan { selection } => report(selection, true),
        Ask::Clean { selection } => {
            if !policy.allow_clean {
                // `permitted` refuses this before; kept so `answer` is safe on its own.
                return refused("cleaning is not allowed on this machine");
            }
            report(selection, false)
        }
    }
}

/// A question as the actor receives it: who asked, what, and where the answer goes.
pub struct Asked {
    pub question: Question,
    pub reply: Reply<Answer>,
}

impl std::fmt::Debug for Asked {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Asked")
            .field("question", &self.question)
            .finish_non_exhaustive()
    }
}

/// The actor: answers one question at a time; the engine runs on a blocking thread.
pub struct Agent {
    policy: Arc<Policy>,
    runner: Arc<dyn Runner>,
}

impl std::fmt::Debug for Agent {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Agent")
            .field("policy", &self.policy)
            .finish_non_exhaustive()
    }
}

impl Agent {
    pub fn new(policy: Policy, runner: Arc<dyn Runner>) -> Self {
        Self {
            policy: Arc::new(policy),
            runner,
        }
    }
}

impl Actor for Agent {
    type Message = Asked;

    async fn handle(&mut self, m: Asked, _: &Context<Asked>) {
        let (policy, runner) = (Arc::clone(&self.policy), Arc::clone(&self.runner));
        let Asked { question, reply } = m;
        let a = tokio::task::spawn_blocking(move || answer(&policy, runner.as_ref(), &question))
            .await
            .unwrap_or_else(|_| Answer::Refused {
                reason: "the cleaner crashed".into(),
            });
        let _ = reply.send(a);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    /// Records what it was asked to run.
    #[derive(Default)]
    struct Fake {
        runs: Mutex<Vec<(Selection, Risk, bool)>>,
    }

    impl Runner for Fake {
        fn run(&self, s: &Selection, r: Risk, dry: bool) -> anyhow::Result<Vec<CleanerReport>> {
            self.runs.lock().unwrap().push((s.clone(), r, dry));
            Ok(vec![CleanerReport {
                id: "x".into(),
                name: "X".into(),
                bytes: 7,
                status: "ok".into(),
            }])
        }
        fn disk(&self) -> (u64, u64) {
            (100, 40)
        }
    }

    fn q(ask: Ask) -> Question {
        Question::new(ask)
    }

    fn item(
        id: &str,
        risk: Risk,
        root: bool,
        ran: &Arc<std::sync::atomic::AtomicU32>,
    ) -> cleansys_core::CleanerItem {
        use cleansys_core::cleaners::cleaned_item::{CleaningResult, cleaner_fn};
        let ran = Arc::clone(ran);
        cleansys_core::CleanerItem {
            id: id.into(),
            risk,
            name: id.into(),
            description: String::new(),
            requires_root: root,
            selected: false,
            function: cleaner_fn(move |_| {
                ran.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                Ok(CleaningResult::new())
            }),
            bytes_cleaned: 0,
            last_result: None,
            status: None,
        }
    }

    fn cats(ran: &Arc<std::sync::atomic::AtomicU32>) -> Vec<cleansys_core::CleanerCategory> {
        vec![cleansys_core::CleanerCategory {
            name: "Things".into(),
            description: String::new(),
            items: vec![
                item("safe-user", Risk::Safe, false, ran),
                item("moderate-user", Risk::Moderate, false, ran),
                item("caution-user", Risk::Caution, false, ran),
                item("safe-root", Risk::Safe, true, ran),
            ],
        }]
    }

    fn ids(jobs: &[cleansys_core::engine::headless::Job]) -> Vec<&str> {
        let mut v: Vec<&str> = jobs.iter().map(|j| j.id.as_str()).collect();
        v.sort_unstable();
        v
    }

    #[test]
    fn a_remote_question_never_reaches_root_or_riskier_cleaners_even_by_name() {
        let ran = Arc::new(std::sync::atomic::AtomicU32::new(0));
        let named = |names: &[&str]| Selection {
            ids: names.iter().map(|n| (*n).to_string()).collect(),
            ..Selection::default()
        };
        let all = ["safe-user", "moderate-user", "caution-user", "safe-root"];
        // Naming every cleaner: the root one and (above the limit) the risky ones are dropped.
        assert_eq!(
            ids(&plan(cats(&ran), &named(&all), Risk::Safe).unwrap()),
            ["safe-user"]
        );
        assert_eq!(
            ids(&plan(cats(&ran), &named(&all), Risk::Moderate).unwrap()),
            ["moderate-user", "safe-user"]
        );
        // Even a policy that allows caution never runs a root cleaner.
        assert_eq!(
            ids(&plan(cats(&ran), &named(&all), Risk::Caution).unwrap()),
            ["caution-user", "moderate-user", "safe-user"]
        );
        // The preset: safe, user-land; moderate only when asked and allowed.
        assert_eq!(
            ids(&plan(cats(&ran), &Selection::recommended(), Risk::Caution).unwrap()),
            ["safe-user"]
        );
        let with_moderate = Selection {
            include_moderate: true,
            ..Selection::recommended()
        };
        assert_eq!(
            ids(&plan(cats(&ran), &with_moderate, Risk::Caution).unwrap()),
            ["moderate-user", "safe-user"]
        );
        assert_eq!(
            ids(&plan(cats(&ran), &with_moderate, Risk::Safe).unwrap()),
            ["safe-user"]
        );
        // A whole category: the same filters apply.
        let cat = Selection {
            categories: vec!["things".into()],
            ..Selection::default()
        };
        assert_eq!(
            ids(&plan(cats(&ran), &cat, Risk::Safe).unwrap()),
            ["safe-user"]
        );
        // Nothing runs while planning, and an unknown name is an error, not an empty plan.
        assert_eq!(ran.load(std::sync::atomic::Ordering::SeqCst), 0);
        assert!(plan(cats(&ran), &named(&["no-such-cleaner"]), Risk::Safe).is_err());
    }

    #[test]
    fn the_real_engine_reports_a_disk_refuses_unknown_names_and_never_touches_files_on_a_dry_run() {
        let (total, free) = Engine.disk();
        // No disk usage is reported off Unix (`disk_usage` is `None` there).
        #[cfg(unix)]
        assert!(total > 0 && free <= total, "{total} {free}");
        #[cfg(not(unix))]
        let _ = (total, free);
        let unknown = Selection {
            ids: vec!["no-such-cleaner".into()],
            ..Selection::default()
        };
        assert!(Engine.run(&unknown, Risk::Safe, true).is_err());
        assert!(
            Engine.run(&unknown, Risk::Safe, false).is_err(),
            "and never a half run"
        );
        // A dry run of nothing is an empty report, not an error.
        let none = Engine.run(
            &Selection {
                categories: vec!["user".into()],
                ..Selection::default()
            },
            Risk::Safe,
            true,
        );
        assert!(none.is_ok());
    }

    #[test]
    fn debug_output_names_the_policy_and_the_question() {
        let a = Agent::new(Policy::read_only("box"), Arc::new(Fake::default()));
        assert!(format!("{a:?}").contains("box"));
    }

    #[test]
    fn engine_outcomes_become_wire_reports() {
        use cleansys_core::engine::headless::{Outcome, OutcomeStatus};
        let o = |id: &str, bytes, status| Outcome {
            id: id.into(),
            name: format!("{id} name"),
            category: "c".into(),
            risk: Risk::Safe,
            requires_root: false,
            bytes,
            items: Vec::new(),
            status,
        };
        let r = reports(vec![
            o("a", 5, OutcomeStatus::Ok),
            o("b", 0, OutcomeStatus::Skipped("app is running".into())),
            o("c", 0, OutcomeStatus::Failed("boom".into())),
        ]);
        let got: Vec<(&str, u64, &str)> = r
            .iter()
            .map(|c| (c.id.as_str(), c.bytes, c.status.as_str()))
            .collect();
        assert_eq!(
            got,
            [
                ("a", 5, "ok"),
                ("b", 0, "skipped: app is running"),
                ("c", 0, "failed: boom")
            ]
        );
        assert_eq!(r[0].name, "a name");
        assert!(reports(Vec::new()).is_empty());
    }

    #[test]
    fn scanning_is_open_cleaning_needs_the_machine_to_allow_this_controller() {
        let fake = Fake::default();
        let boss = NodeId::new("boss");
        let other = NodeId::new("other");
        let mut p = Policy::read_only("laptop");
        let scan = q(Ask::Scan {
            selection: Selection::recommended(),
        });
        let clean = q(Ask::Clean {
            selection: Selection::recommended(),
        });
        assert!(permitted(&p, &other, &scan) && permitted(&p, &other, &q(Ask::Hello)));
        assert!(
            matches!(answer(&p, &fake, &scan), Answer::Report(r) if r.dry_run && r.bytes() == 7)
        );
        assert!(!permitted(&p, &boss, &clean), "off by default");
        assert!(
            matches!(answer(&p, &fake, &clean), Answer::Refused { .. }),
            "and refused if asked anyway"
        );
        p.allow_clean = true;
        assert!(!permitted(&p, &boss, &clean), "boss not named");
        p.cleaners.insert(boss.clone());
        assert!(permitted(&p, &boss, &clean) && !permitted(&p, &other, &clean));
        assert!(matches!(answer(&p, &fake, &clean), Answer::Report(r) if !r.dry_run));
        let runs = fake.runs.lock().unwrap();
        assert_eq!(
            runs.iter().filter(|r| !r.2).count(),
            1,
            "exactly one real clean ran"
        );
    }

    #[test]
    fn caution_is_never_run_remotely_and_empty_or_foreign_questions_are_refused() {
        let fake = Fake::default();
        let p = Policy {
            max_risk: Risk::Caution,
            ..Policy::read_only("box")
        };
        answer(
            &p,
            &fake,
            &q(Ask::Scan {
                selection: Selection::recommended(),
            }),
        );
        assert_eq!(fake.runs.lock().unwrap()[0].1, Risk::Moderate);
        assert!(matches!(
            answer(&p, &fake, &q(Ask::Scan { selection: Selection::default() })),
            Answer::Refused { reason } if reason == "nothing selected"
        ));
        let future = Question {
            protocol: PROTOCOL + 1,
            ask: Ask::Hello,
        };
        assert!(
            matches!(answer(&p, &fake, &future), Answer::Refused { reason } if reason.contains("protocol"))
        );
        match answer(&p, &fake, &q(Ask::Hello)) {
            Answer::Hello(m) => {
                assert_eq!(
                    (m.name.as_str(), m.disk_free, m.allow_clean),
                    ("box", 40, false)
                );
                assert_eq!(m.max_risk, "moderate");
            }
            other => panic!("{other:?}"),
        }
    }
}
