//! `CleanSys` fleet: scan and clean **all your machines** from one place.
//!
//! - Every machine runs an **service** ([`service`]): an actor that answers one question at a
//!   time, under a [`Policy`](service::Policy) decided on that machine (scan is open;
//!   cleaning is off unless the machine names the controller; never root, never `caution`).
//! - Any number of **controllers** ([`fleet::Fleet`]) ask all machines side by side: the
//!   CLI today, the TUI, GUI and web later; several at once is fine (each machine's service
//!   serialises them).
//! - Between machines: [church-actor](https://github.com/sorinirimies/church) nodes over
//!   **MQTT** (a broker every machine can reach, TCP or TLS), every frame signed with a
//!   shared key (HMAC-SHA256): without the key a node can't even be asked.
//! - [`protocol`]: the questions and answers, versioned JSON.

pub mod fleet;
pub mod protocol;
pub mod service;
