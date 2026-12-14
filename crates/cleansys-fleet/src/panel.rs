//! The state behind a "Machines" screen: which machine is highlighted, a clean waiting for
//! its confirmation, and why there is no fleet yet. The TUI (`M`), the GUI and the web UI
//! (`/machines`) each draw this one state machine, so they behave the same.

use crate::client::{Controller, Kind, MachineView, Snapshot};
use crate::config::FleetConfig;
use crate::identity::Home;
use crate::protocol::Selection;

/// A clean that is waiting for the user to say yes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PendingClean {
    /// The machines it would run on: up, and allowing this controller to clean.
    pub machines: Vec<String>,
}

/// See the module docs.
#[derive(Debug)]
pub struct Panel {
    config: FleetConfig,
    ctl: Option<Controller>,
    /// Why there is no controller (the message names the command that fixes it).
    pub problem: Option<String>,
    /// The highlighted machine.
    pub cursor: usize,
    /// A clean waiting for confirmation.
    pub pending: Option<PendingClean>,
    /// What the last action did, for a status line.
    pub message: Option<String>,
}

impl Panel {
    /// Open the saved fleet. With no fleet set up (or no identity yet) the panel still exists
    /// and says what to do ([`Self::problem`]); nothing connects until it can.
    pub fn open() -> Self {
        let (config, ctl, problem) = match Home::default_dir().and_then(|home| {
            let config = FleetConfig::load(&home)?;
            Ok((config, home))
        }) {
            Ok((config, home)) => match Controller::open(&config, &home) {
                Ok(c) => (config, Some(c), None),
                Err(e) => (config, None, Some(format!("{e:#}"))),
            },
            Err(e) => (FleetConfig::default(), None, Some(format!("{e:#}"))),
        };
        Self {
            config,
            ctl,
            problem,
            cursor: 0,
            pending: None,
            message: None,
        }
    }

    /// A panel with no fleet and a reason (what a screen shows when nothing is set up).
    pub fn with_problem(problem: String) -> Self {
        Self {
            config: FleetConfig::default(),
            ctl: None,
            problem: Some(problem),
            cursor: 0,
            pending: None,
            message: None,
        }
    }

    /// A panel over a controller made elsewhere (the tests).
    pub fn with_controller(config: FleetConfig, ctl: Controller) -> Self {
        Self {
            config,
            ctl: Some(ctl),
            problem: None,
            cursor: 0,
            pending: None,
            message: None,
        }
    }

    /// The machines now (empty without a fleet).
    pub fn snapshot(&self) -> Snapshot {
        self.ctl
            .as_ref()
            .map(Controller::snapshot)
            .unwrap_or_default()
    }

    /// Changes whenever the screen needs redrawing.
    pub fn generation(&self) -> u64 {
        self.ctl.as_ref().map_or(0, Controller::generation)
    }

    /// This machine's name in the fleet (what the others call it).
    pub fn me(&self) -> String {
        self.config.node_name()
    }

    /// The broker, for the header.
    pub fn broker(&self) -> &str {
        &self.config.broker
    }

    /// Is anything being asked right now?
    pub fn busy(&self) -> bool {
        self.ctl.as_ref().is_some_and(Controller::busy)
    }

    /// The highlighted machine.
    pub fn selected(&self) -> Option<MachineView> {
        self.snapshot().machines.into_iter().nth(self.cursor)
    }

    /// Move the highlight (clamped to the machines).
    pub fn move_cursor(&mut self, delta: i32) {
        let n = self.snapshot().machines.len();
        if n == 0 {
            self.cursor = 0;
            return;
        }
        let at = i64::try_from(self.cursor).unwrap_or(0) + i64::from(delta);
        self.cursor = usize::try_from(at.clamp(0, i64::try_from(n - 1).unwrap_or(0))).unwrap_or(0);
    }

    /// Highlight machine `i` (ignored when out of range).
    pub fn select(&mut self, i: usize) {
        if i < self.snapshot().machines.len() {
            self.cursor = i;
        }
    }

    fn names(&self) -> Vec<String> {
        self.snapshot()
            .machines
            .into_iter()
            .map(|m| m.name)
            .collect()
    }

    /// Ask every machine to describe itself again.
    pub fn refresh(&mut self) {
        self.message = None;
        if let Some(c) = &self.ctl {
            c.refresh(&self.names());
        }
    }

    /// Scan the recommended cleaners on every machine (a dry run; nothing is deleted).
    pub fn scan_all(&mut self) {
        self.pending = None;
        let Some(c) = &self.ctl else { return };
        let n = c.scan(&self.names(), &Selection::recommended());
        self.message = Some(if n == 0 {
            "Every machine is still busy with the last question.".into()
        } else {
            "Scanning every machine (nothing is deleted)…".into()
        });
    }

    /// [`Self::scan_all`], and whether any machine was asked (`false`: all busy).
    pub fn scan_all_and_report(&mut self) -> bool {
        self.scan_all();
        self.message
            .as_deref()
            .is_some_and(|m| m.starts_with("Scanning"))
    }

    /// Ask for confirmation to clean the recommended cleaners on the machines that are up and
    /// allow this controller. Says so when there are none.
    pub fn request_clean(&mut self) {
        self.message = None;
        let me = self.me();
        let machines: Vec<String> = self
            .snapshot()
            .machines
            .into_iter()
            .filter(|m| {
                m.state == church_actor::PeerState::Up
                    && m.busy.is_none()
                    && m.info
                        .as_ref()
                        .is_some_and(|i| i.allow_clean && i.cleaners.contains(&me))
            })
            .map(|m| m.name)
            .collect();
        if machines.is_empty() {
            self.message = Some(format!(
                "No machine that is up allows `{me}` to clean it (cleansys-fleet agent --allow-clean --controller {me}). Scanning is always open."
            ));
            return;
        }
        self.pending = Some(PendingClean { machines });
    }

    /// Yes: clean the recommended cleaners on the machines named in the confirmation.
    pub fn confirm_clean(&mut self) {
        let Some(p) = self.pending.take() else { return };
        if let Some(c) = &self.ctl {
            let n = c.clean(&p.machines, &Selection::recommended());
            self.message = Some(if n == 0 {
                "Those machines are busy with the last question: ask again in a moment.".into()
            } else {
                format!("Cleaning {}…", p.machines.join(", "))
            });
        }
    }

    /// No: drop the confirmation.
    pub fn cancel(&mut self) {
        self.pending = None;
    }

    /// Total freed or found, for the header: `(scanned, freed)`.
    pub fn totals(&self) -> (u64, u64) {
        let s = self.snapshot();
        (s.bytes(Kind::Scan), s.bytes(Kind::Clean))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_header_facts_come_from_the_saved_config() {
        let p = Panel {
            config: FleetConfig {
                broker: "mqtt.lan:1884".into(),
                name: Some("desk".into()),
                ..FleetConfig::default()
            },
            ..Panel::with_problem("x".into())
        };
        assert_eq!((p.broker(), p.me().as_str()), ("mqtt.lan:1884", "desk"));
    }

    #[test]
    fn without_a_fleet_the_panel_says_what_to_do_and_every_action_is_harmless() {
        let d = tempfile::tempdir().unwrap();
        // Nothing saved in an empty home: not set up.
        let home = Home::new(d.path());
        let err = Controller::open(&FleetConfig::load(&home).unwrap(), &home)
            .unwrap_err()
            .to_string();
        assert!(err.contains("setup"), "{err}");
        let mut p = Panel::with_problem(err);
        p.cursor = 3;
        assert!(p.snapshot().machines.is_empty());
        assert_eq!(p.generation(), 0);
        p.move_cursor(5);
        assert_eq!(p.cursor, 0, "no machines: the cursor stays home");
        p.refresh();
        p.scan_all();
        p.request_clean();
        assert!(p.pending.is_none() && !p.busy());
        assert!(
            p.message
                .as_deref()
                .is_some_and(|m| m.contains("No machine"))
        );
        p.confirm_clean();
        p.select(2);
        assert!(p.selected().is_none());
    }
}
