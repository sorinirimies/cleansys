//! What a controller asks a machine and what the machine answers, as JSON on the wire.
//!
//! The wire format is versioned ([`PROTOCOL`]): a machine answers a question of another
//! version with [`Answer::Refused`] instead of guessing what it meant.

use church_actor::{Codec, CodecError};
use serde::{Deserialize, Serialize};

/// Version of the questions and answers. Bump when their meaning changes.
pub const PROTOCOL: u32 = 1;

/// The name a machine's service is exposed under on its node.
pub const SERVICE: &str = "cleansys";

/// Which cleaners to run. Deliberately smaller than the CLI's selection: no `all`, no
/// "ticked last time", and never a root cleaner (a service runs as its user).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Selection {
    /// The recommended preset: safe, user-land cleaners.
    pub recommended: bool,
    /// With `recommended`: moderate-risk cleaners too.
    #[serde(default)]
    pub include_moderate: bool,
    /// Exact cleaner ids (`cleansys list`).
    #[serde(default)]
    pub ids: Vec<String>,
    /// Whole categories (case-insensitive).
    #[serde(default)]
    pub categories: Vec<String>,
}

impl Selection {
    /// The recommended preset.
    pub fn recommended() -> Self {
        Self {
            recommended: true,
            ..Self::default()
        }
    }

    /// Nothing is picked.
    pub fn is_empty(&self) -> bool {
        !self.recommended && self.ids.is_empty() && self.categories.is_empty()
    }
}

/// A question to a machine.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Question {
    /// [`PROTOCOL`] of the asker.
    pub protocol: u32,
    pub ask: Ask,
}

impl Question {
    pub fn new(ask: Ask) -> Self {
        Self {
            protocol: PROTOCOL,
            ask,
        }
    }
}

/// What is asked.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "ask", rename_all = "snake_case")]
pub enum Ask {
    /// Who are you, how full is your disk, what may I ask of you?
    Hello,
    /// Measure what the selection would free (deletes nothing).
    Scan { selection: Selection },
    /// Clean the selection. Refused unless the machine allows cleaning by this controller.
    Clean { selection: Selection },
}

/// A machine's answer.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "answer", rename_all = "snake_case")]
pub enum Answer {
    Hello(Machine),
    Report(Report),
    /// Not done, and why (cleaning not allowed, nothing selected, another version, ...).
    Refused {
        reason: String,
    },
}

/// A machine, as it describes itself.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Machine {
    /// Its node name.
    pub name: String,
    pub os: String,
    /// cleansys version of the service.
    pub version: String,
    pub disk_total: u64,
    pub disk_free: u64,
    /// Cleaning is on at all.
    pub allow_clean: bool,
    /// Controllers allowed to clean (the machine decides; asking anyway is refused).
    pub cleaners: Vec<String>,
    /// The riskiest cleaners it will run (`safe` or `moderate`).
    pub max_risk: String,
}

/// What a scan or a clean did on one machine.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Report {
    pub machine: String,
    /// `true` for a scan (nothing was deleted).
    pub dry_run: bool,
    pub cleaners: Vec<CleanerReport>,
}

impl Report {
    /// Bytes freed (or that would be freed).
    pub fn bytes(&self) -> u64 {
        self.cleaners.iter().map(|c| c.bytes).sum()
    }
}

/// One cleaner's part of a [`Report`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CleanerReport {
    pub id: String,
    pub name: String,
    pub bytes: u64,
    /// `ok`, `skipped: <why>` or `failed: <why>`.
    pub status: String,
}

/// JSON for any serde type: the codec of questions and answers.
pub struct Json<T>(std::marker::PhantomData<fn() -> T>);

impl<T> std::fmt::Debug for Json<T> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Json")
    }
}

impl<T> Json<T> {
    pub fn new() -> Self {
        Self(std::marker::PhantomData)
    }
}

impl<T> Default for Json<T> {
    fn default() -> Self {
        Self::new()
    }
}

impl<T: Serialize + for<'de> Deserialize<'de> + 'static> Codec<T> for Json<T> {
    fn encode(&self, m: &T) -> Vec<u8> {
        serde_json::to_vec(m).unwrap_or_default()
    }

    fn decode(&self, bytes: &[u8]) -> Result<T, CodecError> {
        serde_json::from_slice(bytes).map_err(|e| CodecError(e.to_string()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn questions_and_answers_survive_the_wire() {
        let c = Json::<Question>::new();
        for ask in [
            Ask::Hello,
            Ask::Scan {
                selection: Selection::recommended(),
            },
            Ask::Clean {
                selection: Selection {
                    ids: vec!["dev-cargo".into()],
                    ..Selection::default()
                },
            },
        ] {
            let q = Question::new(ask);
            assert_eq!(c.decode(&c.encode(&q)).unwrap(), q);
        }
        let a = Json::<Answer>::new();
        let r = Answer::Refused {
            reason: "no".into(),
        };
        assert_eq!(a.decode(&a.encode(&r)).unwrap(), r);
        assert!(a.decode(b"{not json").is_err());
    }

    #[test]
    fn the_wire_format_is_stable() {
        let q = Question::new(Ask::Scan {
            selection: Selection::recommended(),
        });
        let s = String::from_utf8(Json::<Question>::new().encode(&q)).unwrap();
        assert_eq!(
            s,
            r#"{"protocol":1,"ask":{"ask":"scan","selection":{"recommended":true,"include_moderate":false,"ids":[],"categories":[]}}}"#
        );
        assert!(Selection::default().is_empty() && !Selection::recommended().is_empty());
    }
}
