//! The command-line interface end to end, in a fake home: scan / clean / auto / usage /
//! config / schedule / themes. Tests that write configuration or delete files run on Linux
//! only, where `XDG_CONFIG_HOME` keeps them out of the developer's real settings.

use assert_cmd::Command;
use predicates::prelude::*;
use std::path::{Path, PathBuf};

/// A `cleansys` whose home, caches, config and project roots all live in `root`.
fn cli(root: &Path) -> Command {
    let home = root.join("home");
    std::fs::create_dir_all(&home).expect("create the fake home");
    let mut cmd = Command::cargo_bin("cleansys").expect("the cleansys binary is built");
    cmd.env_clear();
    for keep in [
        "PATH",
        "SYSTEMROOT",
        "SystemRoot",
        "WINDIR",
        // Where `cargo llvm-cov` collects the profile of this subprocess: without it the
        // CLI code these tests run is invisible to the coverage gate.
        "LLVM_PROFILE_FILE",
    ] {
        if let Some(v) = std::env::var_os(keep) {
            cmd.env(keep, v);
        }
    }
    let s = |p: PathBuf| p.to_string_lossy().into_owned();
    // The "Temporary Files" cleaner empties the temp folder: it must be the sandbox's own,
    // never the real /tmp of whoever runs the tests.
    let tmp = root.join("tmp");
    std::fs::create_dir_all(&tmp).expect("create the fake temp folder");
    cmd.env("TMPDIR", s(tmp.clone()))
        .env("TMP", s(tmp.clone()))
        .env("TEMP", s(tmp))
        .env("CLEANSYS_HOME", s(home.clone()))
        .env("HOME", s(home.clone()))
        .env("USERPROFILE", s(home.clone()))
        .env("XDG_CACHE_HOME", s(home.join(".cache")))
        .env("XDG_DATA_HOME", s(home.join(".local/share")))
        .env("XDG_CONFIG_HOME", s(root.join("config")))
        .env("XDG_STATE_HOME", s(home.join(".local/state")))
        .env("LOCALAPPDATA", s(home.join("AppData/Local")))
        .env("APPDATA", s(home.join("AppData/Roaming")))
        .env("CLEANSYS_SCAN_ROOTS", s(root.join("projects")))
        .env("CLEANSYS_DEEP_ROOTS", s(root.join("deep")));
    cmd
}

fn plant(path: &Path, bytes: usize) {
    std::fs::create_dir_all(path.parent().expect("a file path has a parent"))
        .expect("create the parent folder");
    std::fs::write(path, vec![1u8; bytes]).expect("write the planted file");
}

/// npm's cache: a plain user-land cleaner with the same layout on every OS.
fn npm_cache(root: &Path) -> PathBuf {
    root.join("home/.npm/_cacache/content-v2/blob.bin")
}

fn json(out: &[u8]) -> serde_json::Value {
    serde_json::from_slice(out)
        .unwrap_or_else(|e| panic!("not JSON ({e}): {}", String::from_utf8_lossy(out)))
}

#[test]
fn scan_json_reports_the_planted_cache_and_deletes_nothing() {
    let t = tempfile::tempdir().unwrap();
    plant(&npm_cache(t.path()), 50_000);
    let out = cli(t.path())
        .args(["scan", "--json", "--id", "dev-npm-yarn-pnpm-bun"])
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let v = json(&out.stdout);
    let c = &v.as_array().unwrap()[0];
    assert_eq!(c["id"], "dev-npm-yarn-pnpm-bun");
    assert_eq!(c["category"], "Developer Caches");
    assert!(c["bytes"].as_u64().unwrap() >= 50_000);
    assert!(c["items"][0]["path"].as_str().unwrap().contains("_cacache"));
    assert!(npm_cache(t.path()).exists(), "a scan never deletes");
}

#[test]
fn an_unknown_cleaner_id_is_an_error_that_names_it() {
    let t = tempfile::tempdir().unwrap();
    cli(t.path())
        .args(["scan", "--id", "no-such-cleaner"])
        .assert()
        .failure()
        .stderr(predicate::str::contains("no-such-cleaner"));
}

#[test]
fn scan_by_category_returns_only_that_category() {
    let t = tempfile::tempdir().unwrap();
    plant(&npm_cache(t.path()), 10_000);
    let out = cli(t.path())
        .args(["scan", "--json", "--category", "Developer Caches"])
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let v = json(&out.stdout);
    let all = v.as_array().unwrap();
    assert!(!all.is_empty());
    assert!(all.iter().all(|c| c["category"] == "Developer Caches"));
    assert!(
        all.iter()
            .any(|c| c["id"] == "dev-npm-yarn-pnpm-bun" && c["bytes"].as_u64() > Some(0))
    );
}

#[test]
fn clean_dry_run_reports_but_keeps_the_files() {
    let t = tempfile::tempdir().unwrap();
    plant(&npm_cache(t.path()), 20_000);
    let out = cli(t.path())
        .args([
            "clean",
            "--dry-run",
            "--yes",
            "--json",
            "--id",
            "dev-npm-yarn-pnpm-bun",
        ])
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(String::from_utf8_lossy(&out.stdout).contains("dev-npm-yarn-pnpm-bun"));
    assert!(npm_cache(t.path()).exists(), "--dry-run must not delete");
}

#[cfg(target_os = "linux")]
#[test]
fn clean_for_real_removes_only_what_the_cleaner_owns() {
    let t = tempfile::tempdir().unwrap();
    let cache = npm_cache(t.path());
    let neighbour = t.path().join("home/.npm/keep-me.txt");
    plant(&cache, 20_000);
    plant(&neighbour, 10);
    cli(t.path())
        .args(["clean", "--yes", "--id", "dev-npm-yarn-pnpm-bun"])
        .assert()
        .success();
    assert!(!cache.exists(), "the cache is gone");
    assert!(neighbour.exists(), "files beside it stay");
}

#[test]
fn auto_dry_run_lists_recommended_cleaners_without_deleting() {
    let t = tempfile::tempdir().unwrap();
    plant(&npm_cache(t.path()), 20_000);
    let out = cli(t.path())
        .args(["auto", "--dry-run", "--json"])
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(json(&out.stdout).is_array());
    assert!(npm_cache(t.path()).exists());
}

#[test]
fn usage_shows_the_biggest_folder_first() {
    let t = tempfile::tempdir().unwrap();
    let dir = t.path().join("tree");
    plant(&dir.join("big/a.bin"), 300_000);
    plant(&dir.join("small/b.bin"), 1_000);
    let out = cli(t.path())
        .args([
            "usage",
            &dir.to_string_lossy(),
            "--depth",
            "1",
            "--top",
            "5",
        ])
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let text = String::from_utf8_lossy(&out.stdout);
    let (big, small) = (text.find("big"), text.find("small"));
    assert!(big.is_some() && small.is_some(), "{text}");
    assert!(big < small, "biggest first:\n{text}");
}

#[test]
fn list_themes_offers_every_theme_and_an_unknown_theme_is_refused() {
    let t = tempfile::tempdir().unwrap();
    let out = cli(t.path()).arg("--list-themes").output().unwrap();
    let text = String::from_utf8_lossy(&out.stdout);
    assert!(
        text.lines().count() > 100,
        "{} themes",
        text.lines().count()
    );
    assert!(text.lines().any(|l| l == "System") && text.lines().any(|l| l == "Pip Boy"));
    cli(t.path())
        .args(["--theme", "definitely-not-a-theme", "list"])
        .assert()
        .failure()
        .stderr(predicate::str::contains("unknown theme"));
}

#[cfg(target_os = "linux")]
#[test]
fn config_changes_are_saved_and_shown() {
    let t = tempfile::tempdir().unwrap();
    let projects = t.path().join("code");
    std::fs::create_dir_all(&projects).unwrap();
    let p = projects.to_string_lossy().into_owned();
    for args in [
        vec!["config", "add-root", p.as_str()],
        vec!["config", "exclude", "**/keep-this/**"],
        vec!["config", "min-age", "30"],
    ] {
        cli(t.path()).args(&args).assert().success();
    }
    let shown = cli(t.path()).args(["config", "show"]).output().unwrap();
    let text = String::from_utf8_lossy(&shown.stdout);
    assert!(text.contains("keep-this") && text.contains("30"), "{text}");
    assert!(
        text.contains("from CLEANSYS_SCAN_ROOTS"),
        "says the env overrides it: {text}"
    );
    assert!(
        text.contains(&format!("saved in engine.json: {p}")),
        "{text}"
    );
    // The session's CLEANSYS_SCAN_ROOTS (set by `cli`) must never be written to disk.
    let engine = t.path().join("config/cleansys/engine.json");
    let saved = std::fs::read_to_string(&engine).unwrap();
    assert!(saved.contains(&p), "{saved}");
    assert!(
        !saved.contains("projects"),
        "env override leaked into engine.json: {saved}"
    );
    let no_env = cli(t.path())
        .env_remove("CLEANSYS_SCAN_ROOTS")
        .args(["config", "show"])
        .output()
        .unwrap();
    let text = String::from_utf8_lossy(&no_env.stdout);
    assert!(text.contains("(configured)") && text.contains(&p), "{text}");
    cli(t.path())
        .args(["config", "remove-root", p.as_str()])
        .assert()
        .success();
    let saved = std::fs::read_to_string(&engine).unwrap();
    assert!(!saved.contains(&p), "root removed: {saved}");
}

#[cfg(target_os = "linux")]
#[test]
fn schedule_show_works_without_a_schedule() {
    let t = tempfile::tempdir().unwrap();
    cli(t.path()).args(["schedule", "show"]).assert().success();
}

/// A `schedules.json` of paused schedules (so no test ever installs a real OS job).
#[cfg(target_os = "linux")]
fn seed_schedules(root: &Path, ids: &[&str]) {
    let list: Vec<serde_json::Value> = ids
        .iter()
        .map(|id| {
            serde_json::json!({ "id": id, "enabled": false, "frequency": "hourly", "minute": 15 })
        })
        .collect();
    let dir = root.join("config/cleansys");
    std::fs::create_dir_all(&dir).expect("create the config dir");
    std::fs::write(
        dir.join("schedules.json"),
        serde_json::to_string(&list).expect("serialize the schedules"),
    )
    .expect("write schedules.json");
}

#[cfg(target_os = "linux")]
#[test]
fn schedule_show_lists_every_schedule_with_its_state() {
    let t = tempfile::tempdir().unwrap();
    seed_schedules(t.path(), &["default", "2"]);
    cli(t.path())
        .args(["schedule", "show"])
        .assert()
        .success()
        .stdout(predicate::str::contains("[default] Hourly at :15"))
        .stdout(predicate::str::contains("[2] Hourly at :15"))
        .stdout(predicate::str::contains("paused"));
}

#[cfg(target_os = "linux")]
#[test]
fn schedule_pause_remove_and_run_now_need_an_id_once_there_are_several() {
    let t = tempfile::tempdir().unwrap();
    seed_schedules(t.path(), &["default", "2"]);
    for sub in ["pause", "resume", "remove", "run-now"] {
        cli(t.path())
            .args(["schedule", sub])
            .assert()
            .failure()
            .stderr(predicate::str::contains("several schedules"));
        cli(t.path())
            .args(["schedule", sub, "nope"])
            .assert()
            .failure()
            .stderr(predicate::str::contains("no schedule with id 'nope'"));
    }
}

#[cfg(target_os = "linux")]
#[test]
fn schedule_remove_deletes_only_the_named_schedule() {
    let t = tempfile::tempdir().unwrap();
    seed_schedules(t.path(), &["default", "2"]);
    cli(t.path())
        .args(["schedule", "remove", "2"])
        .assert()
        .success()
        .stdout(predicate::str::contains("Schedule 2 removed"));
    let out = cli(t.path()).args(["schedule", "show"]).output().unwrap();
    let text = String::from_utf8_lossy(&out.stdout);
    assert!(
        text.contains("[default]") && !text.contains("[2]"),
        "{text}"
    );
    // The only one left needs no id.
    cli(t.path())
        .args(["schedule", "remove"])
        .assert()
        .success();
    cli(t.path())
        .args(["schedule", "show"])
        .assert()
        .success()
        .stdout(predicate::str::contains("No schedule yet"));
}

#[cfg(target_os = "linux")]
#[test]
fn a_paused_schedule_does_nothing_when_its_job_fires_and_unknown_ones_fail() {
    let t = tempfile::tempdir().unwrap();
    seed_schedules(t.path(), &["default", "2"]);
    for args in [
        vec!["auto", "--scheduled", "--schedule", "2"],
        vec!["auto", "--scheduled"],
        vec!["schedule", "run-now", "2"],
    ] {
        cli(t.path())
            .args(args)
            .assert()
            .success()
            .stdout(predicate::str::contains("paused — nothing to do"));
    }
    cli(t.path())
        .args(["auto", "--scheduled", "--schedule", "ghost"])
        .assert()
        .failure()
        .stderr(predicate::str::contains("no such schedule"));
}

#[cfg(target_os = "linux")]
#[test]
fn an_old_single_schedule_file_still_shows_up_as_the_default() {
    let t = tempfile::tempdir().unwrap();
    let dir = t.path().join("config/cleansys");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        dir.join("schedule.json"),
        r#"{"frequency":"daily","hour":2,"minute":0,"scope":"recommended"}"#,
    )
    .unwrap();
    cli(t.path())
        .args(["schedule", "show"])
        .assert()
        .success()
        .stdout(predicate::str::contains("[default] Daily at 02:00"));
}

#[test]
fn schedule_install_rejects_bad_ids_before_touching_the_os() {
    let t = tempfile::tempdir().unwrap();
    cli(t.path())
        .args(["schedule", "install", "--schedule", "a b"])
        .assert()
        .failure();
    cli(t.path())
        .args(["schedule", "install", "--schedule", "x", "--new"])
        .assert()
        .failure(); // conflicting flags
}

#[test]
fn schedule_install_rejects_bad_interval_and_frequency_before_touching_the_os() {
    let t = tempfile::tempdir().unwrap();
    for args in [
        [
            "schedule",
            "install",
            "--every",
            "minutes",
            "--interval",
            "0",
        ],
        [
            "schedule",
            "install",
            "--every",
            "minutes",
            "--interval",
            "60",
        ],
        [
            "schedule",
            "install",
            "--every",
            "secondly",
            "--interval",
            "5",
        ],
    ] {
        cli(t.path()).args(args).assert().failure();
    }
}

#[cfg(target_os = "linux")]
#[test]
fn scanning_lists_switches_a_category_off_and_refuses_unknown_names() {
    let t = tempfile::tempdir().unwrap();
    let list = |t: &std::path::Path| {
        String::from_utf8_lossy(&cli(t).arg("scanning").output().unwrap().stdout).to_string()
    };
    let before = list(t.path());
    assert!(before.contains("Project Build Artifacts") && before.contains("off"));
    cli(t.path())
        .args(["scanning", "on", "project build artifacts"])
        .assert()
        .success()
        .stdout(predicate::str::contains("Scanning on for category"));
    let line = |s: &str| {
        s.lines()
            .find(|l| l.contains("Project Build Artifacts"))
            .unwrap()
            .to_string()
    };
    assert!(line(&list(t.path())).trim_end().ends_with("on"));
    cli(t.path())
        .args(["scanning", "off", "no-such-thing"])
        .assert()
        .failure()
        .stderr(predicate::str::contains("unknown category or cleaner id"));
}
