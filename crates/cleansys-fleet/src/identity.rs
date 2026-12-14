//! Who is who: one identity per machine, and the machines it trusts.
//!
//! Every machine makes a **secret identity** once (`identity.key`, mode 600). Its public half
//! goes, by a way you trust, to the machines that should talk to it, and `peers.txt` on each
//! machine says which name belongs to which public identity. Frames are sealed per pair of
//! machines with those identities ([church-seal](https://github.com/sorinirimies/church):
//! X25519 and ML-KEM-768 together, a key per frame, replays refused): a machine can only speak
//! in its own name, and `--controller desk` means *that* desk, not whoever has a key.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use anyhow::{Context, Result, bail};
use church_actor::{
    Channel, FileStateStore, Identity, NodeId, PublicIdentity, Sealed, StateStore, Transport,
};
use church_seal::KeyLifetimes;

/// How long the keys of a pair of machines live before they are made again (a handshake is
/// about 9 kB, once).
pub const TRAFFIC_KEY_LIFETIME_MS: u64 = 12 * 60 * 60 * 1000;

/// Where a machine keeps its fleet files ((default: `CleanSys`'s config folder)).
#[derive(Debug, Clone)]
pub struct Home(PathBuf);

impl Home {
    /// The files live in `dir`.
    pub fn new(dir: impl Into<PathBuf>) -> Self {
        Self(dir.into())
    }

    /// `~/.config/cleansys` (or the platform's equivalent).
    pub fn default_dir() -> Result<Self> {
        Ok(Self(cleansys_core::settings::settings_dir()?))
    }

    /// The secret identity (mode 600).
    /// The folder itself.
    pub fn dir(&self) -> &Path {
        &self.0
    }

    pub fn identity(&self) -> PathBuf {
        self.0.join("fleet-identity.key")
    }

    /// The trusted machines: one `name public-identity` per line.
    pub fn peers(&self) -> PathBuf {
        self.0.join("fleet-peers.txt")
    }

    /// Replay counters of the secure channel, kept across restarts.
    pub fn channel_state(&self) -> PathBuf {
        self.0.join("fleet-channel.bin")
    }

    /// The questions an agent has answered, kept across restarts.
    pub fn seen(&self) -> PathBuf {
        self.0.join("fleet-seen.log")
    }
}

/// Lower-case hex.
pub fn hex(bytes: &[u8]) -> String {
    use std::fmt::Write;
    bytes
        .iter()
        .fold(String::with_capacity(bytes.len() * 2), |mut h, b| {
            let _ = write!(h, "{b:02x}");
            h
        })
}

/// Bytes from hex (`None` for odd length or other characters).
pub fn unhex(s: &str) -> Option<Vec<u8>> {
    if !s.len().is_multiple_of(2) || !s.is_ascii() {
        return None;
    }
    (0..s.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(s.get(i..i + 2)?, 16).ok())
        .collect()
}

/// A fingerprint as `abcd-ef01-…` groups of four, to read aloud or compare by eye.
pub fn fingerprint(public: &PublicIdentity) -> String {
    hex(&public.fingerprint())
        .as_bytes()
        .chunks(4)
        .map(|c| String::from_utf8_lossy(c).into_owned())
        .collect::<Vec<_>>()
        .join("-")
}

/// A machine name: letters, digits, `.`, `_` and `-` only (it is a node name on the broker and
/// a word in `peers.txt`).
pub fn check_name(name: &str) -> Result<()> {
    let ok = !name.is_empty()
        && name.len() <= 64
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'));
    if !ok {
        bail!("`{name}` is not a machine name (1-64 of letters, digits, . _ -)");
    }
    Ok(())
}

#[cfg(unix)]
fn refuse_readable_by_others(path: &Path) -> Result<()> {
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
    Ok(())
}

#[cfg(not(unix))]
fn refuse_readable_by_others(_: &Path) -> Result<()> {
    Ok(())
}

/// Make a new identity at `path` (mode 600). Replaces nothing unless `force`: a machine
/// that loses its identity is a new machine to everyone who trusted the old one.
pub fn create_identity(path: &Path, force: bool) -> Result<Identity> {
    if path.exists() && !force {
        bail!(
            "{} exists already (--force replaces it, and every machine must trust the new one)",
            path.display()
        );
    }
    if let Some(d) = path.parent() {
        std::fs::create_dir_all(d)?;
    }
    let identity = Identity::generate();
    let text = format!("{}\n", hex(&identity.secret_bytes()));
    write_private(path, &text)?;
    Ok(identity)
}

fn write_private(path: &Path, text: &str) -> Result<()> {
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
        f.write_all(text.as_bytes())?;
        f.sync_all()?;
    }
    #[cfg(not(unix))]
    std::fs::write(path, text)?;
    Ok(())
}

/// The identity at `path`: 96 secret bytes in hex, not readable by other users.
pub fn load_identity(path: &Path) -> Result<Identity> {
    let text = std::fs::read_to_string(path).with_context(|| {
        format!(
            "no identity at {}: make one with `cleansys-fleet identity`",
            path.display()
        )
    })?;
    refuse_readable_by_others(path)?;
    let bytes = unhex(text.trim()).context("the identity file is not hex")?;
    let seed: [u8; 96] = bytes
        .try_into()
        .map_err(|b: Vec<u8>| anyhow::anyhow!("the identity is {} bytes, not 96", b.len()))?;
    Ok(Identity::from_secret_bytes(&seed))
}

/// The machines this one trusts, by name.
#[derive(Debug, Clone, Default)]
pub struct Peers(BTreeMap<String, PublicIdentity>);

impl Peers {
    /// The peers in `path` (none when the file does not exist yet).
    pub fn load(path: &Path) -> Result<Self> {
        let text = match std::fs::read_to_string(path) {
            Ok(t) => t,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Self::default()),
            Err(e) => return Err(e).with_context(|| format!("reading {}", path.display())),
        };
        Self::parse(&text).with_context(|| format!("in {}", path.display()))
    }

    /// Parse `name public-identity-hex` lines (blank lines and `#` comments are fine).
    pub fn parse(text: &str) -> Result<Self> {
        let mut peers = BTreeMap::new();
        for (n, line) in text.lines().enumerate() {
            let line = line.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let (name, key) = line
                .split_once(char::is_whitespace)
                .with_context(|| format!("line {}: expected `name public-identity`", n + 1))?;
            check_name(name).with_context(|| format!("line {}", n + 1))?;
            let public = parse_public(key.trim()).with_context(|| format!("line {}", n + 1))?;
            if peers.insert(name.to_string(), public).is_some() {
                bail!("line {}: `{name}` appears twice", n + 1);
            }
        }
        Ok(Self(peers))
    }

    /// Write the peers back, all or nothing.
    pub fn save(&self, path: &Path) -> Result<()> {
        let mut text = String::from("# name public-identity (cleansys-fleet trust / untrust)\n");
        for (name, public) in &self.0 {
            text.push_str(&format!("{name} {}\n", hex(&public.to_bytes())));
        }
        cleansys_core::utils::write_atomic(path, text.as_bytes())?;
        Ok(())
    }

    /// Trust `name` as holder of `public`; `true` when it replaced another identity.
    pub fn trust(&mut self, name: &str, public: PublicIdentity) -> Result<bool> {
        check_name(name)?;
        Ok(self.0.insert(name.to_string(), public).is_some())
    }

    /// Stop trusting `name`; whether it was trusted.
    pub fn distrust(&mut self, name: &str) -> bool {
        self.0.remove(name).is_some()
    }

    /// Is `name` trusted?
    pub fn contains(&self, name: &str) -> bool {
        self.0.contains_key(name)
    }

    /// `(name, identity)` in name order.
    pub fn iter(&self) -> impl Iterator<Item = (&String, &PublicIdentity)> {
        self.0.iter()
    }

    /// How many machines are trusted.
    pub fn len(&self) -> usize {
        self.0.len()
    }

    /// No machine is trusted.
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

/// A public identity from its hex (what `cleansys-fleet identity` prints).
pub fn parse_public(hex_text: &str) -> Result<PublicIdentity> {
    let bytes = unhex(hex_text).context("the public identity is not hex")?;
    PublicIdentity::from_bytes(&bytes)
        .context("not a valid public identity (1216 bytes expected; was it cut off?)")
}

/// `transport` as node `name`, sealed with `identity` and talking only to `peers`. With
/// `state`, the replay counters survive a restart (a recorded hello is refused even then).
pub fn secure<T: Transport>(
    transport: T,
    name: &str,
    identity: Identity,
    peers: &Peers,
    state: Option<&Path>,
) -> Result<Arc<Sealed<T>>> {
    let channel = Channel::new(name, identity)
        .with_key_lifetimes(KeyLifetimes::new(TRAFFIC_KEY_LIFETIME_MS, 0));
    let mut sealed = Sealed::with_channel(transport, channel);
    if let Some(path) = state {
        let store: Arc<dyn StateStore> = Arc::new(FileStateStore::new(path));
        sealed = sealed
            .with_checkpoint_store(store)
            .map_err(|e| anyhow::anyhow!("the channel state at {}: {e}", path.display()))?;
    }
    for (peer, public) in peers.iter() {
        if peer == name {
            continue; // a machine does not talk to itself
        }
        if !sealed.trust(&NodeId::new(peer), public) {
            bail!("the identity of `{peer}` is not usable");
        }
    }
    Ok(Arc::new(sealed))
}

/// The sealed MQTT transport of node `name`, trusting the machines in the peers file. Must be
/// called inside a tokio runtime (the connection is made in the background).
///
/// # Errors
///
/// No identity yet, a damaged peers file, or a bad broker address.
pub fn mqtt_transport(
    broker: &str,
    tls: bool,
    name: &str,
    home: &Home,
) -> Result<Arc<Sealed<church_actor::MqttTransport>>> {
    use church_actor::{MqttTransport, mqtt_client::TlsOptions};
    check_name(name)?;
    let identity = load_identity(&home.identity())?;
    let peers = Peers::load(&home.peers())?;
    let (host, port) = match broker.rsplit_once(':') {
        Some((h, p)) => (h.to_string(), p.parse().context("bad broker port")?),
        None => (broker.to_string(), if tls { 8883 } else { 1883 }),
    };
    let id = NodeId::new(name);
    let mqtt = if tls {
        MqttTransport::connect_tls(&id, &host, port, TlsOptions::new())
    } else {
        MqttTransport::connect(&id, &host, port)
    };
    secure(mqtt, name, identity, &peers, Some(&home.channel_state()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn public() -> PublicIdentity {
        Identity::generate().public()
    }

    #[test]
    fn hex_and_names_are_strict() {
        assert_eq!(unhex("00ff10"), Some(vec![0, 255, 16]));
        assert_eq!((unhex("0"), unhex("zz"), unhex("é1")), (None, None, None));
        assert_eq!(hex(&[0, 255, 16]), "00ff10");
        for ok in ["laptop", "nas-2", "pi.local", "a_b"] {
            assert!(check_name(ok).is_ok(), "{ok}");
        }
        for bad in ["", "a b", "a/b", "a+b", "a#", "é", &"x".repeat(65)] {
            assert!(check_name(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn an_identity_is_made_once_private_and_loads_back_the_same() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("fleet-identity.key");
        let made = create_identity(&p, false).unwrap();
        assert!(
            create_identity(&p, false).is_err(),
            "never replaced by accident"
        );
        assert_eq!(load_identity(&p).unwrap().public(), made.public());
        std::fs::write(&p, "abcd\n").unwrap();
        assert!(
            load_identity(&p)
                .unwrap_err()
                .to_string()
                .contains("not 96")
        );
        assert!(
            load_identity(&d.path().join("none"))
                .unwrap_err()
                .to_string()
                .contains("identity")
        );
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            create_identity(&p, true).unwrap();
            assert_eq!(
                std::fs::metadata(&p).unwrap().permissions().mode() & 0o777,
                0o600
            );
            std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o644)).unwrap();
            assert!(
                load_identity(&p)
                    .unwrap_err()
                    .to_string()
                    .contains("chmod 600")
            );
        }
    }

    #[test]
    fn peers_round_trip_and_reject_garbage_with_the_line_number() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("fleet-peers.txt");
        assert!(Peers::load(&p).unwrap().is_empty(), "no file, no peers");
        let (a, b) = (public(), public());
        let mut peers = Peers::default();
        assert!(!peers.trust("laptop", a.clone()).unwrap());
        assert!(!peers.trust("nas", b.clone()).unwrap());
        assert!(
            peers.trust("nas", a.clone()).unwrap(),
            "replacing is reported"
        );
        peers.save(&p).unwrap();
        let back = Peers::load(&p).unwrap();
        assert_eq!(back.len(), 2);
        assert!(back.contains("laptop") && back.iter().any(|(_, k)| *k == a));
        assert!(peers.distrust("laptop") && !peers.distrust("laptop"));
        for (text, why) in [
            ("laptop", "expected `name public-identity`"),
            ("bad/name aa", "not a machine name"),
            ("laptop zz", "not hex"),
            ("laptop 00ff", "not a valid public identity"),
        ] {
            let e = format!("{:#}", Peers::parse(text).unwrap_err());
            assert!(e.contains(why) && e.contains("line 1"), "{text}: {e}");
        }
        let line = format!("x {}\nx {}", hex(&a.to_bytes()), hex(&b.to_bytes()));
        assert!(format!("{:#}", Peers::parse(&line).unwrap_err()).contains("twice"));
        assert!(
            Peers::parse(&format!("# c\n\n  y   {}  \n", hex(&a.to_bytes())))
                .unwrap()
                .contains("y")
        );
    }

    #[test]
    fn fingerprints_are_grouped_and_stable() {
        let k = public();
        let f = fingerprint(&k);
        assert_eq!(f.len(), 64 + 15, "{f}");
        assert_eq!(f, fingerprint(&k));
        assert_ne!(f, fingerprint(&public()));
    }
}
