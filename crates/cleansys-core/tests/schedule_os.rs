//! Schedule changes against the **real** install code (Linux, systemd user units), with a
//! fake `systemctl` on `PATH` and everything inside a temporary home: a failing `enable`, and
//! a real crash (the process is killed with SIGKILL in the middle of the install, like a
//! power cut) that the next start must finish.
//!
//! The scenario runs in child processes with the sandbox in their environment (the home,
//! `PATH` and the saga log are process-wide, and the workspace forbids `unsafe`).
#![cfg(all(target_os = "linux", not(miri)))]
#![allow(clippy::unwrap_used, reason = "test helpers: a failure should panic")]

use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;

use cleansys_core::engine::schedule::{self, Backend, Frequency, Schedule};
use cleansys_core::engine::schedule_txn::Recovered;

/// Which part of the scenario this process plays (unset: the parent, which only starts it).
const ROLE: &str = "CLEANSYS_TEST_ROLE";
/// The sandbox home, for the child processes.
const HOME_VAR: &str = "CLEANSYS_TEST_SANDBOX";

/// A fake `systemctl`: logs every call; `enable` fails once when `fail-once` exists, always
/// while `fail-enable` exists, and kills its
/// parent (the process that is installing) when `crash-on-enable` exists.
fn fake_systemctl(home: &Path) {
    let bin = home.join("bin");
    std::fs::create_dir_all(&bin).unwrap();
    let script = format!(
        "#!/bin/sh\necho \"$@\" >> '{log}'\n\
         case \"$*\" in\n\
         *enable*) [ -e '{h}/crash-on-enable' ] && kill -9 $PPID; [ -e '{h}/fail-once' ] && {{ rm -f '{h}/fail-once'; echo 'boom' >&2; exit 1; }}; [ -e '{h}/fail-enable' ] && {{ echo 'boom' >&2; exit 1; }} ;;\n\
         esac\nexit 0\n",
        log = home.join("systemctl.log").display(),
        h = home.display()
    );
    let p = bin.join("systemctl");
    std::fs::write(&p, script).unwrap();
    std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
}

/// The environment of a sandboxed process: its own home, config folder and `PATH`.
fn sandbox_env(cmd: &mut Command, home: &Path) {
    fake_systemctl(home);
    cmd.env("HOME", home)
        .env("CLEANSYS_HOME", home)
        .env("XDG_CONFIG_HOME", home.join(".config"))
        .env("XDG_CACHE_HOME", home.join(".cache"))
        .env("XDG_DATA_HOME", home.join(".local/share"))
        .env(
            "PATH",
            format!("{}:/usr/bin:/bin", home.join("bin").display()),
        )
        .env(HOME_VAR, home);
}

fn units(home: &Path) -> Vec<String> {
    let dir = home.join(".config/systemd/user");
    let mut v: Vec<String> = std::fs::read_dir(dir)
        .map(|d| {
            d.flatten()
                .map(|e| e.file_name().to_string_lossy().into_owned())
                .collect()
        })
        .unwrap_or_default();
    v.sort();
    v
}

fn daily(hour: u8) -> Schedule {
    Schedule {
        id: "default".into(),
        enabled: true,
        frequency: Frequency::Daily,
        hour,
        minute: 5,
        backend: Backend::Systemd,
        ..Schedule::default()
    }
}

fn log_lines(home: &Path) -> Vec<String> {
    std::fs::read_to_string(home.join("systemctl.log"))
        .unwrap_or_default()
        .lines()
        .map(str::to_string)
        .collect()
}

/// The unit file's schedule time, to tell old from new.
fn timer_hour(home: &Path) -> String {
    let t = std::fs::read_to_string(home.join(".config/systemd/user/cleansys.timer")).unwrap();
    t.lines()
        .find(|l| l.contains("OnCalendar"))
        .unwrap()
        .to_string()
}

fn role() -> Option<String> {
    std::env::var(ROLE).ok()
}

fn sandbox_home() -> PathBuf {
    PathBuf::from(std::env::var_os(HOME_VAR).expect("started by the parent test"))
}

/// The process that gets killed: it installs a schedule and the fake `systemctl` kills it in
/// `enable`, like a power cut.
#[test]
fn crash_child() {
    if role().as_deref() != Some("crash") {
        return;
    }
    let _ = schedule::upsert(&daily(7));
    unreachable!("the process should have been killed in `enable`");
}

/// The parent: runs the scenario in a sandboxed child process (no `set_var`, no `unsafe`).
#[test]
fn real_schedule_install_fails_cleanly_and_survives_a_real_crash() {
    if role().is_some() {
        return;
    }
    let tmp = tempfile::tempdir().unwrap();
    let mut c = Command::new(std::env::current_exe().unwrap());
    sandbox_env(&mut c, tmp.path());
    let out = c
        .args(["--exact", "scenario", "--nocapture", "--test-threads=1"])
        .env(ROLE, "scenario")
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}\n{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(String::from_utf8_lossy(&out.stdout).contains("scenario done"));
}

#[test]
fn scenario() {
    if role().as_deref() != Some("scenario") {
        return;
    }
    let home = sandbox_home();

    // 1. A normal install: the units are written, the timer is enabled, the list is saved.
    let job = schedule::upsert(&daily(4)).unwrap().unwrap();
    assert_eq!(job.backend, "systemd timer");
    assert_eq!(units(&home), ["cleansys.service", "cleansys.timer"]);
    assert!(timer_hour(&home).contains("04:05"), "{}", timer_hour(&home));
    assert!(log_lines(&home).iter().any(|l| l.contains("enable --now")));
    assert_eq!(schedule::list().len(), 1);

    // 2a. `enable` fails once: the earlier steps are undone, the old job is put back, and the
    //     old list returns. Nothing is left to resume.
    std::fs::write(home.join("fail-once"), "").unwrap();
    let e = schedule::upsert(&daily(9)).unwrap_err().to_string();
    assert!(
        e.contains("install the job") && e.contains("nothing was changed"),
        "{e}"
    );
    assert_eq!(
        schedule::get("default").unwrap().hour,
        4,
        "the old list is back"
    );
    assert!(
        timer_hour(&home).contains("04:05"),
        "the old job was put back: {}",
        timer_hour(&home)
    );
    assert_eq!(units(&home), ["cleansys.service", "cleansys.timer"]);
    assert!(
        schedule::recover_interrupted().unwrap().is_none(),
        "nothing left half done"
    );

    // 2b. `enable` keeps failing (systemd is broken): even putting the old job back fails. That
    //     is reported honestly, the unfinished change is kept, and once systemd works again the
    //     next start finishes undoing it: the old list and the old job.
    std::fs::write(home.join("fail-enable"), "").unwrap();
    let e = schedule::upsert(&daily(9)).unwrap_err().to_string();
    assert!(
        e.contains("could not undo") && e.contains("next start"),
        "{e}"
    );
    assert!(home.join(".config/cleansys/schedule-intent.json").exists());
    std::fs::remove_file(home.join("fail-enable")).unwrap();
    let got = schedule::recover_interrupted().unwrap();
    assert!(matches!(got, Some(Recovered::Undone(_))), "{got:?}");
    assert_eq!(
        schedule::get("default").unwrap().hour,
        4,
        "the old list is back"
    );
    assert!(timer_hour(&home).contains("04:05"), "{}", timer_hour(&home));
    assert_eq!(units(&home), ["cleansys.service", "cleansys.timer"]);
    assert!(!home.join(".config/cleansys/schedule-intent.json").exists());

    // 3. A REAL crash: a child installs hour 7, and `enable` kills it (SIGKILL) halfway.
    std::fs::write(home.join("crash-on-enable"), "").unwrap();
    let me = std::env::current_exe().unwrap();
    let status = Command::new(me)
        .args(["--exact", "crash_child", "--nocapture", "--test-threads=1"])
        .env(ROLE, "crash")
        .status()
        .unwrap();
    assert!(!status.success(), "the child must not have finished");
    std::fs::remove_file(home.join("crash-on-enable")).unwrap();
    // The crash left the very state the transaction exists to repair: the list was saved with
    // the new hour, the old job removed, the new one not enabled — and the intent says so.
    assert!(home.join(".config/cleansys/schedule-intent.json").exists());
    assert_eq!(
        schedule::get("default").unwrap().hour,
        7,
        "saved before the crash"
    );

    // The next start finishes it.
    let got = schedule::recover_interrupted().unwrap();
    assert!(matches!(got, Some(Recovered::Completed(_))), "{got:?}");
    assert!(
        timer_hour(&home).contains("07:05"),
        "the new job runs: {}",
        timer_hour(&home)
    );
    assert_eq!(units(&home), ["cleansys.service", "cleansys.timer"]);
    assert!(!home.join(".config/cleansys/schedule-intent.json").exists());
    let enables = log_lines(&home)
        .iter()
        .filter(|l| l.contains("enable --now"))
        .count();
    assert!(
        enables >= 3,
        "install, the killed attempt, the resumed one: {enables}"
    );
    // And a second start finds nothing to do.
    assert!(schedule::recover_interrupted().unwrap().is_none());

    // 4. Removing: the job, the units and the list entry all go.
    schedule::remove("default").unwrap();
    assert!(units(&home).is_empty(), "{:?}", units(&home));
    assert!(schedule::list().is_empty());
    println!("scenario done");
}
