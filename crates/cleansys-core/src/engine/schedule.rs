//! Scheduled automatic cleaning.
//!
//! Any number of [`Schedule`]s (frequency, time, scope) are persisted to
//! `~/.config/cleansys/schedules.json`; each one is turned into its own native OS job
//! that runs `cleansys auto --scheduled --schedule <id>`. A schedule can be paused
//! (kept, but its OS job removed):
//!
//! | OS | Backend |
//! |----|---------|
//! | Linux | systemd user timer (preferred) or the user's crontab |
//! | macOS | launchd user agent (`~/Library/LaunchAgents`) |
//! | Windows | Task Scheduler (`schtasks`) |
//!
//! The job reads `schedules.json` at run time, so changing the *scope* needs
//! no reinstall — only a changed frequency/time does (the UI does this for
//! you). Unattended runs only ever touch user-land cleaners and never
//! `caution`-risk ones unless you explicitly picked them.

use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::process::Command;
#[cfg(all(unix, not(target_os = "macos")))]
use std::process::Stdio;

pub const TASK_NAME: &str = "CleanSys";
/// Id of the first schedule; its OS job keeps the pre-multi-schedule names.
pub const DEFAULT_ID: &str = "default";
pub const LAUNCHD_LABEL: &str = "io.github.sorinirimies.cleansys";
const CRON_BEGIN: &str = "# >>> cleansys (managed) >>>";
const CRON_END: &str = "# <<< cleansys (managed) <<<";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Frequency {
    /// Every `interval_minutes` minutes (1–59); hour/minute are ignored.
    Minutes,
    /// Every hour, at `minute` past (the `hour` field is ignored).
    Hourly,
    Daily,
    Weekly,
    Monthly,
}

/// What an unattended run cleans.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Scope {
    /// Only `safe` user-land cleaners (the "recommended" preset).
    Recommended,
    /// `safe` + `moderate` user-land cleaners (slower to regenerate).
    Extended,
    /// Exactly the cleaner ids listed in [`Schedule::ids`].
    Selected,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Backend {
    /// Best available for this OS (Linux: systemd if usable, else cron).
    Auto,
    Systemd,
    Cron,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Schedule {
    /// Letters, digits, `-` and `_`; names the OS job. [`DEFAULT_ID`] for the first one.
    pub id: String,
    /// `false` = paused: kept in the list, OS job removed.
    pub enabled: bool,
    pub frequency: Frequency,
    pub hour: u8,
    pub minute: u8,
    /// Interval for [`Frequency::Minutes`] (1–59).
    pub interval_minutes: u8,
    /// 0 = Sunday … 6 = Saturday (weekly).
    pub weekday: u8,
    /// 1–28 (monthly).
    pub day_of_month: u8,
    pub scope: Scope,
    /// Cleaner ids for [`Scope::Selected`].
    pub ids: Vec<String>,
    pub backend: Backend,
}

impl Default for Schedule {
    fn default() -> Self {
        Self {
            id: DEFAULT_ID.to_string(),
            enabled: true,
            frequency: Frequency::Weekly,
            hour: 3,
            minute: 30,
            interval_minutes: 15,
            weekday: 0,
            day_of_month: 1,
            scope: Scope::Recommended,
            ids: Vec::new(),
            backend: Backend::Auto,
        }
    }
}

pub const WEEKDAYS: [&str; 7] = [
    "Sunday",
    "Monday",
    "Tuesday",
    "Wednesday",
    "Thursday",
    "Friday",
    "Saturday",
];

/// Parse `3:30`, `03:30`, `0330`-less forms: `H:MM`/`HH:MM`.
/// Interval choices offered by every front-end; the current value is always included.
pub fn interval_options(current: u8) -> Vec<u8> {
    let mut v = vec![1u8, 2, 5, 10, 15, 20, 30, 45];
    if (1..=59).contains(&current) && !v.contains(&current) {
        v.push(current);
        v.sort_unstable();
    }
    v
}

/// Minute choices (5-minute steps); the current value is always included.
pub fn minute_options(current: u8) -> Vec<u8> {
    let mut v: Vec<u8> = (0..60).step_by(5).collect();
    if current < 60 && !v.contains(&current) {
        v.push(current);
        v.sort_unstable();
    }
    v
}

pub fn parse_time(s: &str) -> Result<(u8, u8)> {
    let (h, m) = s
        .trim()
        .split_once(':')
        .with_context(|| format!("time '{s}' must look like HH:MM"))?;
    let (h, m): (u8, u8) = (
        h.parse().with_context(|| format!("bad hour in '{s}'"))?,
        m.parse().with_context(|| format!("bad minute in '{s}'"))?,
    );
    if h > 23 || m > 59 {
        bail!("time '{s}' out of range (00:00–23:59)");
    }
    Ok((h, m))
}

/// Parse a weekday name/abbreviation (`sun`, `Monday`) or number 0–6.
pub fn parse_weekday(s: &str) -> Result<u8> {
    let l = s.trim().to_lowercase();
    if let Ok(n) = l.parse::<u8>()
        && n <= 6
    {
        return Ok(n);
    }
    WEEKDAYS
        .iter()
        .position(|d| d.to_lowercase().starts_with(&l) && l.len() >= 3)
        .map(|i| i as u8)
        .with_context(|| format!("unknown weekday '{s}'"))
}

impl Schedule {
    pub fn validate(&self) -> Result<()> {
        if self.id.is_empty()
            || self.id.len() > 32
            || !self
                .id
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
        {
            bail!("schedule id must be 1–32 letters, digits, '-' or '_'");
        }
        if self.hour > 23 || self.minute > 59 {
            bail!("invalid time {:02}:{:02}", self.hour, self.minute);
        }
        if !(1..=59).contains(&self.interval_minutes) {
            bail!("interval must be 1–59 minutes");
        }
        if self.weekday > 6 {
            bail!("weekday must be 0–6");
        }
        if !(1..=28).contains(&self.day_of_month) {
            bail!("day of month must be 1–28");
        }
        if self.scope == Scope::Selected && self.ids.is_empty() {
            bail!("scope 'selected' needs at least one cleaner id");
        }
        Ok(())
    }

    /// Human-readable summary, e.g. "Weekly on Sunday at 03:30".
    pub fn describe(&self) -> String {
        let at = format!("{:02}:{:02}", self.hour, self.minute);
        match self.frequency {
            Frequency::Minutes => match self.interval_minutes {
                1 => "Every minute".to_string(),
                n => format!("Every {n} minutes"),
            },
            Frequency::Hourly => format!("Hourly at :{:02}", self.minute),
            Frequency::Daily => format!("Daily at {at}"),
            Frequency::Weekly => format!(
                "Weekly on {} at {at}",
                WEEKDAYS[usize::from(self.weekday.min(6))]
            ),
            Frequency::Monthly => format!("Monthly on day {} at {at}", self.day_of_month),
        }
    }

    pub fn scope_label(&self) -> String {
        match self.scope {
            Scope::Recommended => "Recommended (safe caches only)".into(),
            Scope::Extended => "Extended (safe + moderate)".into(),
            Scope::Selected => format!("{} selected cleaner(s)", self.ids.len()),
        }
    }

    /// A fresh schedule with an id not used by any saved one.
    pub fn new_draft() -> Self {
        Self {
            id: next_id(&list()),
            ..Self::default()
        }
    }

    /// One-line label for lists: "Weekly on Sunday at 03:30 · Recommended (safe caches only)".
    pub fn summary(&self) -> String {
        format!("{} · {}", self.describe(), self.scope_label())
    }
}

// ── persistence ────────────────────────────────────────────────────────

/// Read the schedule list from config dir `dir`. Migrates a legacy single-schedule
/// `schedule.json` (older versions) to id `default`.
fn read_list(dir: &Path) -> Vec<Schedule> {
    if let Ok(text) = std::fs::read_to_string(dir.join("schedules.json")) {
        return serde_json::from_str(&text).unwrap_or_default();
    }
    std::fs::read_to_string(dir.join("schedule.json"))
        .ok()
        .and_then(|t| serde_json::from_str::<Schedule>(&t).ok())
        .map(|mut s| {
            s.id = DEFAULT_ID.to_string();
            vec![s]
        })
        .unwrap_or_default()
}

/// Write the list to `dir` and drop the legacy file.
fn write_list(dir: &Path, all: &[Schedule]) -> Result<()> {
    // All or nothing: this file is the list of schedules, and a truncated one reads as none.
    crate::utils::write_atomic(
        &dir.join("schedules.json"),
        serde_json::to_string_pretty(all)?.as_bytes(),
    )?;
    std::fs::remove_file(dir.join("schedule.json")).ok();
    Ok(())
}

/// Add `s`, or replace the entry with the same id.
pub(super) fn upsert_in(all: &mut Vec<Schedule>, s: &Schedule) {
    match all.iter_mut().find(|x| x.id == s.id) {
        Some(slot) => *slot = s.clone(),
        None => all.push(s.clone()),
    }
}

/// All saved schedules, oldest first.
pub fn list() -> Vec<Schedule> {
    crate::settings::settings_dir()
        .map(|d| read_list(&d))
        .unwrap_or_default()
}

pub fn get(id: &str) -> Option<Schedule> {
    list().into_iter().find(|s| s.id == id)
}

/// Persist the whole list (and drop the legacy file).
pub fn save_list(all: &[Schedule]) -> Result<()> {
    write_list(&crate::settings::settings_dir()?, all)
}

/// `default` while the list is empty, else the smallest unused number.
pub fn next_id(all: &[Schedule]) -> String {
    if all.is_empty() {
        return DEFAULT_ID.to_string();
    }
    // len + 1 candidates always contain one that is free (pigeonhole).
    (2..=all.len() as u32 + 1)
        .map(|n| n.to_string())
        .find(|n| all.iter().all(|s| &s.id != n))
        .unwrap_or_default()
}

// ── per-schedule OS names ──────────────────────────────────────────────

fn is_default(id: &str) -> bool {
    id == DEFAULT_ID
}

/// systemd unit base name (`cleansys` for the default schedule, else `cleansys-<id>`).
pub fn unit_name(id: &str) -> String {
    if is_default(id) {
        "cleansys".into()
    } else {
        format!("cleansys-{id}")
    }
}

/// Windows Task Scheduler task name.
pub fn task_name(id: &str) -> String {
    if is_default(id) {
        TASK_NAME.into()
    } else {
        format!("{TASK_NAME}-{id}")
    }
}

/// launchd label.
pub fn launchd_label(id: &str) -> String {
    if is_default(id) {
        LAUNCHD_LABEL.into()
    } else {
        format!("{LAUNCHD_LABEL}.{id}")
    }
}

fn cron_markers(id: &str) -> (String, String) {
    if is_default(id) {
        (CRON_BEGIN.into(), CRON_END.into())
    } else {
        (
            format!("# >>> cleansys:{id} (managed) >>>"),
            format!("# <<< cleansys:{id} (managed) <<<"),
        )
    }
}

/// Outcome of the most recent scheduled/auto run, shown in the UIs.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct LastRun {
    /// Seconds since the Unix epoch.
    pub at: u64,
    pub bytes_freed: u64,
    pub items: usize,
    pub cleaners_run: usize,
    pub skipped: usize,
    pub failed: usize,
    pub scheduled: bool,
}

impl LastRun {
    /// `last_run.json` for the default schedule, else `last_run_<id>.json`.
    pub fn path_for(id: &str) -> Result<PathBuf> {
        let name = if is_default(id) {
            "last_run.json".to_string()
        } else {
            format!("last_run_{id}.json")
        };
        Ok(crate::settings::settings_dir()?.join(name))
    }

    pub fn load_for(id: &str) -> Option<Self> {
        serde_json::from_str(&std::fs::read_to_string(Self::path_for(id).ok()?).ok()?).ok()
    }

    pub fn save_for(&self, id: &str) -> Result<()> {
        let path = Self::path_for(id)?;
        crate::utils::write_atomic(&path, serde_json::to_string_pretty(self)?.as_bytes())?;
        Ok(())
    }

    /// "3 hours ago", "2 days ago", …
    pub fn ago(&self) -> String {
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_secs());
        let s = now.saturating_sub(self.at);
        match s {
            0..=59 => "just now".into(),
            60..=3599 => format!("{} min ago", s / 60),
            3600..=86_399 => format!("{} h ago", s / 3600),
            _ => format!("{} d ago", s / 86_400),
        }
    }
}

// ── installation state ────────────────────────────────────────────────

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InstalledJob {
    /// Which mechanism holds the job ("systemd timer", "cron", "launchd", "Task Scheduler").
    pub backend: &'static str,
}

pub fn exe_path() -> Result<PathBuf> {
    std::env::current_exe().context("cannot determine the cleansys executable path")
}

/// Directory for scheduled-run logs.
pub fn log_path() -> PathBuf {
    if cfg!(target_os = "macos") {
        crate::cleaners::platform::home_dir().map(|h| h.join("Library/Logs/cleansys-scheduled.log"))
    } else {
        crate::settings::settings_dir()
            .ok()
            .map(|d| d.join("scheduled.log"))
    }
    .unwrap_or_else(|| std::env::temp_dir().join("cleansys-scheduled.log"))
}

// ── generators (pure, unit-tested) ────────────────────────────────────

fn xml_escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

/// launchd plist for the schedule.
pub fn launchd_plist(s: &Schedule, exe: &Path, log: &Path) -> String {
    let mut cal = String::new();
    if !matches!(s.frequency, Frequency::Hourly | Frequency::Minutes) {
        cal.push_str(&format!(
            "    <key>Hour</key><integer>{}</integer>\n",
            s.hour
        ));
    }
    cal.push_str(&format!(
        "    <key>Minute</key><integer>{}</integer>\n",
        s.minute
    ));
    match s.frequency {
        Frequency::Minutes | Frequency::Hourly | Frequency::Daily => {}
        Frequency::Weekly => cal.push_str(&format!(
            "    <key>Weekday</key><integer>{}</integer>\n",
            s.weekday
        )),
        Frequency::Monthly => cal.push_str(&format!(
            "    <key>Day</key><integer>{}</integer>\n",
            s.day_of_month
        )),
    }
    let trigger = if s.frequency == Frequency::Minutes {
        format!(
            "  <key>StartInterval</key><integer>{}</integer>",
            u32::from(s.interval_minutes) * 60
        )
    } else {
        format!("  <key>StartCalendarInterval</key>\n  <dict>\n{cal}  </dict>")
    };
    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>Label</key><string>{label}</string>
  <key>ProgramArguments</key>
  <array>
    <string>{exe}</string>
    <string>auto</string>
    <string>--scheduled</string>
    <string>--schedule</string>
    <string>{id}</string>
  </array>
{trigger}
  <key>ProcessType</key><string>Background</string>
  <key>Nice</key><integer>19</integer>
  <key>LowPriorityIO</key><true/>
  <key>StandardOutPath</key><string>{log}</string>
  <key>StandardErrorPath</key><string>{log}</string>
</dict>
</plist>
"#,
        label = xml_escape(&launchd_label(&s.id)),
        exe = xml_escape(&exe.to_string_lossy()),
        log = xml_escape(&log.to_string_lossy()),
        trigger = trigger,
        id = xml_escape(&s.id)
    )
}

/// systemd `OnCalendar=` expression.
pub fn systemd_on_calendar(s: &Schedule) -> String {
    let t = format!("{:02}:{:02}:00", s.hour, s.minute);
    match s.frequency {
        Frequency::Minutes => format!("*-*-* *:0/{}:00", s.interval_minutes),
        Frequency::Hourly => format!("*-*-* *:{:02}:00", s.minute),
        Frequency::Daily => format!("*-*-* {t}"),
        Frequency::Weekly => {
            const D: [&str; 7] = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"];
            format!("{} *-*-* {t}", D[usize::from(s.weekday.min(6))])
        }
        Frequency::Monthly => format!("*-*-{:02} {t}", s.day_of_month),
    }
}

/// `(service, timer)` unit file contents.
pub fn systemd_units(s: &Schedule, exe: &Path) -> (String, String) {
    let service = format!(
        "[Unit]\nDescription=CleanSys scheduled cleanup ({})\n\n[Service]\nType=oneshot\nExecStart=\"{}\" auto --scheduled --schedule {}\nNice=19\nIOSchedulingClass=idle\n",
        s.describe(),
        exe.display(),
        s.id
    );
    let when = if s.frequency == Frequency::Minutes {
        // Monotonic timer: no catch-up burst, no random delay. `OnActiveSec` (not
        // `OnBootSec`, long elapsed by now) makes the first run N minutes after enabling.
        format!(
            "OnActiveSec={n}min\nOnUnitActiveSec={n}min\n",
            n = s.interval_minutes
        )
    } else {
        format!(
            "OnCalendar={}\nPersistent=true\nRandomizedDelaySec=300\n",
            systemd_on_calendar(s)
        )
    };
    let timer = format!(
        "[Unit]\nDescription=CleanSys scheduled cleanup ({})\n\n[Timer]\n{when}\n[Install]\nWantedBy=timers.target\n",
        s.describe()
    );
    (service, timer)
}

/// crontab line (without the managed-block markers).
pub fn cron_line(s: &Schedule, exe: &Path, log: &Path) -> String {
    let (dom, dow) = match s.frequency {
        Frequency::Minutes | Frequency::Hourly | Frequency::Daily => {
            ("*".to_string(), "*".to_string())
        }
        Frequency::Weekly => ("*".to_string(), s.weekday.to_string()),
        Frequency::Monthly => (s.day_of_month.to_string(), "*".to_string()),
    };
    let hour = if matches!(s.frequency, Frequency::Hourly | Frequency::Minutes) {
        "*".to_string()
    } else {
        s.hour.to_string()
    };
    let minute = if s.frequency == Frequency::Minutes {
        format!("*/{}", s.interval_minutes)
    } else {
        s.minute.to_string()
    };
    format!(
        "{} {} {} * {}  '{}' auto --scheduled --schedule {} >> '{}' 2>&1",
        minute,
        hour,
        dom,
        dow,
        exe.display(),
        s.id,
        log.display()
    )
}

/// `schtasks /Create` argument list.
pub fn schtasks_args(s: &Schedule, exe: &Path) -> Vec<String> {
    const D: [&str; 7] = ["SUN", "MON", "TUE", "WED", "THU", "FRI", "SAT"];
    let mut a: Vec<String> = vec![
        "/Create".into(),
        "/TN".into(),
        task_name(&s.id),
        "/F".into(),
    ];
    match s.frequency {
        Frequency::Minutes => a.extend([
            "/SC".into(),
            "MINUTE".into(),
            "/MO".into(),
            s.interval_minutes.to_string(),
        ]),
        Frequency::Hourly => a.extend(["/SC".into(), "HOURLY".into()]),
        Frequency::Daily => a.extend(["/SC".into(), "DAILY".into()]),
        Frequency::Weekly => a.extend([
            "/SC".into(),
            "WEEKLY".into(),
            "/D".into(),
            D[usize::from(s.weekday.min(6))].into(),
        ]),
        Frequency::Monthly => a.extend([
            "/SC".into(),
            "MONTHLY".into(),
            "/D".into(),
            s.day_of_month.to_string(),
        ]),
    }
    a.extend([
        "/ST".into(),
        format!(
            "{:02}:{:02}",
            if matches!(s.frequency, Frequency::Hourly | Frequency::Minutes) {
                0
            } else {
                s.hour
            },
            if s.frequency == Frequency::Minutes {
                0
            } else {
                s.minute
            }
        ),
        "/TR".into(),
        format!("\"{}\" auto --scheduled --schedule {}", exe.display(), s.id),
    ]);
    a
}

/// Insert/replace schedule `id`'s managed block in an existing crontab text.
pub fn cron_with_block(existing: &str, id: &str, line: &str) -> String {
    let (begin, end) = cron_markers(id);
    let mut out = strip_cron_block(existing, id);
    if !out.is_empty() && !out.ends_with('\n') {
        out.push('\n');
    }
    out.push_str(&format!("{begin}\n{line}\n{end}\n"));
    out
}

/// Whether the crontab text holds schedule `id`'s managed block.
pub fn has_cron_block(existing: &str, id: &str) -> bool {
    existing.contains(&cron_markers(id).0)
}

/// Remove schedule `id`'s managed block (if any) from a crontab text.
pub fn strip_cron_block(existing: &str, id: &str) -> String {
    let (begin, end) = cron_markers(id);
    let mut out = String::new();
    let mut inside = false;
    for l in existing.lines() {
        if l.trim() == begin {
            inside = true;
            continue;
        }
        if l.trim() == end {
            inside = false;
            continue;
        }
        if !inside {
            out.push_str(l);
            out.push('\n');
        }
    }
    out
}

// ── platform operations ───────────────────────────────────────────────

fn run(cmd: &str, args: &[&str]) -> Result<std::process::Output> {
    Command::new(cmd)
        .args(args)
        .output()
        .with_context(|| format!("failed to run `{cmd}`"))
}

fn run_ok(cmd: &str, args: &[&str]) -> Result<()> {
    let out = run(cmd, args)?;
    if !out.status.success() {
        bail!(
            "`{cmd} {}` failed: {}",
            args.join(" "),
            String::from_utf8_lossy(&out.stderr).trim()
        );
    }
    Ok(())
}

#[cfg(unix)]
fn home() -> Result<PathBuf> {
    crate::cleaners::platform::home_dir().context("no home directory")
}

#[cfg(all(unix, not(target_os = "macos")))]
fn systemd_usable() -> bool {
    super::paths::find_program("systemctl").is_some()
        && Command::new("systemctl")
            .args(["--user", "show-environment"])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .is_ok_and(|s| s.success())
}

#[cfg(all(unix, not(target_os = "macos")))]
fn systemd_dir() -> Result<PathBuf> {
    Ok(home()?.join(".config/systemd/user"))
}

#[cfg(target_os = "macos")]
fn launchd_plist_path(id: &str) -> Result<PathBuf> {
    Ok(home()?
        .join("Library/LaunchAgents")
        .join(format!("{}.plist", launchd_label(id))))
}

#[cfg(all(unix, not(target_os = "macos")))]
fn read_crontab() -> String {
    run("crontab", &["-l"])
        .ok()
        .filter(|o| o.status.success())
        .map(|o| String::from_utf8_lossy(&o.stdout).into_owned())
        .unwrap_or_default()
}

#[cfg(all(unix, not(target_os = "macos")))]
fn write_crontab(text: &str) -> Result<()> {
    use std::io::Write;
    let mut child = Command::new("crontab")
        .arg("-")
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .context("failed to run `crontab`")?;
    child
        .stdin
        .take()
        .context("no stdin")?
        .write_all(text.as_bytes())?;
    let out = child.wait_with_output()?;
    if !out.status.success() {
        bail!(
            "crontab rejected the entry: {}",
            String::from_utf8_lossy(&out.stderr).trim()
        );
    }
    Ok(())
}

/// Save `schedule` (add or replace by id) and sync its OS job: installed when enabled,
/// removed when paused (`Ok(None)`).
///
/// All or nothing: a step that fails undoes the ones before it (a saga), so a failed
/// `systemctl enable` leaves neither a schedule marked enabled without a job, nor stray
/// unit files, nor the previous job removed.
pub fn upsert(schedule: &Schedule) -> Result<Option<InstalledJob>> {
    upsert_with(&OsJobs, schedule)
}

/// Where schedules and their OS jobs live: the real system, or a test double.
pub trait JobStore: Sync {
    /// The saved schedules.
    fn load(&self) -> Vec<Schedule>;
    /// Replace the saved schedules.
    fn save(&self, all: &[Schedule]) -> Result<()>;
    /// Install the OS job of `s` (replacing one with its id).
    fn install(&self, s: &Schedule) -> Result<InstalledJob>;
    /// Remove the OS job `id` and whatever of it is left (a missing one is fine).
    fn uninstall(&self, id: &str) -> Result<()>;
    /// Where a change's progress is written (flushed), so a crash can be resumed.
    fn saga_log(&self) -> std::sync::Arc<dyn crate::resilience::SagaLog>;
    /// Remember the change that is about to start (atomically).
    fn write_intent(&self, intent: &super::schedule_txn::Intent) -> Result<()>;
    /// The change that was begun and not finished, if any.
    fn read_intent(&self) -> Result<Option<super::schedule_txn::Intent>>;
    /// Forget it: the change is done or fully undone.
    fn clear_intent(&self) -> Result<()>;
}

/// The real system: `schedules.json` and systemd / cron / launchd / Task Scheduler.
struct OsJobs;

impl JobStore for OsJobs {
    fn load(&self) -> Vec<Schedule> {
        list()
    }
    fn save(&self, all: &[Schedule]) -> Result<()> {
        save_list(all)
    }
    fn install(&self, s: &Schedule) -> Result<InstalledJob> {
        install_os_job(s)
    }
    fn uninstall(&self, id: &str) -> Result<()> {
        remove_os_job(id)
    }
    fn saga_log(&self) -> std::sync::Arc<dyn crate::resilience::SagaLog> {
        static LOG: std::sync::OnceLock<std::sync::Arc<dyn crate::resilience::SagaLog>> =
            std::sync::OnceLock::new();
        std::sync::Arc::clone(LOG.get_or_init(|| {
            let path = crate::settings::settings_dir().map_or_else(
                |_| std::env::temp_dir().join("cleansys-schedule-saga.log"),
                |d| d.join("schedule-saga.log"),
            );
            if let Some(d) = path.parent() {
                let _ = std::fs::create_dir_all(d);
            }
            match crate::resilience::FileSagaLog::open(&path, true) {
                Ok(l) => std::sync::Arc::new(l),
                // No log file: still all-or-nothing within this run, just not resumable.
                Err(_) => std::sync::Arc::new(crate::resilience::MemoryLog::new()),
            }
        }))
    }
    fn write_intent(&self, intent: &super::schedule_txn::Intent) -> Result<()> {
        crate::utils::write_atomic(&intent_path()?, serde_json::to_string(intent)?.as_bytes())?;
        Ok(())
    }
    fn read_intent(&self) -> Result<Option<super::schedule_txn::Intent>> {
        match std::fs::read_to_string(intent_path()?) {
            Ok(t) => Ok(Some(
                serde_json::from_str(&t).context("the unfinished schedule change is unreadable")?,
            )),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(e.into()),
        }
    }
    fn clear_intent(&self) -> Result<()> {
        match std::fs::remove_file(intent_path()?) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e.into()),
            _ => Ok(()),
        }
    }
}

fn intent_path() -> Result<PathBuf> {
    Ok(crate::settings::settings_dir()?.join("schedule-intent.json"))
}

/// Finish a schedule change that a crash or power cut left half done (the list and the OS job
/// could disagree otherwise), and say so.
pub fn recover_and_report() {
    use super::schedule_txn::Recovered;
    match recover_interrupted() {
        Ok(None) => {}
        Ok(Some(Recovered::Completed(what))) => {
            eprintln!("CleanSys finished {what}, interrupted last time.");
        }
        Ok(Some(Recovered::Undone(what))) => {
            eprintln!("CleanSys undid {what}, interrupted last time.");
        }
        Err(e) => eprintln!("CleanSys could not finish an interrupted schedule change: {e:#}"),
    }
}

/// Finish a schedule change that a crash cut short (call at start-up). `Ok(None)`: nothing
/// was pending.
pub fn recover_interrupted() -> Result<Option<super::schedule_txn::Recovered>> {
    super::schedule_txn::recover_with(&OsJobs)
}

/// [`upsert`] against any [`JobStore`]. Steps, each undone if a later one fails:
/// 1. save the list (undo: save the old list);
/// 2. remove the schedule's current OS job (undo: install the old one again, when enabled);
/// 3. install the new job when enabled (a failed install first removes what it left).
///
/// Written ahead and resumable: see [`super::schedule_txn`].
pub fn upsert_with(store: &dyn JobStore, schedule: &Schedule) -> Result<Option<InstalledJob>> {
    schedule.validate()?;
    let done = super::schedule_txn::transact(
        store,
        super::schedule_txn::Op::Upsert {
            schedule: schedule.clone(),
        },
    )?;
    Ok(done.job)
}

/// Save `schedule` as enabled and install its OS job.
pub fn install(schedule: &Schedule) -> Result<InstalledJob> {
    let mut s = schedule.clone();
    s.enabled = true;
    upsert(&s)?.context("schedule is paused")
}

/// Pause (`false`) or resume (`true`) a schedule.
pub fn set_enabled(id: &str, enabled: bool) -> Result<Option<InstalledJob>> {
    let mut s = get(id).with_context(|| format!("no schedule with id '{id}'"))?;
    s.enabled = enabled;
    upsert(&s)
}

fn install_os_job(schedule: &Schedule) -> Result<InstalledJob> {
    let exe = exe_path()?;
    let log = log_path();
    if let Some(d) = log.parent() {
        std::fs::create_dir_all(d).ok();
    }
    // Remove any previous job (possibly of another backend) first.
    remove_os_job(&schedule.id).ok();

    #[cfg(target_os = "macos")]
    {
        let plist = launchd_plist_path(&schedule.id)?;
        std::fs::create_dir_all(plist.parent().context("no parent")?)?;
        std::fs::write(&plist, launchd_plist(schedule, &exe, &log))?;
        let uid = String::from_utf8_lossy(&run("id", &["-u"])?.stdout)
            .trim()
            .to_string();
        let target = format!("gui/{uid}");
        let p = plist.to_string_lossy();
        if run_ok("launchctl", &["bootstrap", &target, &p]).is_err() {
            run_ok("launchctl", &["load", "-w", &p])?;
        }
        return Ok(InstalledJob { backend: "launchd" });
    }

    #[cfg(all(unix, not(target_os = "macos")))]
    {
        let use_systemd = match schedule.backend {
            Backend::Systemd => true,
            Backend::Cron => false,
            Backend::Auto => systemd_usable(),
        };
        if use_systemd {
            let dir = systemd_dir()?;
            std::fs::create_dir_all(&dir)?;
            let (svc, timer) = systemd_units(schedule, &exe);
            let unit = unit_name(&schedule.id);
            std::fs::write(dir.join(format!("{unit}.service")), svc)?;
            std::fs::write(dir.join(format!("{unit}.timer")), timer)?;
            run_ok("systemctl", &["--user", "daemon-reload"])?;
            run_ok(
                "systemctl",
                &["--user", "enable", "--now", &format!("{unit}.timer")],
            )?;
            return Ok(InstalledJob {
                backend: "systemd timer",
            });
        }
        if super::paths::find_program("crontab").is_none() {
            bail!("neither a usable systemd user session nor `crontab` was found");
        }
        let text = cron_with_block(
            &read_crontab(),
            &schedule.id,
            &cron_line(schedule, &exe, &log),
        );
        write_crontab(&text)?;
        return Ok(InstalledJob { backend: "cron" });
    }

    #[cfg(windows)]
    {
        let args = schtasks_args(schedule, &exe);
        let refs: Vec<&str> = args.iter().map(String::as_str).collect();
        run_ok("schtasks", &refs)?;
        return Ok(InstalledJob {
            backend: "Task Scheduler",
        });
    }

    #[allow(unreachable_code)]
    {
        let _ = (exe, log);
        bail!("scheduling is not supported on this platform")
    }
}

fn remove_os_job(id: &str) -> Result<()> {
    #[cfg(target_os = "macos")]
    {
        let plist = launchd_plist_path(id)?;
        if plist.exists() {
            let uid = String::from_utf8_lossy(&run("id", &["-u"])?.stdout)
                .trim()
                .to_string();
            let label = format!("gui/{uid}/{}", launchd_label(id));
            if run_ok("launchctl", &["bootout", &label]).is_err() {
                run("launchctl", &["unload", "-w", &plist.to_string_lossy()]).ok();
            }
            std::fs::remove_file(plist)?;
        }
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        let dir = systemd_dir()?;
        let unit = unit_name(id);
        let timer = dir.join(format!("{unit}.timer"));
        let service = dir.join(format!("{unit}.service"));
        if timer.exists() {
            run(
                "systemctl",
                &["--user", "disable", "--now", &format!("{unit}.timer")],
            )
            .ok();
        }
        // Also a service file left alone by an install that failed half way.
        if timer.exists() || service.exists() {
            std::fs::remove_file(&timer).ok();
            std::fs::remove_file(&service).ok();
            run("systemctl", &["--user", "daemon-reload"]).ok();
        }
        if super::paths::find_program("crontab").is_some() {
            let cur = read_crontab();
            if has_cron_block(&cur, id) {
                write_crontab(&strip_cron_block(&cur, id))?;
            }
        }
    }
    #[cfg(windows)]
    {
        run("schtasks", &["/Delete", "/TN", &task_name(id), "/F"]).ok();
    }
    Ok(())
}

/// Remove schedule `id`: its OS job, its list entry and its last-run record.
///
/// All or nothing like [`upsert`]: when the list can't be saved, the job is put back.
pub fn remove(id: &str) -> Result<()> {
    remove_with(&OsJobs, id)?;
    if let Ok(p) = LastRun::path_for(id) {
        std::fs::remove_file(p).ok();
    }
    Ok(())
}

/// [`remove`] against any [`JobStore`]: remove the OS job (undo: install it again when it
/// was enabled), then save the list without the schedule.
pub fn remove_with(store: &dyn JobStore, id: &str) -> Result<()> {
    super::schedule_txn::transact(
        store,
        super::schedule_txn::Op::Remove { id: id.to_string() },
    )?;
    Ok(())
}

/// What a schedule is doing right now, for lists and status lines.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum State {
    /// Enabled and its OS job exists (via the given backend).
    Active(&'static str),
    /// Paused on purpose.
    Paused,
    /// Enabled, but no OS job found — saved but not installed (or removed by hand).
    Missing,
}

impl State {
    pub fn label(self) -> String {
        match self {
            Self::Active(b) => format!("active ({b})"),
            Self::Paused => "paused".into(),
            Self::Missing => "NOT installed".into(),
        }
    }
}

/// [`State`] of `s`, asking the OS whether its job exists.
pub fn state(s: &Schedule) -> State {
    if !s.enabled {
        return State::Paused;
    }
    installed(&s.id).map_or(State::Missing, |j| State::Active(j.backend))
}

/// One line of a schedule overview: the schedule, what it is doing, its last run.
#[derive(Debug, Clone)]
pub struct Row {
    pub schedule: Schedule,
    pub state: State,
    pub last_run: Option<LastRun>,
}

/// Every saved schedule with its live state and last run (what each front-end lists).
pub fn rows() -> Vec<Row> {
    list()
        .into_iter()
        .map(|s| Row {
            state: state(&s),
            last_run: LastRun::load_for(&s.id),
            schedule: s,
        })
        .collect()
}

/// Whether the OS job of schedule `id` is currently installed.
pub fn installed(id: &str) -> Option<InstalledJob> {
    #[cfg(target_os = "macos")]
    {
        return launchd_plist_path(id)
            .ok()
            .filter(|p| p.exists())
            .map(|_| InstalledJob { backend: "launchd" });
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        if systemd_dir()
            .ok()?
            .join(format!("{}.timer", unit_name(id)))
            .exists()
        {
            return Some(InstalledJob {
                backend: "systemd timer",
            });
        }
        if has_cron_block(&read_crontab(), id) {
            return Some(InstalledJob { backend: "cron" });
        }
        return None;
    }
    #[cfg(windows)]
    {
        return run("schtasks", &["/Query", "/TN", &task_name(id)])
            .ok()
            .filter(|o| o.status.success())
            .map(|_| InstalledJob {
                backend: "Task Scheduler",
            });
    }
    #[allow(unreachable_code)]
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sched(f: Frequency) -> Schedule {
        Schedule {
            frequency: f,
            hour: 4,
            minute: 5,
            weekday: 1,
            day_of_month: 15,
            ..Schedule::default()
        }
    }

    /// An in-memory [`JobStore`] that fails where told and records what it did.
    #[derive(Default)]
    struct FakeStore {
        list: std::sync::Mutex<Vec<Schedule>>,
        /// Installed jobs: id -> the schedule installed.
        jobs: std::sync::Mutex<std::collections::HashMap<String, Schedule>>,
        /// Installs leave this "unit file" behind even when they fail.
        leftovers: std::sync::Mutex<Vec<String>>,
        fail_save_nth: Option<usize>,
        fail_install_of: Option<u8>,
        fail_uninstall: bool,
        saves: std::sync::atomic::AtomicUsize,
        /// What survives a crash: the saga log and the written intent.
        log: std::sync::Arc<crate::resilience::MemoryLog>,
        intent: std::sync::Mutex<Option<super::super::schedule_txn::Intent>>,
        /// The process "dies" (panics) in the n-th `install` / `uninstall` from now (0 = never).
        die_in_install_after: std::sync::atomic::AtomicI64,
        die_in_uninstall_after: std::sync::atomic::AtomicI64,
    }

    impl JobStore for FakeStore {
        fn load(&self) -> Vec<Schedule> {
            self.list.lock().unwrap().clone()
        }
        fn save(&self, all: &[Schedule]) -> Result<()> {
            let n = self.saves.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            if self.fail_save_nth == Some(n) {
                bail!("disk full");
            }
            *self.list.lock().unwrap() = all.to_vec();
            Ok(())
        }
        fn saga_log(&self) -> std::sync::Arc<dyn crate::resilience::SagaLog> {
            self.log.clone()
        }
        fn write_intent(&self, i: &super::super::schedule_txn::Intent) -> Result<()> {
            *self.intent.lock().unwrap() = Some(i.clone());
            Ok(())
        }
        fn read_intent(&self) -> Result<Option<super::super::schedule_txn::Intent>> {
            Ok(self.intent.lock().unwrap().clone())
        }
        fn clear_intent(&self) -> Result<()> {
            *self.intent.lock().unwrap() = None;
            Ok(())
        }
        fn install(&self, s: &Schedule) -> Result<InstalledJob> {
            let o = std::sync::atomic::Ordering::SeqCst;
            if self.die_in_install_after.load(o) > 0
                && self.die_in_install_after.fetch_sub(1, o) == 1
            {
                panic!("test: the process dies while installing");
            }
            self.leftovers.lock().unwrap().push(s.id.clone());
            if self.fail_install_of == Some(s.hour) {
                bail!("systemctl enable failed");
            }
            self.jobs.lock().unwrap().insert(s.id.clone(), s.clone());
            Ok(InstalledJob { backend: "fake" })
        }
        fn uninstall(&self, id: &str) -> Result<()> {
            // 0 = never; n = dies in the n-th call from now.
            let o = std::sync::atomic::Ordering::SeqCst;
            if self.die_in_uninstall_after.load(o) > 0
                && self.die_in_uninstall_after.fetch_sub(1, o) == 1
            {
                panic!("test: the process dies while uninstalling");
            }
            if self.fail_uninstall {
                bail!("permission denied");
            }
            self.jobs.lock().unwrap().remove(id);
            self.leftovers.lock().unwrap().retain(|x| x != id);
            Ok(())
        }
    }

    fn enabled(hour: u8) -> Schedule {
        Schedule {
            id: "default".into(),
            enabled: true,
            hour,
            ..sched(Frequency::Daily)
        }
    }

    /// A store with schedule `default` at 4:05 saved and installed.
    fn installed() -> FakeStore {
        let st = FakeStore::default();
        upsert_with(&st, &enabled(4)).unwrap();
        st.saves.store(0, std::sync::atomic::Ordering::SeqCst);
        st
    }

    #[test]
    fn upsert_saves_and_installs_and_pausing_removes_the_job() {
        let st = installed();
        assert_eq!(st.jobs.lock().unwrap()["default"].hour, 4);
        let job = upsert_with(&st, &enabled(6)).unwrap();
        assert_eq!(job.map(|j| j.backend), Some("fake"));
        assert_eq!(st.jobs.lock().unwrap()["default"].hour, 6, "replaced");
        let paused = Schedule {
            enabled: false,
            ..enabled(6)
        };
        assert!(upsert_with(&st, &paused).unwrap().is_none());
        assert!(st.jobs.lock().unwrap().is_empty());
        assert!(!st.list.lock().unwrap()[0].enabled);
    }

    #[test]
    fn a_failed_install_restores_the_old_list_and_the_old_job_and_leaves_no_files() {
        let st = FakeStore {
            fail_install_of: Some(9),
            ..installed()
        };
        let e = upsert_with(&st, &enabled(9)).unwrap_err().to_string();
        assert!(
            e.contains("install the job") && e.contains("nothing was changed"),
            "{e}"
        );
        assert_eq!(st.list.lock().unwrap()[0].hour, 4, "the old list is back");
        assert_eq!(
            st.jobs.lock().unwrap().get("default").map(|s| s.hour),
            Some(4),
            "the old job runs again"
        );
        assert_eq!(
            *st.leftovers.lock().unwrap(),
            ["default"],
            "only the old job's files"
        );
    }

    #[test]
    fn a_failed_install_of_a_new_schedule_leaves_nothing_behind() {
        let st = FakeStore {
            fail_install_of: Some(9),
            ..FakeStore::default()
        };
        assert!(upsert_with(&st, &enabled(9)).is_err());
        assert!(st.list.lock().unwrap().is_empty(), "not saved");
        assert!(st.jobs.lock().unwrap().is_empty());
        assert!(
            st.leftovers.lock().unwrap().is_empty(),
            "no stray unit files"
        );
    }

    #[test]
    fn a_failed_save_touches_no_job() {
        let st = FakeStore {
            fail_save_nth: Some(0),
            ..installed()
        };
        assert!(upsert_with(&st, &enabled(9)).is_err());
        assert_eq!(
            st.jobs.lock().unwrap()["default"].hour,
            4,
            "the old job is untouched"
        );
        assert_eq!(st.list.lock().unwrap()[0].hour, 4);
    }

    #[test]
    fn an_undo_that_fails_is_reported_not_hidden() {
        // The install fails, and so does restoring the old list.
        let st = FakeStore {
            fail_install_of: Some(9),
            fail_save_nth: Some(1),
            ..installed()
        };
        let e = upsert_with(&st, &enabled(9)).unwrap_err().to_string();
        assert!(
            e.contains("could not undo") && e.contains("save the schedule"),
            "{e}"
        );
    }

    #[test]
    fn remove_takes_the_job_and_the_entry_and_puts_the_job_back_when_saving_fails() {
        let st = installed();
        remove_with(&st, "default").unwrap();
        assert!(st.jobs.lock().unwrap().is_empty() && st.list.lock().unwrap().is_empty());

        let st = FakeStore {
            fail_save_nth: Some(0),
            ..installed()
        };
        let e = remove_with(&st, "default").unwrap_err().to_string();
        assert!(e.contains("nothing was changed"), "{e}");
        assert_eq!(
            st.jobs.lock().unwrap()["default"].hour,
            4,
            "the job runs again"
        );
        assert_eq!(st.list.lock().unwrap().len(), 1);
        // An unknown id is fine.
        remove_with(&FakeStore::default(), "nope").unwrap();
    }

    /// Run `f` as a process that may die: a panic stands for the crash.
    fn crashes(f: impl FnOnce()) -> bool {
        std::panic::catch_unwind(std::panic::AssertUnwindSafe(f)).is_err()
    }

    #[test]
    fn a_change_cut_short_while_installing_is_finished_at_the_next_start() {
        let st = installed();
        st.die_in_install_after
            .store(1, std::sync::atomic::Ordering::SeqCst);
        assert!(crashes(|| {
            let _ = upsert_with(&st, &enabled(7));
        }));
        // The crash left the list saved, the old job gone, the new one not installed: the
        // very state the saga exists to prevent, and the intent says what was begun.
        assert!(st.intent.lock().unwrap().is_some());
        assert!(st.jobs.lock().unwrap().is_empty());
        let got = super::super::schedule_txn::recover_with(&st).unwrap();
        assert!(
            matches!(
                got,
                Some(super::super::schedule_txn::Recovered::Completed(_))
            ),
            "{got:?}"
        );
        assert_eq!(
            st.jobs.lock().unwrap()["default"].hour,
            7,
            "the new job runs"
        );
        assert_eq!(st.list.lock().unwrap()[0].hour, 7);
        assert!(
            st.intent.lock().unwrap().is_none(),
            "nothing left to resume"
        );
        // Idempotent: a second start finds nothing to do.
        assert_eq!(super::super::schedule_txn::recover_with(&st).unwrap(), None);
    }

    #[test]
    fn steps_already_done_are_not_repeated_by_the_resume() {
        let st = installed();
        st.die_in_install_after
            .store(1, std::sync::atomic::Ordering::SeqCst);
        let saves_before = st.saves.load(std::sync::atomic::Ordering::SeqCst);
        assert!(crashes(|| {
            let _ = upsert_with(&st, &enabled(7));
        }));
        let saves_at_crash = st.saves.load(std::sync::atomic::Ordering::SeqCst);
        assert_eq!(saves_at_crash, saves_before + 1);
        super::super::schedule_txn::recover_with(&st).unwrap();
        assert_eq!(
            st.saves.load(std::sync::atomic::Ordering::SeqCst),
            saves_at_crash,
            "the list was saved before the crash: it is not saved again"
        );
    }

    #[test]
    fn a_crash_while_undoing_resumes_the_undoing_not_the_doing() {
        // The install fails (so the saga starts undoing) and the process dies in the first
        // undo step: the next start must finish undoing, never retry the failed install.
        let st = FakeStore {
            fail_install_of: Some(9),
            ..installed()
        };
        // Installs: 1 = the new job (fails), 2 = the undo that installs the old job again.
        // The process dies in the second, after the failure was recorded.
        st.die_in_install_after
            .store(2, std::sync::atomic::Ordering::SeqCst);
        assert!(crashes(|| {
            let _ = upsert_with(&st, &enabled(9));
        }));
        assert!(st.intent.lock().unwrap().is_some());
        let got = super::super::schedule_txn::recover_with(&st).unwrap();
        assert!(
            matches!(got, Some(super::super::schedule_txn::Recovered::Undone(_))),
            "{got:?}"
        );
        assert_eq!(st.list.lock().unwrap()[0].hour, 4, "the old list is back");
        assert_eq!(
            st.jobs.lock().unwrap()["default"].hour,
            4,
            "the old job runs again"
        );
        assert_eq!(
            *st.leftovers.lock().unwrap(),
            ["default"],
            "no stray unit files"
        );
        assert!(st.intent.lock().unwrap().is_none());
    }

    #[test]
    fn an_undo_reinstalls_only_what_was_installed_before() {
        // `default` was paused (no job) and `other` runs: a failed change to `default` must
        // not start a job for it, and must not touch `other`'s.
        let st = FakeStore::default();
        upsert_with(
            &st,
            &Schedule {
                id: "other".into(),
                ..enabled(5)
            },
        )
        .unwrap();
        upsert_with(
            &st,
            &Schedule {
                enabled: false,
                ..enabled(4)
            },
        )
        .unwrap();
        let st = FakeStore {
            fail_install_of: Some(9),
            ..st
        };
        let e = upsert_with(&st, &enabled(9)).unwrap_err().to_string();
        assert!(
            e.contains("systemctl enable failed"),
            "the reason is told: {e}"
        );
        let jobs = st.jobs.lock().unwrap();
        assert!(
            !jobs.contains_key("default"),
            "a paused schedule stays without a job"
        );
        assert_eq!(
            jobs["other"].hour, 5,
            "another schedule's job is left alone"
        );
        assert!(
            !st.list
                .lock()
                .unwrap()
                .iter()
                .find(|s| s.id == "default")
                .unwrap()
                .enabled
        );
    }

    #[test]
    fn a_new_change_first_finishes_the_one_a_crash_cut_short() {
        let st = installed();
        st.die_in_install_after
            .store(1, std::sync::atomic::Ordering::SeqCst);
        assert!(crashes(|| {
            let _ = upsert_with(&st, &enabled(7));
        }));
        // The user changes it again before anything else ran: 7 is completed, then 8 applied.
        upsert_with(&st, &enabled(8)).unwrap();
        assert_eq!(st.jobs.lock().unwrap()["default"].hour, 8);
        assert_eq!(st.list.lock().unwrap()[0].hour, 8);
    }

    #[test]
    fn a_crash_during_a_removal_is_finished_too() {
        let st = installed();
        // Dies in the first uninstall (the job is still there, the list unchanged).
        st.die_in_uninstall_after
            .store(1, std::sync::atomic::Ordering::SeqCst);
        assert!(crashes(|| {
            let _ = remove_with(&st, "default");
        }));
        super::super::schedule_txn::recover_with(&st).unwrap();
        assert!(st.jobs.lock().unwrap().is_empty());
        assert!(st.list.lock().unwrap().is_empty());
    }

    #[test]
    fn an_invalid_schedule_changes_nothing() {
        let st = installed();
        let bad = Schedule {
            hour: 99,
            ..enabled(4)
        };
        assert!(upsert_with(&st, &bad).is_err());
        assert_eq!(st.saves.load(std::sync::atomic::Ordering::SeqCst), 0);
    }

    #[test]
    fn parses_times_and_weekdays() {
        assert_eq!(parse_time("3:30").unwrap(), (3, 30));
        assert_eq!(parse_time("23:59").unwrap(), (23, 59));
        assert!(parse_time("24:00").is_err());
        assert!(parse_time("noon").is_err());
        assert_eq!(parse_weekday("sun").unwrap(), 0);
        assert_eq!(parse_weekday("Friday").unwrap(), 5);
        assert_eq!(parse_weekday("6").unwrap(), 6);
        assert!(parse_weekday("x").is_err());
    }

    #[test]
    fn validation() {
        assert!(Schedule::default().validate().is_ok());
        let mut s = Schedule {
            day_of_month: 31,
            ..Schedule::default()
        };
        assert!(s.validate().is_err());
        s = Schedule {
            scope: Scope::Selected,
            ..Schedule::default()
        };
        assert!(s.validate().is_err());
    }

    #[test]
    fn hourly_generators() {
        let h = sched(Frequency::Hourly);
        assert_eq!(h.describe(), "Hourly at :05");
        assert_eq!(systemd_on_calendar(&h), "*-*-* *:05:00");
        let exe = Path::new("/bin/cleansys");
        assert!(cron_line(&h, exe, Path::new("/l")).starts_with("5 * * * *"));
        assert!(!launchd_plist(&h, exe, Path::new("/l")).contains("<key>Hour</key>"));
        let a = schtasks_args(&h, exe);
        assert!(a.contains(&"HOURLY".to_string()) && a.contains(&"00:05".to_string()));
    }

    #[test]
    fn minutes_generators() {
        let mut m = sched(Frequency::Minutes);
        m.interval_minutes = 10;
        assert_eq!(m.describe(), "Every 10 minutes");
        let exe = Path::new("/bin/cleansys");
        assert!(cron_line(&m, exe, Path::new("/l")).starts_with("*/10 * * * *"));
        let l = launchd_plist(&m, exe, Path::new("/l"));
        assert!(l.contains("<key>StartInterval</key><integer>600</integer>"));
        assert!(!l.contains("StartCalendarInterval"));
        let (_, t) = systemd_units(&m, exe);
        assert!(t.contains("OnUnitActiveSec=10min") && !t.contains("OnCalendar"));
        assert!(t.contains("OnActiveSec=10min") && !t.contains("OnBootSec"));
        let a = schtasks_args(&m, exe);
        assert!(a.contains(&"MINUTE".to_string()) && a.contains(&"10".to_string()));
        m.interval_minutes = 1;
        assert_eq!(m.describe(), "Every minute");
        m.interval_minutes = 0;
        assert!(m.validate().is_err());
        m.interval_minutes = 60;
        assert!(m.validate().is_err());
    }

    #[test]
    fn option_lists_include_the_current_value() {
        assert_eq!(interval_options(10), vec![1, 2, 5, 10, 15, 20, 30, 45]);
        assert!(interval_options(7).contains(&7));
        assert!(!interval_options(0).contains(&0));
        assert_eq!(minute_options(5).len(), 12);
        assert!(minute_options(7).contains(&7));
        assert!(!minute_options(99).contains(&99));
    }

    #[test]
    fn describes() {
        assert_eq!(sched(Frequency::Daily).describe(), "Daily at 04:05");
        assert_eq!(
            sched(Frequency::Weekly).describe(),
            "Weekly on Monday at 04:05"
        );
        assert_eq!(
            sched(Frequency::Monthly).describe(),
            "Monthly on day 15 at 04:05"
        );
    }

    #[test]
    fn cron_lines() {
        let exe = Path::new("/usr/bin/cleansys");
        let log = Path::new("/tmp/l.log");
        assert!(cron_line(&sched(Frequency::Daily), exe, log).starts_with("5 4 * * *  "));
        assert!(cron_line(&sched(Frequency::Weekly), exe, log).starts_with("5 4 * * 1  "));
        assert!(cron_line(&sched(Frequency::Monthly), exe, log).starts_with("5 4 15 * *  "));
        assert!(cron_line(&sched(Frequency::Daily), exe, log).contains("auto --scheduled"));
    }

    #[test]
    fn cron_block_is_idempotent_and_preserves_other_lines() {
        let base = "0 1 * * * backup.sh\n";
        let once = cron_with_block(base, DEFAULT_ID, "line1");
        let twice = cron_with_block(&once, DEFAULT_ID, "line2");
        assert!(twice.contains("backup.sh"));
        assert!(twice.contains("line2") && !twice.contains("line1"));
        assert_eq!(twice.matches(CRON_BEGIN).count(), 1);
        assert_eq!(strip_cron_block(&twice, DEFAULT_ID), base);
    }

    #[test]
    fn cron_blocks_of_different_schedules_do_not_touch_each_other() {
        let a = cron_with_block("", DEFAULT_ID, "lineA");
        let ab = cron_with_block(&a, "2", "lineB");
        assert!(has_cron_block(&ab, DEFAULT_ID) && has_cron_block(&ab, "2"));
        assert!(!has_cron_block(&ab, "3"));
        let only_a = strip_cron_block(&ab, "2");
        assert!(only_a.contains("lineA") && !only_a.contains("lineB"));
        let only_b = strip_cron_block(&ab, DEFAULT_ID);
        assert!(only_b.contains("lineB") && !only_b.contains("lineA"));
        // Replacing B keeps A.
        let b2 = cron_with_block(&ab, "2", "lineB2");
        assert!(b2.contains("lineA") && b2.contains("lineB2") && !b2.contains("lineB\n"));
    }

    #[test]
    fn os_names_are_per_schedule_and_default_keeps_the_legacy_ones() {
        assert_eq!(unit_name(DEFAULT_ID), "cleansys");
        assert_eq!(unit_name("2"), "cleansys-2");
        assert_eq!(task_name(DEFAULT_ID), TASK_NAME);
        assert_eq!(task_name("2"), "CleanSys-2");
        assert_eq!(launchd_label(DEFAULT_ID), LAUNCHD_LABEL);
        assert_eq!(launchd_label("2"), format!("{LAUNCHD_LABEL}.2"));
        let mut s = sched(Frequency::Daily);
        s.id = "2".into();
        let exe = Path::new("/bin/cleansys");
        assert!(cron_line(&s, exe, Path::new("/l")).contains("--schedule 2"));
        assert!(launchd_plist(&s, exe, Path::new("/l")).contains(&format!("{LAUNCHD_LABEL}.2")));
        assert!(schtasks_args(&s, exe).contains(&"CleanSys-2".to_string()));
        assert!(systemd_units(&s, exe).0.contains("--schedule 2"));
    }

    #[test]
    fn ids_are_validated_and_allocated() {
        for bad in ["", "a b", "x;rm", "../x", &"a".repeat(33)] {
            let s = Schedule {
                id: bad.into(),
                ..Schedule::default()
            };
            assert!(s.validate().is_err(), "{bad:?}");
        }
        assert!(
            Schedule {
                id: "night-2_b".into(),
                ..Schedule::default()
            }
            .validate()
            .is_ok()
        );
        assert_eq!(next_id(&[]), DEFAULT_ID);
        let d = Schedule::default();
        assert_eq!(next_id(std::slice::from_ref(&d)), "2");
        let two = Schedule {
            id: "2".into(),
            ..Schedule::default()
        };
        let four = Schedule {
            id: "4".into(),
            ..Schedule::default()
        };
        assert_eq!(next_id(&[d.clone(), four.clone()]), "2");
        assert_eq!(next_id(&[d, two, four]), "3");
    }

    #[test]
    fn list_round_trips_replaces_by_id_and_keeps_paused() {
        let t = tempfile::tempdir().unwrap();
        assert!(read_list(t.path()).is_empty());
        let mut all = Vec::new();
        let a = Schedule::default();
        let b = Schedule {
            id: "2".into(),
            enabled: false,
            frequency: Frequency::Hourly,
            ..Schedule::default()
        };
        upsert_in(&mut all, &a);
        upsert_in(&mut all, &b);
        write_list(t.path(), &all).unwrap();
        let back = read_list(t.path());
        assert_eq!(back, all);
        assert!(!back[1].enabled);
        // Same id replaces, does not duplicate.
        let mut b2 = b.clone();
        b2.enabled = true;
        upsert_in(&mut all, &b2);
        assert_eq!(all.len(), 2);
        assert!(all[1].enabled);
    }

    #[test]
    fn legacy_single_schedule_file_migrates_to_default() {
        let t = tempfile::tempdir().unwrap();
        let legacy = Schedule {
            frequency: Frequency::Daily,
            ..Schedule::default()
        };
        // Older files have no id/enabled fields.
        let mut v = serde_json::to_value(&legacy).unwrap();
        v.as_object_mut().unwrap().remove("id");
        v.as_object_mut().unwrap().remove("enabled");
        std::fs::write(t.path().join("schedule.json"), v.to_string()).unwrap();
        let got = read_list(t.path());
        assert_eq!(got.len(), 1);
        assert_eq!(got[0].id, DEFAULT_ID);
        assert!(got[0].enabled);
        assert_eq!(got[0].frequency, Frequency::Daily);
        // Saving replaces the legacy file.
        write_list(t.path(), &got).unwrap();
        assert!(!t.path().join("schedule.json").exists());
        assert_eq!(read_list(t.path()), got);
    }

    #[test]
    fn last_run_files_are_per_schedule() {
        let d = LastRun::path_for(DEFAULT_ID).unwrap();
        let n = LastRun::path_for("2").unwrap();
        assert_eq!(d.file_name().unwrap(), "last_run.json");
        assert_eq!(n.file_name().unwrap(), "last_run_2.json");
    }

    #[test]
    fn systemd_calendar() {
        assert_eq!(
            systemd_on_calendar(&sched(Frequency::Daily)),
            "*-*-* 04:05:00"
        );
        assert_eq!(
            systemd_on_calendar(&sched(Frequency::Weekly)),
            "Mon *-*-* 04:05:00"
        );
        assert_eq!(
            systemd_on_calendar(&sched(Frequency::Monthly)),
            "*-*-15 04:05:00"
        );
        let (svc, timer) = systemd_units(&sched(Frequency::Daily), Path::new("/x/cleansys"));
        assert!(svc.contains("ExecStart=\"/x/cleansys\" auto --scheduled"));
        assert!(timer.contains("Persistent=true"));
    }

    #[test]
    fn launchd_plist_has_calendar_keys() {
        let p = launchd_plist(
            &sched(Frequency::Weekly),
            Path::new("/a&b/cleansys"),
            Path::new("/l"),
        );
        assert!(p.contains("<key>Weekday</key><integer>1</integer>"));
        assert!(p.contains("<key>Hour</key><integer>4</integer>"));
        assert!(p.contains("/a&amp;b/cleansys"));
        assert!(
            !launchd_plist(&sched(Frequency::Daily), Path::new("/c"), Path::new("/l"))
                .contains("Weekday")
        );
        assert!(
            launchd_plist(&sched(Frequency::Monthly), Path::new("/c"), Path::new("/l"))
                .contains("<key>Day</key><integer>15</integer>")
        );
    }

    #[test]
    fn schtasks_arguments() {
        let a = schtasks_args(&sched(Frequency::Weekly), Path::new("C:\\cs\\cleansys.exe"));
        assert!(a.windows(2).any(|w| w == ["/SC", "WEEKLY"]));
        assert!(a.windows(2).any(|w| w == ["/D", "MON"]));
        assert!(a.windows(2).any(|w| w == ["/ST", "04:05"]));
        assert!(a.last().unwrap().contains("auto --scheduled"));
    }

    #[test]
    fn last_run_ago() {
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_secs();
        assert_eq!(
            LastRun {
                at: now,
                ..Default::default()
            }
            .ago(),
            "just now"
        );
        assert!(
            LastRun {
                at: now - 7200,
                ..Default::default()
            }
            .ago()
            .contains('h')
        );
    }
}
