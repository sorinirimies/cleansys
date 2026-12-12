//! The real `cleansys-fleet` binary over a real MQTT broker (started in this process):
//! a service with its own (empty, sandboxed) home, a controller that asks it, and one
//! without the key. Nothing outside the temporary directories is read or deleted.
#![allow(clippy::unwrap_used, reason = "test helpers: a failure should panic")]

use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::time::Duration;

use mqtt_broker::{MqttBroker, MqttBrokerConfig};

const BIN: &str = env!("CARGO_BIN_EXE_cleansys-fleet");

/// A command with HOME and the XDG folders inside `home`.
fn cmd(home: &Path) -> Command {
    let mut c = Command::new(BIN);
    for (k, sub) in [
        ("HOME", ""),
        ("XDG_CONFIG_HOME", ".config"),
        ("XDG_CACHE_HOME", ".cache"),
        ("XDG_DATA_HOME", ".local/share"),
    ] {
        let p = home.join(sub);
        std::fs::create_dir_all(&p).unwrap();
        c.env(k, p);
    }
    c.env_remove("CLEANSYS_FLEET_BROKER")
        .env("CLEANSYS_NO_DISCOVER", "1")
        .stdin(Stdio::null());
    c
}

struct Kill(Child);
impl Drop for Kill {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn unique(prefix: &str) -> String {
    let n = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    format!("{prefix}-{n}")
}

fn run(c: &mut Command) -> String {
    let o = c.output().unwrap();
    String::from_utf8_lossy(&o.stdout).into_owned() + &String::from_utf8_lossy(&o.stderr)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[cfg(unix)]
async fn a_machine_and_a_controller_talk_through_a_broker_and_a_stranger_cannot() {
    let broker = MqttBroker::new(MqttBrokerConfig::new("127.0.0.1", 0));
    broker.start().await.expect("the broker starts");
    let broker_at = format!("127.0.0.1:{}", broker.bound_port().expect("a port"));

    let dir = tempfile::tempdir().unwrap();
    let (machine_home, ctl_home) = (dir.path().join("service"), dir.path().join("ctl"));
    let key = dir.path().join("fleet.key");
    let out = run(cmd(&ctl_home).args(["key", "--key-file"]).arg(&key));
    assert!(out.contains("New fleet key"), "{out}");
    // Something for the service to find: a stale Rust build folder in its own home.
    let target = machine_home.join("Projects/p/target");
    std::fs::create_dir_all(&target).unwrap();
    std::fs::write(machine_home.join("Projects/p/Cargo.toml"), "[package]").unwrap();
    std::fs::write(target.join("blob"), vec![0u8; 64 * 1024]).unwrap();

    let (machine, ctl) = (unique("box"), unique("ctl"));
    let mut service = Kill(
        cmd(&machine_home)
            .args([
                "serve",
                "--broker",
                &broker_at,
                "--name",
                &machine,
                "--key-file",
            ])
            .arg(&key)
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap(),
    );
    let ask = |what: &str, extra: &[&str], k: &Path| {
        // `status` polls while the service connects: short waits, so a service that never
        // comes up fails the test in seconds instead of hanging it.
        let wait = if what == "status" { "2" } else { "20" };
        let mut c = cmd(&ctl_home);
        c.args([
            what,
            "--broker",
            &broker_at,
            "--name",
            &ctl,
            "--machines",
            &machine,
            "--wait",
            wait,
            "--json",
            "--key-file",
        ])
        .arg(k)
        .args(extra);
        run(&mut c)
    };
    // The service connects in the background: ask until it answers.
    let mut status = String::new();
    for _ in 0..20 {
        assert!(
            service.0.try_wait().is_ok_and(|s| s.is_none()),
            "the service exited (a CLI change?)"
        );
        status = ask("status", &[], &key);
        if status.contains("\"answer\": \"hello\"") {
            break;
        }
        tokio::time::sleep(Duration::from_millis(500)).await;
    }
    assert!(
        status.contains("\"answer\": \"hello\"") && status.contains(&machine),
        "{status}"
    );
    assert!(
        status.contains("\"allow_clean\": false"),
        "read-only by default: {status}"
    );

    let scan = ask("scan", &["--recommended"], &key);
    assert!(
        scan.contains("\"answer\": \"report\"") && scan.contains("\"dry_run\": true"),
        "{scan}"
    );

    let clean = ask("clean", &["--recommended"], &key);
    assert!(
        clean.contains("denied"),
        "this service never allowed cleaning: {clean}"
    );
    assert!(target.join("blob").exists(), "nothing deleted");

    // A second machine that lets this controller clean: the stale build folder goes.
    let cleaner_home = dir.path().join("cleaner");
    let t2 = cleaner_home.join("Projects/p/target");
    std::fs::create_dir_all(&t2).unwrap();
    std::fs::write(cleaner_home.join("Projects/p/Cargo.toml"), "[package]").unwrap();
    std::fs::write(t2.join("blob"), vec![0u8; 64 * 1024]).unwrap();
    std::fs::create_dir_all(cleaner_home.join(".config/cleansys")).unwrap();
    std::fs::write(
        cleaner_home.join(".config/cleansys/engine.json"),
        r#"{"scan_roots":[],"max_depth":6,"min_age_days":0,"exclude":[]}"#,
    )
    .unwrap();
    let cleaner = unique("cleaner");
    let mut service2 = Kill(
        cmd(&cleaner_home)
            .args([
                "serve",
                "--broker",
                &broker_at,
                "--name",
                &cleaner,
                "--allow-clean",
                "--controller",
                &ctl,
                "--key-file",
            ])
            .arg(&key)
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap(),
    );
    let mut done = String::new();
    for _ in 0..20 {
        assert!(
            service2.0.try_wait().is_ok_and(|s| s.is_none()),
            "the second service exited"
        );
        let mut c = cmd(&ctl_home);
        c.args([
            "clean",
            "--broker",
            &broker_at,
            "--name",
            &ctl,
            "--machines",
            &cleaner,
            "--wait",
            "20",
            "--json",
            "--id",
            "proj-rust",
            "--key-file",
        ])
        .arg(&key);
        done = run(&mut c);
        if done.contains("\"answer\": \"report\"") {
            break;
        }
        tokio::time::sleep(Duration::from_millis(500)).await;
    }
    assert!(done.contains("\"dry_run\": false"), "{done}");
    assert!(!t2.exists(), "the build folder was cleaned: {done}");
    assert!(
        cleaner_home.join("Projects/p/Cargo.toml").exists(),
        "the project stays"
    );

    // A stranger with another key gets nothing at all.
    let other = dir.path().join("other.key");
    run(cmd(&ctl_home).args(["key", "--key-file"]).arg(&other));
    let mut c = cmd(&ctl_home);
    c.args([
        "status",
        "--broker",
        &broker_at,
        "--name",
        &ctl,
        "--machines",
        &machine,
        "--wait",
        "3",
        "--json",
        "--key-file",
    ])
    .arg(&other);
    let stranger = run(&mut c);
    assert!(stranger.contains("unreachable"), "{stranger}");
}
