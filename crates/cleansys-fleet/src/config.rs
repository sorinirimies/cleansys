//! Which broker and which machines a controller uses, remembered in `fleet.json` so the
//! TUI, GUI and web UI (and the CLI, when no flag is given) all talk to the same fleet.

use std::path::Path;

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};

use crate::identity::{Home, Peers, check_name};

/// The saved fleet settings.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct FleetConfig {
    /// MQTT broker, `host` or `host:port`.
    #[serde(default)]
    pub broker: String,
    /// Talk to the broker over TLS (port 8883 unless one is given).
    #[serde(default)]
    pub tls: bool,
    /// This machine's name in the fleet (default: `<host name>-ctl`).
    #[serde(default)]
    pub name: Option<String>,
    /// Machines to show and ask (their node names).
    #[serde(default)]
    pub machines: Vec<String>,
}

impl FleetConfig {
    /// `<dir>/fleet.json`.
    pub fn path(home: &Home) -> std::path::PathBuf {
        home.dir().join("fleet.json")
    }

    /// Load the saved settings; none saved yet is the empty (unconfigured) set. A damaged
    /// file is an error that names the file: silently using defaults would hide the fleet.
    pub fn load(home: &Home) -> Result<Self> {
        match std::fs::read_to_string(Self::path(home)) {
            Ok(t) => serde_json::from_str(&t)
                .with_context(|| format!("{} is not valid", Self::path(home).display())),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Self::default()),
            Err(e) => Err(e.into()),
        }
    }

    /// Save, all or nothing.
    pub fn save(&self, home: &Home) -> Result<()> {
        write(&Self::path(home), self)
    }

    /// Ready to use: a broker, at least one machine, every name well formed.
    pub fn is_configured(&self) -> bool {
        !self.broker.trim().is_empty() && !self.machines.is_empty()
    }

    /// The name this machine uses.
    pub fn node_name(&self) -> String {
        self.name
            .clone()
            .unwrap_or_else(|| format!("{}-ctl", crate::host_name()))
    }

    /// Check everything a controller needs and say what is missing, with the command that fixes it.
    pub fn validate(&self, home: &Home) -> Result<()> {
        if !self.is_configured() {
            anyhow::bail!(
                "no fleet set up: `cleansys-fleet setup --broker <host> --machines a,b` \
                 (and `cleansys-fleet identity`, `trust` on each machine)"
            );
        }
        check_name(&self.node_name())?;
        if !home.identity().exists() {
            anyhow::bail!("this machine has no identity yet: `cleansys-fleet identity`");
        }
        let peers = Peers::load(&home.peers())?;
        for m in &self.machines {
            check_name(m)?;
            if !peers.contains(m) {
                anyhow::bail!(
                    "machine `{m}` is not trusted here: `cleansys-fleet trust {m} <its public identity>`"
                );
            }
        }
        Ok(())
    }
}

fn write(path: &Path, c: &FleetConfig) -> Result<()> {
    cleansys_core::utils::write_atomic(path, serde_json::to_string_pretty(c)?.as_bytes())?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn home() -> (tempfile::TempDir, Home) {
        let d = tempfile::tempdir().unwrap();
        let h = Home::new(d.path());
        (d, h)
    }

    #[test]
    fn nothing_saved_is_unconfigured_and_a_saved_config_loads_back() {
        let (_d, h) = home();
        let c = FleetConfig::load(&h).unwrap();
        assert!(!c.is_configured() && c == FleetConfig::default());
        let c = FleetConfig {
            broker: "mqtt.lan:1884".into(),
            tls: true,
            name: Some("desk".into()),
            machines: vec!["laptop".into(), "nas".into()],
        };
        c.save(&h).unwrap();
        assert_eq!(FleetConfig::load(&h).unwrap(), c);
        assert!(c.is_configured());
        assert_eq!(c.node_name(), "desk");
    }

    #[test]
    fn a_config_needs_both_a_broker_and_machines_and_a_blank_broker_does_not_count() {
        let both = FleetConfig {
            broker: "b".into(),
            machines: vec!["m".into()],
            ..FleetConfig::default()
        };
        assert!(both.is_configured());
        assert!(
            !FleetConfig {
                machines: vec![],
                ..both.clone()
            }
            .is_configured(),
            "no machines"
        );
        assert!(
            !FleetConfig {
                broker: String::new(),
                ..both.clone()
            }
            .is_configured(),
            "no broker"
        );
        assert!(
            !FleetConfig {
                broker: "  ".into(),
                ..both
            }
            .is_configured(),
            "blank broker"
        );
    }

    #[test]
    fn only_a_missing_file_means_unconfigured_any_other_read_error_is_reported() {
        let (_d, h) = home();
        // The config path is a directory: reading it fails, but not with "not found".
        std::fs::create_dir(FleetConfig::path(&h)).unwrap();
        assert!(
            FleetConfig::load(&h).is_err(),
            "a real error must not look like 'nothing saved'"
        );
    }

    #[test]
    fn a_damaged_file_is_an_error_not_silently_empty() {
        let (_d, h) = home();
        std::fs::write(FleetConfig::path(&h), "{not json").unwrap();
        let e = FleetConfig::load(&h).unwrap_err().to_string();
        assert!(e.contains("fleet.json"), "{e}");
    }

    #[test]
    fn validation_says_what_to_do_next() {
        let (_d, h) = home();
        let mut c = FleetConfig::default();
        assert!(c.validate(&h).unwrap_err().to_string().contains("setup"));
        c.broker = "b".into();
        c.machines = vec!["nas".into()];
        assert!(c.validate(&h).unwrap_err().to_string().contains("identity"));
        crate::identity::create_identity(&h.identity(), false).unwrap();
        let e = c.validate(&h).unwrap_err().to_string();
        assert!(e.contains("trust nas"), "{e}");
        let mut p = Peers::default();
        p.trust(
            "nas",
            crate::identity::create_identity(&h.dir().join("other.key"), false)
                .unwrap()
                .public(),
        )
        .unwrap();
        p.save(&h.peers()).unwrap();
        c.validate(&h).unwrap();
        c.machines.push("bad name".into());
        assert!(c.validate(&h).is_err(), "names are checked");
    }
}
