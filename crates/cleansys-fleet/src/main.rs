//! `cleansys-fleet`: run the agent on each machine, ask all of them from any one.
//!
//! ```text
//! cleansys-fleet key                         # once: make the shared key, copy it to every machine
//! cleansys-fleet agent --broker mqtt.lan     # on every machine (read-only by default)
//! cleansys-fleet agent --broker mqtt.lan --allow-clean --controller desk
//! cleansys-fleet status --broker mqtt.lan --machines laptop,desk,nas
//! cleansys-fleet scan   --broker mqtt.lan --machines laptop,desk --recommended
//! cleansys-fleet clean  --broker mqtt.lan --machines laptop,desk --recommended
//! ```

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use anyhow::{Context, Result, bail};
use church_actor::{Authenticated, MqttTransport, NodeId, mqtt_client::TlsOptions};
use clap::{Args, Parser, Subcommand};
use cleansys_core::{Risk, format_size};
use cleansys_fleet::agent::{Engine, Policy};
use cleansys_fleet::fleet::serve_with;
use cleansys_fleet::fleet::{Fleet, Reached};
use cleansys_fleet::protocol::{Answer, Ask, Selection};

/// Scan and clean all your machines from one place.
#[derive(Debug, Parser)]
#[command(name = "cleansys-fleet", version, about)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Debug, Subcommand)]
enum Command {
    /// Make a new shared key (32 random bytes) at --key-file; copy it to every machine.
    Key {
        #[arg(long)]
        key_file: Option<PathBuf>,
        /// Replace an existing key (every machine then needs the new one).
        #[arg(long)]
        force: bool,
    },
    /// Answer questions from controllers until stopped (run it on every machine).
    Agent {
        #[command(flatten)]
        net: Net,
        /// Allow cleaning (by the --controller nodes only). Without it: scan only.
        #[arg(long)]
        allow_clean: bool,
        /// A controller allowed to clean (repeatable).
        #[arg(long = "controller")]
        controllers: Vec<String>,
        /// The riskiest cleaners to run: safe or moderate (caution is never run remotely).
        #[arg(long, default_value = "safe")]
        max_risk: String,
    },
    /// Who is there: disk, version, what each machine allows.
    Status(Ask_),
    /// What a selection would free on every machine (deletes nothing).
    Scan(Ask_),
    /// Clean a selection on every machine that allows this controller to.
    Clean(Ask_),
}

/// Where the broker is and who this node is.
#[derive(Debug, Args)]
struct Net {
    /// MQTT broker, `host` or `host:port` (1883, or 8883 with --tls).
    #[arg(long, env = "CLEANSYS_FLEET_BROKER")]
    broker: String,
    /// Talk to the broker over TLS (its certificate is checked against the system's roots).
    #[arg(long)]
    tls: bool,
    /// This node's name (default: the host name).
    #[arg(long, env = "CLEANSYS_FLEET_NAME")]
    name: Option<String>,
    /// The shared key (default: ~/.config/cleansys/fleet.key).
    #[arg(long, env = "CLEANSYS_FLEET_KEY_FILE")]
    key_file: Option<PathBuf>,
}

#[derive(Debug, Args)]
#[allow(non_camel_case_types)]
struct Ask_ {
    #[command(flatten)]
    net: Net,
    /// Machines to ask, comma separated (their node names).
    #[arg(
        long,
        value_delimiter = ',',
        required = true,
        env = "CLEANSYS_FLEET_MACHINES"
    )]
    machines: Vec<String>,
    /// The recommended preset (safe, user-land cleaners).
    #[arg(long)]
    recommended: bool,
    /// With --recommended: moderate-risk cleaners too (if the machine allows them).
    #[arg(long)]
    moderate: bool,
    /// Cleaner ids (repeatable).
    #[arg(long = "id")]
    ids: Vec<String>,
    /// Whole categories (repeatable).
    #[arg(long = "category")]
    categories: Vec<String>,
    /// Seconds to wait for each machine.
    #[arg(long, default_value_t = 120)]
    wait: u64,
    /// Machine-readable output.
    #[arg(long)]
    json: bool,
}

impl Ask_ {
    fn selection(&self) -> Selection {
        Selection {
            recommended: self.recommended,
            include_moderate: self.moderate,
            ids: self.ids.clone(),
            categories: self.categories.clone(),
        }
    }
}

fn default_key_file() -> Result<PathBuf> {
    Ok(cleansys_core::settings::settings_dir()?.join("fleet.key"))
}

fn host_name() -> String {
    std::env::var("CLEANSYS_HOSTNAME")
        .or_else(|_| std::env::var("HOSTNAME"))
        .or_else(|_| std::env::var("COMPUTERNAME"))
        .ok()
        .or_else(|| std::fs::read_to_string("/etc/hostname").ok())
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "machine".to_string())
}

/// Read the shared key: hex, at least 32 bytes, not readable by others (Unix).
fn read_key(path: &Path) -> Result<Vec<u8>> {
    let text = std::fs::read_to_string(path).with_context(|| {
        format!(
            "no fleet key at {} — make one with `cleansys-fleet key` and copy it to every machine",
            path.display()
        )
    })?;
    let key = decode_hex(text.trim()).context("the fleet key is not hex")?;
    if key.len() < 32 {
        bail!("the fleet key is too short ({} bytes, need 32)", key.len());
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(path)?.permissions().mode();
        if mode & 0o077 != 0 {
            bail!(
                "{} can be read by other users (mode {:o}): `chmod 600 {}`",
                path.display(),
                mode & 0o777,
                path.display()
            );
        }
    }
    Ok(key)
}

fn decode_hex(s: &str) -> Option<Vec<u8>> {
    if !s.len().is_multiple_of(2) {
        return None;
    }
    (0..s.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(s.get(i..i + 2)?, 16).ok())
        .collect()
}

fn new_key(path: &Path, force: bool) -> Result<()> {
    if path.exists() && !force {
        bail!("{} exists already (--force replaces it)", path.display());
    }
    let mut key = [0u8; 32];
    getrandom::fill(&mut key).map_err(|e| anyhow::anyhow!("no random numbers: {e}"))?;
    let hex = key.iter().fold(String::with_capacity(64), |mut h, b| {
        use std::fmt::Write;
        let _ = write!(h, "{b:02x}");
        h
    });
    if let Some(d) = path.parent() {
        std::fs::create_dir_all(d)?;
    }
    #[cfg(unix)]
    {
        use std::io::Write;
        use std::os::unix::fs::OpenOptionsExt;
        let mut f = std::fs::OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .mode(0o600)
            .open(path)?;
        writeln!(f, "{hex}")?;
    }
    #[cfg(not(unix))]
    std::fs::write(path, format!("{hex}\n"))?;
    println!(
        "New fleet key at {}. Copy it (same path, mode 600) to every machine.",
        path.display()
    );
    Ok(())
}

/// The signed MQTT transport of node `name`.
fn transport(net: &Net, name: &str) -> Result<Authenticated<MqttTransport>> {
    let key = read_key(&net.key_file.clone().map_or_else(default_key_file, Ok)?)?;
    let (host, port) = match net.broker.rsplit_once(':') {
        Some((h, p)) => (h.to_string(), p.parse().context("bad broker port")?),
        None => (net.broker.clone(), if net.tls { 8883 } else { 1883 }),
    };
    let id = NodeId::new(name);
    let mqtt = if net.tls {
        MqttTransport::connect_tls(&id, &host, port, TlsOptions::new())
    } else {
        MqttTransport::connect(&id, &host, port)
    };
    Ok(Authenticated::new(mqtt, &id, &key))
}

fn risk(s: &str) -> Result<Risk> {
    match s {
        "safe" => Ok(Risk::Safe),
        "moderate" => Ok(Risk::Moderate),
        "caution" => bail!("caution cleaners are never run remotely"),
        other => bail!("unknown risk `{other}` (safe or moderate)"),
    }
}

async fn ask(a: &Ask_, what: Ask) -> Result<()> {
    if !matches!(what, Ask::Hello) && a.selection().is_empty() {
        bail!("nothing selected: --recommended, --id or --category");
    }
    let name = a
        .net
        .name
        .clone()
        .unwrap_or_else(|| format!("{}-ctl", host_name()));
    let machines = a.machines.iter().map(|m| NodeId::new(m)).collect();
    let fleet = Fleet::new(&name, transport(&a.net, &name)?, machines);
    let answers = fleet.ask_all(what, Duration::from_secs(a.wait)).await;
    if a.json {
        let v: Vec<_> = answers
            .iter()
            .map(|(m, r)| {
                serde_json::json!({
                    "machine": m.as_str(),
                    "reached": match r {
                        Reached::Answered(ans) => serde_json::to_value(ans).unwrap_or_default(),
                        Reached::Denied => serde_json::json!({"answer": "denied"}),
                        Reached::Unreachable(e) => serde_json::json!({"answer": "unreachable", "why": e}),
                    }
                })
            })
            .collect();
        println!("{}", serde_json::to_string_pretty(&v)?);
        return Ok(());
    }
    let mut total = 0;
    for (m, r) in &answers {
        match r {
            Reached::Answered(Answer::Hello(h)) => println!(
                "{:<16} {} · cleansys {} · {} free of {} · clean: {}",
                h.name,
                h.os,
                h.version,
                format_size(h.disk_free),
                format_size(h.disk_total),
                if h.allow_clean && h.cleaners.iter().any(|c| c == &name) {
                    format!("yes (up to {})", h.max_risk)
                } else {
                    "no".to_string()
                }
            ),
            Reached::Answered(Answer::Report(rep)) => {
                total += rep.bytes();
                println!(
                    "{:<16} {} {}",
                    m.as_str(),
                    format_size(rep.bytes()),
                    if rep.dry_run { "can be freed" } else { "freed" }
                );
                for c in rep
                    .cleaners
                    .iter()
                    .filter(|c| c.bytes > 0 || c.status != "ok")
                {
                    println!(
                        "    {:>10}  {}  {}",
                        format_size(c.bytes),
                        c.name,
                        if c.status == "ok" { "" } else { &c.status }
                    );
                }
            }
            Reached::Answered(Answer::Refused { reason }) => {
                println!("{:<16} refused: {reason}", m.as_str());
            }
            Reached::Denied => println!(
                "{:<16} not allowed: start its agent with --allow-clean --controller {name}",
                m.as_str()
            ),
            Reached::Unreachable(e) => println!("{:<16} unreachable ({e})", m.as_str()),
        }
    }
    if answers
        .iter()
        .any(|(_, r)| matches!(r, Reached::Answered(Answer::Report(_))))
    {
        println!("{:<16} {}", "total", format_size(total));
    }
    Ok(())
}

#[tokio::main]
async fn main() -> Result<()> {
    let cli = Cli::parse();
    match cli.command {
        Command::Key { key_file, force } => {
            new_key(&key_file.map_or_else(default_key_file, Ok)?, force)
        }
        Command::Agent {
            net,
            allow_clean,
            controllers,
            max_risk,
        } => {
            if allow_clean && controllers.is_empty() {
                bail!("--allow-clean needs at least one --controller (who may clean this machine)");
            }
            let name = net.name.clone().unwrap_or_else(host_name);
            let policy = Policy {
                name: name.clone(),
                cleaners: controllers.iter().map(|c| NodeId::new(c)).collect(),
                allow_clean,
                max_risk: risk(&max_risk)?,
            };
            let seen = cleansys_core::settings::settings_dir()
                .ok()
                .map(|d| d.join("fleet-seen.bin"));
            let _agent = serve_with(transport(&net, &name)?, policy, Arc::new(Engine), seen);
            eprintln!(
                "cleansys agent `{name}` on {}: {}",
                net.broker,
                if allow_clean {
                    format!(
                        "scan, and clean (up to {max_risk}) for {}",
                        controllers.join(", ")
                    )
                } else {
                    "scan only".to_string()
                }
            );
            tokio::signal::ctrl_c().await?;
            Ok(())
        }
        Command::Status(a) => ask(&a, Ask::Hello).await,
        Command::Scan(a) => {
            let s = a.selection();
            ask(&a, Ask::Scan { selection: s }).await
        }
        Command::Clean(a) => {
            let s = a.selection();
            ask(&a, Ask::Clean { selection: s }).await
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_are_hex_long_enough_and_private() {
        assert_eq!(decode_hex("00ff10"), Some(vec![0, 255, 16]));
        assert_eq!(decode_hex("0"), None);
        assert_eq!(decode_hex("zz"), None);
        let d = std::env::temp_dir().join(format!("cs-fleet-key-{}", std::process::id()));
        let p = d.join("fleet.key");
        new_key(&p, false).unwrap();
        assert!(new_key(&p, false).is_err(), "never replaced by accident");
        assert_eq!(read_key(&p).unwrap().len(), 32);
        std::fs::write(&p, "abcd\n").unwrap();
        assert!(read_key(&p).unwrap_err().to_string().contains("too short"));
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            new_key(&p, true).unwrap();
            std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o644)).unwrap();
            assert!(read_key(&p).unwrap_err().to_string().contains("chmod 600"));
        }
        std::fs::remove_dir_all(&d).unwrap();
        assert!(risk("caution").is_err() && risk("moderate").is_ok());
    }
}
