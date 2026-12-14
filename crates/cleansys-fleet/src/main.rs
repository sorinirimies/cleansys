//! `cleansys-fleet`: run the agent on each machine, ask all of them from any one.
//!
//! ```text
//! cleansys-fleet identity                    # once per machine: make its identity, print who it is
//! cleansys-fleet trust desk <public>         # on the machines that should hear `desk` (and back)
//! cleansys-fleet agent --broker mqtt.lan     # on every machine (read-only by default)
//! cleansys-fleet agent --broker mqtt.lan --allow-clean --controller desk
//! cleansys-fleet status --broker mqtt.lan --machines laptop,desk,nas
//! cleansys-fleet scan   --broker mqtt.lan --machines laptop,desk --recommended
//! cleansys-fleet clean  --broker mqtt.lan --machines laptop,desk --recommended
//! ```

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use anyhow::{Context, Result, bail};
use church_actor::{
    MonitorConfig, MqttTransport, NodeId, PeerState, Sealed, mqtt_client::TlsOptions,
};
use clap::{Args, Parser, Subcommand};
use cleansys_core::{Risk, format_size};
use cleansys_fleet::agent::{Engine, Policy};
use cleansys_fleet::fleet::serve_with;
use cleansys_fleet::fleet::{Fleet, Reached};
use cleansys_fleet::identity::{
    Home, Peers, create_identity, fingerprint, hex, load_identity, parse_public, secure,
};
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
    /// Make this machine's identity (once) and print the line other machines trust it by.
    Identity {
        /// This machine's name as the others will know it (default: the host name).
        #[arg(long, env = "CLEANSYS_FLEET_NAME")]
        name: Option<String>,
        /// Replace an existing identity (every machine must then trust the new one).
        #[arg(long)]
        force: bool,
        #[command(flatten)]
        dir: Dir,
    },
    /// Trust the machine `name` that holds `public` (what `identity` printed there). Check the
    /// fingerprint with its owner first.
    Trust {
        name: String,
        /// The public identity (hex), as printed by `cleansys-fleet identity` on that machine.
        public: String,
        /// The fingerprint its owner read out to you: refuses the identity when it differs.
        #[arg(long)]
        fingerprint: Option<String>,
        #[command(flatten)]
        dir: Dir,
    },
    /// Stop trusting a machine.
    Untrust {
        name: String,
        #[command(flatten)]
        dir: Dir,
    },
    /// The machines this one trusts, with their fingerprints.
    Peers {
        #[command(flatten)]
        dir: Dir,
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
    /// Which machines are up, live: prints a line whenever one goes up or down (Ctrl-C ends).
    Watch(WatchArgs),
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
    #[command(flatten)]
    dir: Dir,
}

impl Net {
    fn home(&self) -> Result<Home> {
        self.dir.home()
    }
}

/// Where the identity and the trusted machines are kept.
#[derive(Debug, Args)]
struct Dir {
    /// Default: the `CleanSys` config folder.
    #[arg(long = "dir", env = "CLEANSYS_FLEET_DIR")]
    path: Option<PathBuf>,
}

impl Dir {
    fn home(&self) -> Result<Home> {
        self.path
            .as_ref()
            .map_or_else(Home::default_dir, |d| Ok(Home::new(d)))
    }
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

/// The sealed MQTT transport of node `name`, trusting the machines in `peers.txt`.
fn transport(net: &Net, name: &str) -> Result<Arc<Sealed<MqttTransport>>> {
    cleansys_fleet::identity::check_name(name)?;
    let home = net.home()?;
    let identity = load_identity(&home.identity())?;
    let peers = Peers::load(&home.peers())?;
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
    secure(mqtt, name, identity, &peers, Some(&home.channel_state()))
}

/// Refuse a name that is not a trusted machine: nothing it says could be heard anyway.
fn must_be_trusted(peers: &Peers, who: &str, what: &str) -> Result<()> {
    if peers.contains(who) {
        return Ok(());
    }
    bail!(
        "{what} `{who}` is not trusted here: `cleansys-fleet trust {who} <its public identity>` \
         (it prints that with `cleansys-fleet identity`)"
    )
}

fn risk(s: &str) -> Result<Risk> {
    match s {
        "safe" => Ok(Risk::Safe),
        "moderate" => Ok(Risk::Moderate),
        "caution" => bail!("caution cleaners are never run remotely"),
        other => bail!("unknown risk `{other}` (safe or moderate)"),
    }
}

/// `watch`: the machines to keep an eye on.
#[derive(Debug, Args)]
struct WatchArgs {
    #[command(flatten)]
    net: Net,
    /// Machines to watch, comma separated (their node names).
    #[arg(
        long,
        value_delimiter = ',',
        required = true,
        env = "CLEANSYS_FLEET_MACHINES"
    )]
    machines: Vec<String>,
    /// Seconds between probes.
    #[arg(long, default_value_t = 5)]
    interval: u64,
    /// Failed probes in a row before a machine counts as down.
    #[arg(long, default_value_t = 3)]
    down_after: u32,
}

/// What a state is called on screen.
fn state_word(s: PeerState) -> &'static str {
    match s {
        PeerState::Unknown => "…",
        PeerState::Up => "up",
        PeerState::Down => "DOWN",
        _ => "?",
    }
}

async fn watch(a: &WatchArgs) -> Result<()> {
    let name = a
        .net
        .name
        .clone()
        .unwrap_or_else(|| format!("{}-ctl", host_name()));
    let peers = Peers::load(&a.net.home()?.peers())?;
    for m in &a.machines {
        must_be_trusted(&peers, m, "machine")?;
    }
    let machines = a.machines.iter().map(|m| NodeId::new(m)).collect();
    let fleet = Fleet::new(&name, transport(&a.net, &name)?, machines);
    let interval = Duration::from_secs(a.interval.max(1));
    let config = MonitorConfig {
        interval,
        timeout: interval.mul_f32(0.4),
        down_after: a.down_after.max(1),
    };
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
    for (m, mut monitor) in fleet.watch(config) {
        let tx = tx.clone();
        tokio::spawn(async move {
            while let Some(state) = monitor.changed().await {
                if tx.send((m.clone(), state)).is_err() {
                    break;
                }
            }
        });
    }
    drop(tx);
    println!("Watching {} machine(s); Ctrl-C to stop.", a.machines.len());
    loop {
        tokio::select! {
            Some((m, state)) = rx.recv() => println!("{:<16} {}", m.as_str(), state_word(state)),
            _ = tokio::signal::ctrl_c() => return Ok(()),
            else => return Ok(()),
        }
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
    let peers = Peers::load(&a.net.home()?.peers())?;
    for m in &a.machines {
        must_be_trusted(&peers, m, "machine")?;
    }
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
        Command::Identity { name, force, dir } => {
            let home = dir.home()?;
            let name = name.unwrap_or_else(host_name);
            cleansys_fleet::identity::check_name(&name)?;
            let path = home.identity();
            let identity = if path.exists() && !force {
                load_identity(&path)?
            } else {
                let i = create_identity(&path, force)?;
                eprintln!("New identity at {} (keep it private).", path.display());
                i
            };
            let public = identity.public();
            println!("machine      {name}");
            println!("fingerprint  {}", fingerprint(&public));
            println!();
            println!("On every machine that should hear this one, run:");
            println!("  cleansys-fleet trust {name} {}", hex(&public.to_bytes()));
            println!("and read the fingerprint out to be sure (or add --fingerprint).");
            Ok(())
        }
        Command::Trust {
            name,
            public,
            fingerprint: want,
            dir,
        } => {
            let public = parse_public(&public)?;
            let got = fingerprint(&public);
            if let Some(want) = want
                && want.replace(['-', ' '], "").to_lowercase() != got.replace('-', "")
            {
                bail!("the fingerprint of that identity is {got}, not {want}: not trusted");
            }
            let home = dir.home()?;
            let mut peers = Peers::load(&home.peers())?;
            let replaced = peers.trust(&name, public)?;
            peers.save(&home.peers())?;
            println!(
                "{} {name} ({got})",
                if replaced {
                    "Now trusting the new identity of"
                } else {
                    "Trusting"
                }
            );
            Ok(())
        }
        Command::Untrust { name, dir } => {
            let home = dir.home()?;
            let mut peers = Peers::load(&home.peers())?;
            if !peers.distrust(&name) {
                bail!("`{name}` was not trusted");
            }
            peers.save(&home.peers())?;
            println!("No longer trusting {name}. Restart a running agent for it to take effect.");
            Ok(())
        }
        Command::Peers { dir } => {
            let peers = Peers::load(&dir.home()?.peers())?;
            if peers.is_empty() {
                println!(
                    "No machine is trusted yet: `cleansys-fleet trust <name> <public identity>`."
                );
            }
            for (name, public) in peers.iter() {
                println!("{name:<16} {}", fingerprint(public));
            }
            Ok(())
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
            let home = net.home()?;
            let peers = Peers::load(&home.peers())?;
            for c in &controllers {
                must_be_trusted(&peers, c, "controller")?;
            }
            let policy = Policy {
                name: name.clone(),
                cleaners: controllers.iter().map(|c| NodeId::new(c)).collect(),
                allow_clean,
                max_risk: risk(&max_risk)?,
            };
            let _agent = serve_with(
                transport(&net, &name)?,
                policy,
                Arc::new(Engine),
                &home.seen(),
            )
            .with_context(|| format!("the answered-questions file {}", home.seen().display()))?;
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
        Command::Watch(a) => watch(&a).await,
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
    fn caution_is_never_remote_and_untrusted_names_are_refused_with_the_fix() {
        assert!(risk("caution").is_err() && risk("moderate").is_ok() && risk("safe").is_ok());
        let e = must_be_trusted(&Peers::default(), "nas", "machine")
            .unwrap_err()
            .to_string();
        assert!(e.contains("cleansys-fleet trust nas"), "{e}");
    }
}
