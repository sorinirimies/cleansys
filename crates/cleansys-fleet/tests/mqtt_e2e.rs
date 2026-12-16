//! The real `cleansys-fleet` binary over a real MQTT broker (started in this process), with
//! real identities exchanged through the CLI: an agent, a controller it trusts, an agent
//! that lets that controller clean, and strangers. Every machine has its own sandboxed home;
//! nothing outside the temporary directories is read or deleted.
#![allow(clippy::unwrap_used, reason = "test helpers: a failure should panic")]

use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::Duration;

use mqtt_broker::{MqttBroker, MqttBrokerConfig};

const BIN: &str = env!("CARGO_BIN_EXE_cleansys-fleet");

/// One machine: a sandboxed home (HOME and the XDG folders inside it) and its fleet folder.
struct Machine {
    name: String,
    home: PathBuf,
    dir: PathBuf,
}

impl Machine {
    fn new(root: &Path, prefix: &str) -> Self {
        let n = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos());
        Self::named(root, &format!("{prefix}-{n}"), &format!("{prefix}-{n}"))
    }

    /// A machine that calls itself `name` (its folder is `folder`).
    fn named(root: &Path, name: &str, folder: &str) -> Self {
        let home = root.join(folder);
        std::fs::create_dir_all(&home).unwrap();
        Self {
            name: name.to_string(),
            dir: home.join("fleet"),
            home,
        }
    }

    fn env(&self, c: &mut Command) {
        for (k, sub) in [
            ("HOME", ""),
            ("XDG_CONFIG_HOME", ".config"),
            ("XDG_CACHE_HOME", ".cache"),
            ("XDG_DATA_HOME", ".local/share"),
        ] {
            let p = self.home.join(sub);
            std::fs::create_dir_all(&p).unwrap();
            c.env(k, p);
        }
        // The "temporary files" cleaner empties the temp folder: it must be this machine's
        // own, never the real /tmp of whoever runs the tests.
        let tmp = self.home.join("tmp");
        std::fs::create_dir_all(&tmp).unwrap();
        for k in ["TMPDIR", "TMP", "TEMP"] {
            c.env(k, &tmp);
        }
        // macOS and Windows ignore `HOME` for the profile folder: `CLEANSYS_HOME` moves every `~`.
        c.env("CLEANSYS_HOME", &self.home);
        c.env_remove("CLEANSYS_FLEET_BROKER")
            .env("CLEANSYS_NO_DISCOVER", "1")
            .stdin(Stdio::null());
    }

    /// `cleansys-fleet <sub> … --dir <this machine's folder>`.
    fn run(&self, sub: &str, args: &[&str]) -> (bool, String) {
        let mut c = Command::new(BIN);
        self.env(&mut c);
        let o = c
            .arg(sub)
            .args(args)
            .arg("--dir")
            .arg(&self.dir)
            .output()
            .unwrap();
        (
            o.status.success(),
            String::from_utf8_lossy(&o.stdout).into_owned() + &String::from_utf8_lossy(&o.stderr),
        )
    }

    /// Make the identity; the `trust` command other machines run to trust this one.
    fn identity(&self) -> String {
        let (ok, out) = self.run("identity", &["--name", &self.name]);
        assert!(ok, "{out}");
        out.lines()
            .find(|l| l.trim_start().starts_with("cleansys-fleet trust"))
            .unwrap_or_else(|| panic!("no trust line in: {out}"))
            .trim()
            .to_string()
    }

    /// Trust the machine behind `line` (its `trust …` line from [`Self::identity`]).
    fn trust(&self, line: &str) {
        let words: Vec<&str> = line.split_whitespace().skip(2).collect();
        let (ok, out) = self.run("trust", &words);
        assert!(ok, "{out}");
    }

    fn agent(&self, broker: &str, extra: &[&str]) -> Kill {
        let mut c = Command::new(BIN);
        self.env(&mut c);
        Kill(
            c.args(["agent", "--broker", broker, "--name", &self.name])
                .args(extra)
                .arg("--dir")
                .arg(&self.dir)
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()
                .unwrap(),
        )
    }

    /// `status` / `scan` / `clean` as a controller, JSON.
    fn ask(&self, what: &str, broker: &str, machine: &str, wait: &str, extra: &[&str]) -> String {
        let mut args = vec![
            "--broker",
            broker,
            "--name",
            &self.name,
            "--machines",
            machine,
            "--wait",
            wait,
            "--json",
        ];
        args.extend_from_slice(extra);
        self.run(what, &args).1
    }
}

struct Kill(Child);
impl Drop for Kill {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// Something for a machine's agent to find: a stale Rust build folder in its own home.
fn stale_build(m: &Machine) -> PathBuf {
    let target = m.home.join("Projects/p/target");
    std::fs::create_dir_all(&target).unwrap();
    std::fs::write(m.home.join("Projects/p/Cargo.toml"), "[package]").unwrap();
    std::fs::write(target.join("blob"), vec![0u8; 64 * 1024]).unwrap();
    // Build folders only count when idle for a while: not here. The settings folder is
    // `~/.config` on Linux but `~/Library/Application Support` on macOS (XDG is ignored there).
    for cfg in [
        m.home.join(".config/cleansys"),
        m.home.join("Library/Application Support/cleansys"),
    ] {
        std::fs::create_dir_all(&cfg).unwrap();
        std::fs::write(
            cfg.join("engine.json"),
            r#"{"scan_roots":[],"max_depth":6,"min_age_days":0,"exclude":[]}"#,
        )
        .unwrap();
    }
    target
}

/// Ask `status` until the agent answers (it connects in the background); the agent must
/// stay alive meanwhile.
async fn wait_up(ctl: &Machine, agent: &mut Kill, broker: &str, machine: &str) -> String {
    let mut status = String::new();
    for _ in 0..20 {
        assert!(
            agent.0.try_wait().is_ok_and(|s| s.is_none()),
            "the agent exited (a CLI change?)"
        );
        status = ctl.ask("status", broker, machine, "2", &[]);
        if status.contains("\"answer\": \"hello\"") {
            break;
        }
        tokio::time::sleep(Duration::from_millis(500)).await;
    }
    status
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[cfg(unix)]
async fn machines_with_their_own_identities_talk_through_a_broker_and_strangers_cannot() {
    let broker = MqttBroker::new(MqttBrokerConfig::new("127.0.0.1", 0));
    broker.start().await.expect("the broker starts");
    let at = format!("127.0.0.1:{}", broker.bound_port().expect("a port"));
    let root = tempfile::tempdir().unwrap();

    let (ctl, nas, laptop) = (
        Machine::new(root.path(), "ctl"),
        Machine::new(root.path(), "nas"),
        Machine::new(root.path(), "laptop"),
    );
    let (ctl_line, nas_line, laptop_line) = (ctl.identity(), nas.identity(), laptop.identity());
    assert!(
        ctl_line.contains(&format!("trust {} ", ctl.name)),
        "{ctl_line}"
    );
    // A second `identity` shows the same machine, it does not make a new one.
    assert_eq!(ctl.identity(), ctl_line);

    // Before anything is trusted, the CLI says what to do instead of asking into the void.
    let (ok, out) = ctl.run(
        "scan",
        &["--broker", &at, "--machines", &nas.name, "--recommended"],
    );
    assert!(!ok && out.contains("cleansys-fleet trust"), "{out}");
    let (ok, out) = nas.run(
        "agent",
        &["--broker", &at, "--allow-clean", "--controller", &ctl.name],
    );
    assert!(!ok && out.contains("not trusted here"), "{out}");

    // A wrong fingerprint is refused; nothing was trusted by that.
    let public = ctl_line.split_whitespace().last().unwrap();
    let (ok, out) = nas.run("trust", &[&ctl.name, public, "--fingerprint", "0000-0000"]);
    assert!(!ok && out.contains("not trusted"), "{out}");
    let (_, listed) = nas.run("peers", &[]);
    assert!(listed.contains("No machine is trusted"), "{listed}");

    // The controller and the machines trust each other; the nas lets `ctl` clean, the laptop does not.
    ctl.trust(&nas_line);
    ctl.trust(&laptop_line);
    nas.trust(&ctl_line);
    laptop.trust(&ctl_line);
    let (_, listed) = ctl.run("peers", &[]);
    assert!(
        listed.contains(&nas.name) && listed.contains(&laptop.name),
        "{listed}"
    );

    let target = stale_build(&nas);
    let laptop_target = stale_build(&laptop);
    let mut nas_agent = nas.agent(&at, &["--allow-clean", "--controller", &ctl.name]);
    let mut laptop_agent = laptop.agent(&at, &[]);

    let status = wait_up(&ctl, &mut nas_agent, &at, &nas.name).await;
    assert!(
        status.contains("\"answer\": \"hello\"") && status.contains("\"allow_clean\": true"),
        "{status}"
    );
    let status = wait_up(&ctl, &mut laptop_agent, &at, &laptop.name).await;
    assert!(
        status.contains("\"allow_clean\": false"),
        "read-only by default: {status}"
    );

    // Scanning is a dry run.
    let scan = ctl.ask("scan", &at, &nas.name, "20", &["--recommended"]);
    assert!(scan.contains("\"dry_run\": true"), "{scan}");
    assert!(target.exists(), "a scan deletes nothing");

    // Cleaning: the machine that allows `ctl` cleans; the other refuses before running anything.
    let denied = ctl.ask("clean", &at, &laptop.name, "20", &["--recommended"]);
    assert!(denied.contains("\"answer\": \"denied\""), "{denied}");
    assert!(laptop_target.exists(), "a denied clean deletes nothing");
    // Only the Rust build cleaner: a real clean of anything else would be beyond this test.
    let done = ctl.ask("clean", &at, &nas.name, "20", &["--id", "proj-rust"]);
    assert!(done.contains("\"dry_run\": false"), "{done}");
    assert!(!target.exists(), "the build folder was cleaned: {done}");
    assert!(
        nas.home.join("Projects/p/Cargo.toml").exists(),
        "the project stays"
    );

    // A trusted controller is answered within one second here: the control that makes the
    // short waits below meaningful (a negative with a wait the positive could not meet would
    // pass for the wrong reason).
    let quick = ctl.ask("status", &at, &nas.name, "1", &[]);
    assert!(
        quick.contains("\"answer\": \"hello\""),
        "a trusted ask must fit the short wait: {quick}"
    );

    // A stranger has an identity of its own and trusts the nas, but the nas never heard of it.
    let stranger = Machine::new(root.path(), "stranger");
    stranger.identity();
    stranger.trust(&nas_line);
    let heard = stranger.ask("status", &at, &nas.name, "1", &[]);
    assert!(heard.contains("\"answer\": \"unreachable\""), "{heard}");
    // Even one that calls itself `ctl`: the name is only as good as the identity behind it.
    let imposter = Machine::named(root.path(), &ctl.name, "imposter");
    imposter.identity();
    imposter.trust(&nas_line);
    let heard = imposter.ask("clean", &at, &nas.name, "1", &["--recommended"]);
    assert!(heard.contains("\"answer\": \"unreachable\""), "{heard}");
    assert!(nas.home.join("Projects/p/Cargo.toml").exists());

    // `setup` remembers the broker and the machines: no flags are needed afterwards (this is
    // what the TUI, GUI and web screens read too).
    let (ok, out) = ctl.run(
        "setup",
        &[
            "--broker",
            &at,
            "--machines",
            &nas.name,
            "--name",
            &ctl.name,
        ],
    );
    assert!(ok && out.contains("Ready"), "{out}");
    assert!(ctl.dir.join("fleet.json").exists());
    let (ok, out) = ctl.run("status", &["--wait", "10", "--json"]);
    assert!(
        ok && out.contains("\"answer\": \"hello\"") && out.contains(&nas.name),
        "status with no flags: {out}"
    );
    // A machine that is not trusted is refused with the fix, also from the saved list.
    let (ok, out) = ctl.run("setup", &["--machines", "stranger-box"]);
    assert!(ok && out.contains("Not ready"), "{out}");
    let (ok, out) = ctl.run("status", &["--json"]);
    assert!(
        !ok && out.contains("cleansys-fleet trust stranger-box"),
        "{out}"
    );
    let (ok, _) = ctl.run("setup", &["--machines", &nas.name]);
    assert!(ok);

    // What a person reads (no --json): one line per machine, with what it allows.
    let (ok, text) = ctl.run("status", &["--wait", "10"]);
    assert!(
        ok && text.contains(&nas.name) && text.contains("free of"),
        "{text}"
    );
    assert!(
        text.contains("you may clean") || text.contains("clean"),
        "{text}"
    );
    let (ok, text) = ctl.run("scan", &["--wait", "20", "--recommended"]);
    assert!(
        ok && text.contains(&nas.name) && text.contains("can be freed") && text.contains("total"),
        "{text}"
    );
    // A machine that does not allow cleaning says so, with the fix.
    let (_, text) = ctl.run(
        "clean",
        &["--wait", "20", "--machines", &laptop.name, "--recommended"],
    );
    assert!(
        text.contains("not allowed") && text.contains("--controller"),
        "{text}"
    );
    // Asking for no cleaners at all is refused up front.
    let (ok, text) = ctl.run("scan", &["--wait", "5"]);
    assert!(
        !ok || text.contains("nothing") || text.contains("Nothing") || text.contains("refused"),
        "{text}"
    );

    // `watch` prints a line when a machine goes up or down.
    let mut watcher = {
        let mut c = Command::new(BIN);
        ctl.env(&mut c);
        c.args([
            "watch",
            "--broker",
            &at,
            "--name",
            &ctl.name,
            "--machines",
            &laptop.name,
            "--interval",
            "1",
            "--down-after",
            "2",
            "--dir",
        ])
        .arg(&ctl.dir)
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
        Kill(c.spawn().unwrap())
    };
    let out = watcher.0.stdout.take().unwrap();
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        use std::io::BufRead;
        for line in std::io::BufReader::new(out).lines().map_while(Result::ok) {
            let _ = tx.send(line);
        }
    });
    let wait_for = |word: &str| {
        let deadline = std::time::Instant::now() + Duration::from_secs(30);
        let mut seen = Vec::new();
        while std::time::Instant::now() < deadline {
            if let Ok(l) = rx.recv_timeout(Duration::from_millis(500)) {
                if l.contains(&laptop.name) && l.contains(word) {
                    return;
                }
                seen.push(l);
            }
        }
        panic!("`watch` never said {word}: {seen:?}");
    };
    wait_for("up");
    drop(laptop_agent);
    wait_for("DOWN");
    drop(watcher);

    // Revoking: the nas stops trusting `ctl` (and restarts its agent to take it in).
    let (ok, out) = nas.run("untrust", &[&ctl.name]);
    assert!(ok, "{out}");
    drop(nas_agent);
    let _again = nas.agent(&at, &[]);
    // Give the restarted agent time to connect (the same time a trusted ask needed above).
    tokio::time::sleep(Duration::from_millis(1200)).await;
    let heard = ctl.ask("status", &at, &nas.name, "1", &[]);
    assert!(heard.contains("\"answer\": \"unreachable\""), "{heard}");
}
