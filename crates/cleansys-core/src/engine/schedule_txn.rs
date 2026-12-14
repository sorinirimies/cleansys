//! Changing the schedules is a **durable transaction**: adding, changing, pausing or
//! removing a schedule touches the saved list *and* the operating system's job
//! (systemd / cron / launchd / Task Scheduler), and a power cut between the two must not
//! leave them disagreeing.
//!
//! Before anything changes, the intent (what to do, and the list as it was) is written
//! atomically; every step's progress goes to a flushed log (church-saga `DurableSaga`).
//! A step that fails undoes the ones before it. If the process dies half way, the next
//! start finds the intent ([`recover_with`]) and **finishes** what was begun, or finishes
//! undoing it: steps already done are not repeated, the one that was running runs again
//! (every step is idempotent).

use std::sync::{Arc, Mutex};

use anyhow::{Context, Result, anyhow};
use serde::{Deserialize, Serialize};

use super::schedule::{InstalledJob, JobStore, Schedule};
use crate::resilience::{DurableSaga, SagaLog, run_now};

/// What is being done to the schedules.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum Op {
    /// Add or replace a schedule (by id).
    Upsert { schedule: Schedule },
    /// Remove the schedule with this id.
    Remove { id: String },
}

/// A transaction that was begun: written before the first step, cleared after the last.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Intent {
    /// Name of the run in the saga log (unique per attempt).
    pub run: String,
    /// The saved list as it was before: what an undo restores.
    pub before: Vec<Schedule>,
    pub op: Op,
}

impl Intent {
    /// A new transaction on `before`.
    pub fn new(before: Vec<Schedule>, op: Op) -> Self {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos());
        Self {
            run: format!("schedules-{nanos}-{}", std::process::id()),
            before,
            op,
        }
    }

    fn id(&self) -> &str {
        match &self.op {
            Op::Upsert { schedule } => &schedule.id,
            Op::Remove { id } => id,
        }
    }

    /// The saved list once the transaction is done.
    fn after(&self) -> Vec<Schedule> {
        match &self.op {
            Op::Upsert { schedule } => {
                let mut all = self.before.clone();
                super::schedule::upsert_in(&mut all, schedule);
                all
            }
            Op::Remove { id } => self
                .before
                .iter()
                .filter(|s| s.id != *id)
                .cloned()
                .collect(),
        }
    }

    /// The enabled schedule that is installed now (an undo installs it again).
    fn previous(&self) -> Option<Schedule> {
        self.before
            .iter()
            .find(|s| s.id == self.id() && s.enabled)
            .cloned()
    }
}

/// How a transaction ended.
#[derive(Debug)]
pub struct Done {
    /// The OS job that was installed (`None` when paused, removed, or finished after a restart).
    pub job: Option<InstalledJob>,
}

#[derive(Clone, Copy)]
enum Step {
    Save,
    Uninstall,
    Install,
}

impl Step {
    fn name(self) -> &'static str {
        match self {
            Self::Save => "save the schedules",
            Self::Uninstall => "remove the current job",
            Self::Install => "install the job",
        }
    }
}

type Fut<'a> = std::pin::Pin<Box<dyn std::future::Future<Output = Result<(), String>> + Send + 'a>>;

fn msg(e: &anyhow::Error) -> String {
    format!("{e:#}")
}

/// How an attempt ended.
enum End {
    Done(Done),
    /// A step failed and everything before it was undone: `String` says what failed.
    Undone(String),
    /// A step failed and not everything could be undone: the intent stays for the next start.
    Stuck(String),
}

/// Run (or resume) `intent` against `store`, logging to `log`. `Err` is for a log that is
/// unusable (nothing was run).
fn execute(store: &dyn JobStore, log: Arc<dyn SagaLog>, intent: &Intent) -> Result<End> {
    let after = intent.after();
    let previous = intent.previous();
    let id = intent.id().to_string();
    let installed: Mutex<Option<InstalledJob>> = Mutex::new(None);

    let steps: &[Step] = match intent.op {
        Op::Upsert { .. } => &[Step::Save, Step::Uninstall, Step::Install],
        Op::Remove { .. } => &[Step::Uninstall, Step::Save],
    };

    let action = |step: Step| {
        let (after, id, installed) = (&after, &id, &installed);
        let op = &intent.op;
        move |(): ()| -> Fut<'_> {
            Box::pin(async move {
                match step {
                    Step::Save => store.save(after).map_err(|e| msg(&e)),
                    Step::Uninstall => store.uninstall(id).map_err(|e| msg(&e)),
                    Step::Install => {
                        let Op::Upsert { schedule } = op else {
                            return Ok(());
                        };
                        if !schedule.enabled {
                            return Ok(());
                        }
                        match store.install(schedule) {
                            Ok(job) => {
                                *installed
                                    .lock()
                                    .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(job);
                                Ok(())
                            }
                            Err(e) => {
                                // Whatever the failed install wrote (unit files, a crontab line) goes.
                                let _ = store.uninstall(id);
                                Err(msg(&e))
                            }
                        }
                    }
                }
            })
        }
    };
    let undo = |step: Step| {
        let (id, before, previous) = (&id, &intent.before, &previous);
        move |(): ()| -> Fut<'_> {
            Box::pin(async move {
                match step {
                    Step::Save => store.save(before).map_err(|e| msg(&e)),
                    Step::Uninstall => match previous {
                        Some(p) => store.install(p).map(|_| ()).map_err(|e| msg(&e)),
                        None => Ok(()),
                    },
                    Step::Install => store.uninstall(id).map_err(|e| msg(&e)),
                }
            })
        }
    };

    let mut saga: Option<DurableSaga<'_, (), (), String>> = None;
    for &step in steps {
        saga = Some(match saga {
            None => DurableSaga::start(
                &intent.run,
                Arc::clone(&log),
                step.name(),
                action(step),
                undo(step),
            )
            .map_err(|e| anyhow!("the schedule log: {e:?}"))?,
            Some(s) => s.then(step.name(), action(step), undo(step)),
        });
    }
    let saga = saga.ok_or_else(|| anyhow!("a transaction without steps"))?;
    let outcome = run_now(saga.run(())).map_err(|e| {
        anyhow!("the schedule log does not fit this change ({e:?}); check `cleansys schedule list`")
    })?;
    let undone = outcome.fully_compensated();
    let leftovers: Vec<String> = outcome
        .compensation_failures
        .iter()
        .map(|c| format!("{}: {}", c.step, c.error))
        .collect();
    Ok(match outcome.result {
        Ok(()) => End::Done(Done {
            job: installed
                .into_inner()
                .unwrap_or_else(std::sync::PoisonError::into_inner),
        }),
        Err(f) if undone => End::Undone(format!("{}: {}", f.step, f.error)),
        Err(f) => End::Stuck(format!(
            "{}: {} (could not undo: {})",
            f.step,
            f.error,
            leftovers.join("; ")
        )),
    })
}

/// Do `op` on the schedules in `store`: all or nothing, and resumable after a crash.
pub fn transact(store: &dyn JobStore, op: Op) -> Result<Done> {
    // A previous change that a crash cut short is finished first, so two never interleave.
    recover_with(store)?;
    let intent = Intent::new(store.load(), op);
    store.write_intent(&intent)?;
    match execute(store, store.saga_log(), &intent)? {
        End::Done(d) => {
            store.clear_intent()?;
            Ok(d)
        }
        End::Undone(why) => {
            store.clear_intent()?;
            Err(anyhow!("{why} (nothing was changed)"))
        }
        End::Stuck(why) => Err(anyhow!("{why}; the next start finishes undoing")),
    }
}

/// What [`recover_with`] found.
#[derive(Debug, PartialEq, Eq)]
pub enum Recovered {
    /// A change that a crash cut short, finished now.
    Completed(String),
    /// …or undone now (it had failed before the crash).
    Undone(String),
}

/// Finish what a crash left half done, if anything: call at start-up.
pub fn recover_with(store: &dyn JobStore) -> Result<Option<Recovered>> {
    let Some(intent) = store.read_intent()? else {
        return Ok(None);
    };
    let what = match &intent.op {
        Op::Upsert { schedule } => format!("saving schedule `{}`", schedule.id),
        Op::Remove { id } => format!("removing schedule `{id}`"),
    };
    match execute(store, store.saga_log(), &intent).with_context(|| format!("finishing {what}"))? {
        End::Done(_) => {
            store.clear_intent()?;
            Ok(Some(Recovered::Completed(what)))
        }
        End::Undone(_) => {
            store.clear_intent()?;
            Ok(Some(Recovered::Undone(what)))
        }
        End::Stuck(why) => Err(anyhow!("finishing {what}: {why}")),
    }
}
