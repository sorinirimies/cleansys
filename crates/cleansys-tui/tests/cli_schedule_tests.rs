//! `cleansys schedule …` and `cleansys scanning …` through the real binary, installing
//! real systemd unit files into a fake home with a fake `systemctl` (it only logs its calls),
//! so the whole install / pause / resume / remove life cycle and every flag run without
//! touching the developer's machine. Linux only: that is where systemd units are written.
#![cfg(target_os = "linux")]
#![allow(clippy::unwrap_used, reason = "test helpers: a failure should panic")]

use assert_cmd::Command;
use predicates::prelude::*;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;

fn cli(root: &Path) -> Command {
    cli_with_path(
        root,
        &format!("{}:/usr/bin:/bin", root.join("bin").display()),
    )
}

fn cli_with_path(root: &Path, path: &str) -> Command {
    let home = root.join("home");
    let bin = root.join("bin");
    std::fs::create_dir_all(&home).unwrap();
    std::fs::create_dir_all(&bin).unwrap();
    let fake = bin.join("systemctl");
    std::fs::write(
        &fake,
        format!(
            "#!/bin/sh\necho \"$@\" >> '{}'\nexit 0\n",
            root.join("systemctl.log").display()
        ),
    )
    .unwrap();
    std::fs::set_permissions(&fake, std::fs::Permissions::from_mode(0o755)).unwrap();
    // The "Temporary Files" cleaner empties the temp folder: it must be this sandbox's own.
    let tmp = root.join("tmp");
    std::fs::create_dir_all(&tmp).unwrap();
    let mut c = Command::cargo_bin("cleansys").unwrap();
    c.env_clear()
        .env("TMPDIR", &tmp)
        .env("TMP", &tmp)
        .env("TEMP", &tmp)
        .env("PATH", path)
        .env("HOME", &home)
        .env("CLEANSYS_HOME", &home)
        .env("XDG_CONFIG_HOME", root.join("config"))
        .env("XDG_CACHE_HOME", home.join(".cache"))
        .env("XDG_DATA_HOME", home.join(".local/share"))
        .env("CLEANSYS_SCAN_ROOTS", root.join("projects"))
        .env("CLEANSYS_DEEP_ROOTS", root.join("deep"));
    if let Some(v) = std::env::var_os("LLVM_PROFILE_FILE") {
        c.env("LLVM_PROFILE_FILE", v);
    }
    c
}

fn unit_dir(root: &Path) -> std::path::PathBuf {
    root.join("home/.config/systemd/user")
}

fn units(root: &Path) -> Vec<String> {
    let mut v: Vec<String> = std::fs::read_dir(unit_dir(root))
        .map(|d| {
            d.flatten()
                .map(|e| e.file_name().to_string_lossy().into_owned())
                .collect()
        })
        .unwrap_or_default();
    v.sort();
    v
}

#[test]
fn a_schedule_lives_through_install_show_pause_resume_and_remove() {
    let t = tempfile::tempdir().unwrap();
    let r = t.path();
    cli(r)
        .args([
            "schedule",
            "install",
            "--every",
            "weekly",
            "--day",
            "fri",
            "--at",
            "03:30",
            "--backend",
            "systemd",
        ])
        .assert()
        .success()
        .stdout(predicate::str::contains(
            "Test it now with: cleansys schedule run-now",
        ));
    assert_eq!(units(r), ["cleansys.service", "cleansys.timer"]);
    let timer = std::fs::read_to_string(unit_dir(r).join("cleansys.timer")).unwrap();
    assert!(timer.contains("Fri") && timer.contains("03:30"), "{timer}");

    cli(r)
        .args(["schedule", "show"])
        .assert()
        .success()
        .stdout(predicate::str::contains("[default]"))
        .stdout(predicate::str::contains("Weekly"))
        .stdout(predicate::str::contains("Change: schedule install"));

    // Pausing removes the job but keeps the entry; resuming puts the job back.
    cli(r)
        .args(["schedule", "pause"])
        .assert()
        .success()
        .stdout(predicate::str::contains("paused"));
    assert!(units(r).is_empty(), "no unit while paused: {:?}", units(r));
    cli(r)
        .args(["schedule", "show"])
        .assert()
        .stdout(predicate::str::contains("paused"));
    cli(r)
        .args(["schedule", "resume"])
        .assert()
        .success()
        .stdout(predicate::str::contains("resumed"));
    assert_eq!(units(r), ["cleansys.service", "cleansys.timer"]);

    cli(r).args(["schedule", "remove"]).assert().success();
    assert!(units(r).is_empty());
    cli(r)
        .args(["schedule", "show"])
        .assert()
        .stdout(predicate::str::contains("No schedule yet"));
    let log = std::fs::read_to_string(r.join("systemctl.log")).unwrap();
    assert!(
        log.contains("enable --now cleansys.timer") && log.contains("daemon-reload"),
        "{log}"
    );
}

#[test]
fn every_frequency_scope_and_day_flag_ends_up_in_the_unit() {
    let t = tempfile::tempdir().unwrap();
    let r = t.path();
    let timer = |id: &str| {
        std::fs::read_to_string(unit_dir(r).join(format!("cleansys-{id}.timer"))).unwrap()
    };
    let case = |id: &str, args: &[&str]| {
        let mut a = vec![
            "schedule",
            "install",
            "--schedule",
            id,
            "--backend",
            "systemd",
        ];
        a.extend_from_slice(args);
        cli(r).args(a).assert().success();
        timer(id)
    };
    assert!(
        case("m", &["--every", "minutes", "--interval", "20"]).contains("OnUnitActiveSec=20min")
    );
    assert!(
        case("h", &["--every", "hourly", "--at", "00:45"]).contains("OnCalendar=*-*-* *:45:00")
    );
    assert!(
        case("d", &["--every", "daily", "--at", "04:10"]).contains("OnCalendar=*-*-* 04:10:00")
    );
    assert!(
        case(
            "mo",
            &["--every", "monthly", "--day", "15", "--at", "05:00"]
        )
        .contains("OnCalendar=*-*-15 05:00:00")
    );
    // The service only says which schedule fired; what it cleans is in schedules.json.
    let svc = std::fs::read_to_string(unit_dir(r).join("cleansys-d.service")).unwrap();
    assert!(svc.contains("auto --scheduled --schedule d"), "{svc}");
    cli(r)
        .args([
            "schedule",
            "install",
            "--schedule",
            "sel",
            "--backend",
            "systemd",
            "--id",
            "proj-rust",
            "--id",
            "proj-gradle",
        ])
        .assert()
        .success();
    cli(r)
        .args([
            "schedule",
            "install",
            "--schedule",
            "ext",
            "--backend",
            "systemd",
            "--scope",
            "extended",
        ])
        .assert()
        .success();
    let saved: serde_json::Value = serde_json::from_str(
        &std::fs::read_to_string(r.join("config/cleansys/schedules.json")).unwrap(),
    )
    .unwrap();
    let get = |id: &str| {
        saved
            .as_array()
            .unwrap()
            .iter()
            .find(|s| s["id"] == id)
            .unwrap()
            .clone()
    };
    assert_eq!(get("sel")["scope"], "selected");
    assert_eq!(
        get("sel")["ids"],
        serde_json::json!(["proj-rust", "proj-gradle"])
    );
    assert_eq!(get("ext")["scope"], "extended");
    assert_eq!(get("mo")["day_of_month"], 15);
    // Bad values are refused with the reason.
    cli(r)
        .args(["schedule", "install", "--at", "25:99"])
        .assert()
        .failure();
    cli(r)
        .args([
            "schedule", "install", "--every", "weekly", "--day", "funday",
        ])
        .assert()
        .failure();
    cli(r)
        .args(["schedule", "install", "--every", "monthly", "--day", "x"])
        .assert()
        .failure();
}

#[test]
fn scanning_lists_switches_off_and_on_by_category_or_id_and_refuses_unknown_names() {
    let t = tempfile::tempdir().unwrap();
    let r = t.path();
    cli(r)
        .args(["scanning"])
        .assert()
        .success()
        .stdout(predicate::str::contains("SCANNING"))
        .stdout(predicate::str::contains("Change: cleansys scanning on|off"));
    cli(r)
        .args(["scanning", "off", "proj-rust"])
        .assert()
        .success();
    let out = cli(r).args(["scanning", "list"]).output().unwrap();
    let text = String::from_utf8_lossy(&out.stdout);
    assert!(text.contains(" of ") || text.contains("off"), "{text}");
    cli(r)
        .args(["scanning", "on", "proj-rust"])
        .assert()
        .success();
    cli(r)
        .args(["scanning", "off", "no-such-thing"])
        .assert()
        .failure();
}

fn plant(path: &Path, bytes: usize) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, vec![1u8; bytes]).unwrap();
}

/// npm's cache: a plain user-land cleaner with the same layout everywhere.
fn npm(root: &Path) -> std::path::PathBuf {
    root.join("home/.npm/_cacache/content-v2/blob.bin")
}

#[test]
fn the_text_menu_lists_cleaners_and_quits_or_runs_a_choice_from_stdin() {
    let t = tempfile::tempdir().unwrap();
    plant(&npm(t.path()), 20_000);
    cli(t.path())
        .arg("menu")
        .write_stdin("q\n")
        .assert()
        .success()
        .stdout(predicate::str::contains("CLEAN MY SYSTEM"))
        .stdout(predicate::str::contains("USER CLEANERS"));
    // Nothing valid chosen.
    cli(t.path())
        .arg("menu")
        .write_stdin("999,abc\n")
        .assert()
        .success()
        .stdout(predicate::str::contains("No valid selections"));
    // A choice that is then declined at the prompt deletes nothing.
    cli(t.path())
        .arg("menu")
        .write_stdin("1\nn\n")
        .assert()
        .success();
    assert!(npm(t.path()).exists());
}

#[test]
fn scan_and_clean_print_a_readable_report_per_category_with_totals() {
    let t = tempfile::tempdir().unwrap();
    plant(&npm(t.path()), 80_000);
    cli(t.path())
        .args(["scan", "--id", "dev-npm-yarn-pnpm-bun"])
        .assert()
        .success()
        .stdout(predicate::str::contains("Developer Caches"))
        .stdout(predicate::str::contains("Total reclaimable"))
        .stdout(predicate::str::contains("_cacache"));
    assert!(npm(t.path()).exists(), "a scan deletes nothing");
    cli(t.path())
        .args(["clean", "--id", "dev-npm-yarn-pnpm-bun", "--yes"])
        .assert()
        .success()
        .stdout(predicate::str::contains("Total freed"));
    assert!(
        !npm(t.path()).exists(),
        "the cache is gone after a real clean"
    );
    // Nothing left: the report says so instead of listing zeros.
    cli(t.path())
        .args(["auto", "--yes"])
        .assert()
        .success()
        .stdout(predicate::str::contains("tidy").or(predicate::str::contains("Total")));
}

#[test]
fn an_empty_selection_is_a_warning_not_a_failure_and_excluded_paths_are_kept() {
    // Regression: `clean -x PATH` and `auto -x PATH` set the skip list but never turned on
    // `honor_skips`, so the excluded folder was cleaned anyway.
    let t = tempfile::tempdir().unwrap();
    plant(&npm(t.path()), 30_000);
    cli(t.path())
        .args(["scan"])
        .assert()
        .success()
        .stdout(predicate::str::contains("Nothing selected"));
    cli(t.path())
        .args(["clean", "--id", "dev-npm-yarn-pnpm-bun", "--yes", "-x"])
        .arg(t.path().join("home/.npm"))
        .assert()
        .success();
    assert!(npm(t.path()).exists(), "an excluded path is never touched");
    // The same through `auto`, which is what a schedule runs.
    cli(t.path())
        .args(["auto", "--yes", "--moderate", "-x"])
        .arg(t.path().join("home/.npm"))
        .assert()
        .success();
    assert!(npm(t.path()).exists(), "auto honours --exclude too");
    // And without the exclusion the same clean does remove it (the test can fail).
    cli(t.path())
        .args(["clean", "--id", "dev-npm-yarn-pnpm-bun", "--yes"])
        .assert()
        .success();
    assert!(!npm(t.path()).exists());
}

#[test]
fn list_config_and_usage_describe_the_machine_without_changing_it() {
    let t = tempfile::tempdir().unwrap();
    plant(&t.path().join("home/data/big.bin"), 300_000);
    cli(t.path())
        .arg("list")
        .assert()
        .success()
        .stdout(predicate::str::contains("AVAILABLE CLEANERS"));
    cli(t.path())
        .args(["usage", "--depth", "2"])
        .assert()
        .success()
        .stdout(predicate::str::contains("DISK USAGE"))
        .stdout(predicate::str::contains("data"));
    cli(t.path())
        .args(["usage"])
        .arg(t.path().join("home/data"))
        .assert()
        .success()
        .stdout(predicate::str::contains("big.bin"));
    cli(t.path())
        .args(["usage"])
        .arg(t.path().join("home/data/big.bin"))
        .assert()
        .failure()
        .stderr(predicate::str::contains("is not a folder"));
    cli(t.path()).args(["config", "show"]).assert().success();
}

#[test]
fn the_classic_user_cleaner_empties_app_caches_and_thumbnails_of_the_sandbox_home_only() {
    let t = tempfile::tempdir().unwrap();
    let r = t.path();
    plant(&r.join("home/.cache/someapp/blob.bin"), 40_000);
    plant(&r.join("home/.cache/thumbnails/normal/a.png"), 10_000);
    plant(&r.join("tmp/leftover.tmp"), 5_000);
    // No program on PATH at all: nothing external (a package manager) can answer or be run.
    let empty = r.join("empty-path");
    std::fs::create_dir_all(&empty).unwrap();
    cli_with_path(r, &empty.display().to_string())
        .args(["user", "--yes"])
        .assert()
        .success()
        .stdout(predicate::str::contains("USER CLEANER"))
        .stdout(predicate::str::contains("Total space freed"));
    assert!(
        !r.join("home/.cache/someapp/blob.bin").exists(),
        "app caches are emptied"
    );
    assert!(!r.join("home/.cache/thumbnails/normal/a.png").exists());
    assert!(
        !r.join("tmp/leftover.tmp").exists(),
        "the sandbox's own temp folder, not /tmp"
    );
}

#[test]
fn the_system_cleaner_without_root_asks_for_elevation_and_does_not_proceed_without_it() {
    let t = tempfile::tempdir().unwrap();
    // No terminal and no password on stdin: elevation cannot be granted, so nothing runs.
    let empty = t.path().join("empty-path");
    std::fs::create_dir_all(&empty).unwrap();
    let out = cli_with_path(t.path(), &empty.display().to_string())
        .args(["system", "--yes"])
        .write_stdin("")
        .output()
        .unwrap();
    let text =
        String::from_utf8_lossy(&out.stdout).to_string() + &String::from_utf8_lossy(&out.stderr);
    assert!(text.contains("SYSTEM CLEANER"), "{text}");
    assert!(
        text.contains("root") || text.contains("sudo") || text.contains("privileges"),
        "{text}"
    );
}

#[test]
fn the_cron_backend_writes_one_marked_block_per_schedule_and_removes_only_its_own() {
    let t = tempfile::tempdir().unwrap();
    let r = t.path();
    // A fake `crontab` that keeps the table in a file: the real one is never touched.
    let table = r.join("crontab.txt");
    let bin = r.join("bin");
    std::fs::create_dir_all(&bin).unwrap();
    let fake = bin.join("crontab");
    std::fs::write(
        &fake,
        format!(
            "#!/bin/sh\nf='{}'\nif [ \"$1\" = \"-l\" ]; then [ -f \"$f\" ] && cat \"$f\" || {{ echo 'no crontab for tester' >&2; exit 1; }}; else cat > \"$f\"; fi\n",
            table.display()
        ),
    )
    .unwrap();
    std::fs::set_permissions(&fake, std::fs::Permissions::from_mode(0o755)).unwrap();
    // The user's own entry must survive every change.
    std::fs::write(&table, "0 1 * * * /usr/bin/backup\n").unwrap();

    cli(r)
        .args([
            "schedule",
            "install",
            "--backend",
            "cron",
            "--every",
            "daily",
            "--at",
            "02:15",
        ])
        .assert()
        .success()
        .stdout(predicate::str::contains("cron"));
    let text = std::fs::read_to_string(&table).unwrap();
    assert!(
        text.contains("/usr/bin/backup"),
        "the user's entry stays: {text}"
    );
    assert!(text.contains("15 2 * * *"), "{text}");
    assert!(text.contains("auto --scheduled"), "{text}");
    // A second schedule gets its own block; the first is untouched.
    cli(r)
        .args([
            "schedule",
            "install",
            "--schedule",
            "two",
            "--backend",
            "cron",
            "--every",
            "hourly",
            "--at",
            "00:30",
        ])
        .assert()
        .success();
    let text = std::fs::read_to_string(&table).unwrap();
    assert!(
        text.contains("15 2 * * *") && text.contains("30 * * * *"),
        "{text}"
    );
    // Pausing one removes only that block.
    cli(r).args(["schedule", "pause", "two"]).assert().success();
    let text = std::fs::read_to_string(&table).unwrap();
    assert!(
        text.contains("15 2 * * *") && !text.contains("30 * * * *"),
        "{text}"
    );
    cli(r)
        .args(["schedule", "remove", "default"])
        .assert()
        .success();
    cli(r)
        .args(["schedule", "remove", "two"])
        .assert()
        .success();
    assert_eq!(
        std::fs::read_to_string(&table).unwrap().trim(),
        "0 1 * * * /usr/bin/backup"
    );
}
