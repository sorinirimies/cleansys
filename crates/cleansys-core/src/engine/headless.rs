//! Non-interactive runs: `cleansys scan`, `clean`, `auto` and scheduled jobs.
//!
//! Everything works on the same [`CleanerCategory`] list the TUI and GUI show
//! (so ids, risk levels and the user-land / root split are identical).

use anyhow::{Result, bail};
use serde::Serialize;
use std::sync::Mutex;

use super::running::AppRunning;
use super::schedule::{LastRun, Schedule, Scope};
use crate::Risk;
use crate::cleaners::cleaned_item::{CleanerFn, CleaningResult, RunOptions};
use crate::model::{CleanerCategory, ROOT_SUFFIX, load_categories};
use crate::utils::{check_root, confirm, format_size, print_error, print_success, print_warning};

/// Which cleaners a headless run targets.
#[derive(Debug, Default, Clone)]
pub struct Selection {
    /// Exact cleaner ids. Explicit ids may include `caution` cleaners.
    pub ids: Vec<String>,
    /// Categories (case-insensitive). Also `user` (all user-land categories)
    /// and `system`/`root` (all categories that need root).
    pub categories: Vec<String>,
    /// Allow `caution`-risk cleaners picked via category / `all`.
    pub include_caution: bool,
    /// Every cleaner (subject to `include_caution`).
    pub all: bool,
    /// The recommended preset: `safe`, user-land cleaners only.
    pub recommended: bool,
    /// With `recommended`: also `moderate` ones.
    pub include_moderate: bool,
    /// The cleaners ticked in the GUI/TUI/web last time (saved settings).
    pub saved: bool,
    /// Paths (and everything under them) that must never be removed or counted.
    pub exclude: Vec<std::path::PathBuf>,
}

/// One runnable cleaner.
#[derive(Clone)]
pub struct Job {
    pub id: String,
    pub name: String,
    pub category: String,
    pub risk: Risk,
    pub requires_root: bool,
    pub function: CleanerFn,
}

impl std::fmt::Debug for Job {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Job")
            .field("id", &self.id)
            .field("risk", &self.risk)
            .field("requires_root", &self.requires_root)
            .finish_non_exhaustive()
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct ItemOut {
    pub path: String,
    pub bytes: u64,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(tag = "status", content = "detail", rename_all = "snake_case")]
pub enum OutcomeStatus {
    Ok,
    /// Not run (needs root, app is open, ...).
    Skipped(String),
    Failed(String),
}

#[derive(Debug, Clone, Serialize)]
pub struct Outcome {
    pub id: String,
    pub name: String,
    pub category: String,
    pub risk: Risk,
    pub requires_root: bool,
    pub bytes: u64,
    pub items: Vec<ItemOut>,
    #[serde(flatten)]
    pub status: OutcomeStatus,
}

/// The system/root side of the UI: the built-in "System Cleaners" category
/// and every engine category that needs root.
fn category_is_root(c: &CleanerCategory) -> bool {
    crate::model::is_system_category(&c.name)
}

/// Name of the flat UI area a category belongs to.
fn area_of(c: &CleanerCategory) -> &'static str {
    if category_is_root(c) {
        crate::model::SYSTEM_AREA
    } else {
        crate::model::USER_AREA
    }
}

fn category_matches(c: &CleanerCategory, wanted: &str) -> bool {
    let w = wanted.trim().to_lowercase();
    let name = c.name.to_lowercase();
    match w.as_str() {
        "user" | "user-land" | "userland" => !category_is_root(c),
        "system" | "root" => category_is_root(c),
        _ => name == w || name.trim_end_matches(&ROOT_SUFFIX.to_lowercase()) == w,
    }
}

/// Resolve a [`Selection`] against `categories` (consumed).
pub fn select(categories: Vec<CleanerCategory>, sel: &Selection) -> Result<Vec<Job>> {
    let settings = if sel.saved {
        crate::load_settings().unwrap_or_default()
    } else {
        crate::Settings::default()
    };
    select_with(categories, sel, &settings)
}

/// [`select`] with explicit saved `settings` (for `sel.saved`).
fn select_with(
    categories: Vec<CleanerCategory>,
    sel: &Selection,
    saved_settings: &crate::Settings,
) -> Result<Vec<Job>> {
    for id in &sel.ids {
        if !categories
            .iter()
            .flat_map(|c| &c.items)
            .any(|i| &i.id == id)
        {
            bail!("unknown cleaner id '{id}' (see `cleansys list`)");
        }
    }
    for w in &sel.categories {
        if !categories.iter().any(|c| category_matches(c, w)) {
            bail!("unknown category '{w}' (see `cleansys list`)");
        }
    }
    let mut jobs = Vec::new();
    for cat in categories {
        let area = area_of(&cat);
        let cat_hit = sel.categories.iter().any(|w| category_matches(&cat, w));
        for item in cat.items {
            let explicit = sel.ids.contains(&item.id)
                // The UIs save under their flat area names, older versions under the groups.
                || (sel.saved
                    && (saved_settings.is_selected(&cat.name, &item.name)
                        || saved_settings.is_selected(area, &item.name)));
            let by_cat = cat_hit && (sel.include_caution || item.risk != Risk::Caution);
            let by_all = sel.all && (sel.include_caution || item.risk != Risk::Caution);
            let by_recommended = sel.recommended
                && !item.requires_root
                && (item.risk == Risk::Safe
                    || (sel.include_moderate && item.risk == Risk::Moderate));
            if explicit || by_cat || by_all || by_recommended {
                jobs.push(Job {
                    id: item.id,
                    name: item.name,
                    category: cat.name.clone(),
                    risk: item.risk,
                    requires_root: item.requires_root,
                    function: item.function,
                });
            }
        }
    }
    Ok(jobs)
}

/// An empty, successful outcome for `job` (filled in by whoever ran it).
fn run_one_skeleton(job: &Job) -> Outcome {
    Outcome {
        id: job.id.clone(),
        name: job.name.clone(),
        category: job.category.clone(),
        risk: job.risk,
        requires_root: job.requires_root,
        bytes: 0,
        items: Vec::new(),
        status: OutcomeStatus::Ok,
    }
}

fn run_one(job: &Job, opts: RunOptions) -> Outcome {
    let mut out = run_one_skeleton(job);
    // A cached sudo password (GUI/TUI/web prompt) lets root cleaners run via `sudo -S`.
    if job.requires_root
        && !opts.dry_run
        && !check_root()
        && crate::auth::cached_sudo_password().is_none()
    {
        out.status = OutcomeStatus::Skipped("needs root (re-run with sudo)".into());
        return out;
    }
    let t0 = std::time::Instant::now();
    let r = (job.function)(opts);
    if std::env::var_os("CLEANSYS_SCAN_TIMING").is_some() {
        eprintln!("scan {:>8.0?} {}", t0.elapsed(), job.id);
    }
    match r {
        Ok(res) => {
            out.bytes = res.total_bytes;
            out.items = res
                .items
                .iter()
                .map(|i| ItemOut {
                    path: i.path_str(),
                    bytes: i.size,
                })
                .collect();
        }
        Err(e) => match e.downcast_ref::<AppRunning>() {
            Some(a) => out.status = OutcomeStatus::Skipped(a.to_string()),
            None => out.status = OutcomeStatus::Failed(format!("{e:#}")),
        },
    }
    out
}

/// Run jobs. Previews run on a small thread pool (they only read the
/// filesystem); real runs are sequential so prompts and output stay ordered.
pub fn execute(jobs: &[Job], opts: RunOptions) -> Vec<Outcome> {
    if !opts.dry_run || jobs.len() < 2 {
        return jobs.iter().map(|j| run_one(j, opts)).collect();
    }
    crate::utils::clear_size_cache();
    // Slowest cleaners (per the previous scan) start first so none is left as a long tail.
    let history = crate::scan::load_scan_times();
    let mut order: Vec<usize> = (0..jobs.len()).collect();
    order.sort_by_key(|&i| std::cmp::Reverse(history.get(&jobs[i].id).copied().unwrap_or(0)));
    let times = Mutex::new(std::collections::HashMap::<String, u64>::new());
    let slots: Vec<Mutex<Option<Outcome>>> = jobs.iter().map(|_| Mutex::new(None)).collect();
    // Shared scan pool: jobs and the directory walks inside them steal from one another.
    crate::utils::scan_pool().scope(|s| {
        for &i in &order {
            let (jobs, times, slots) = (jobs, &times, &slots);
            s.spawn(move |_| {
                let t0 = std::time::Instant::now();
                // Never let a panicking cleaner abort the shared pool.
                let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    run_one(&jobs[i], opts)
                }));
                let r = r.unwrap_or_else(|_| {
                    // Reported, not silently dropped: the list must account for every job.
                    let mut out = run_one_skeleton(&jobs[i]);
                    out.status = OutcomeStatus::Failed("the cleaner crashed".into());
                    out
                });
                times
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner)
                    .insert(jobs[i].id.clone(), t0.elapsed().as_millis() as u64);
                *slots[i]
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(r);
            });
        }
    });
    crate::scan::save_scan_times(
        &times
            .into_inner()
            .unwrap_or_else(std::sync::PoisonError::into_inner),
    );
    slots
        .into_iter()
        .filter_map(|m| {
            m.into_inner()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
        })
        .collect()
}

// ── presentation ──────────────────────────────────────────────────────

/// Dry-run `cleaners` side by side on the shared scan pool; results come back in the
/// order given. A failing or crashing cleaner gives `Err` with a short reason. Used by the
/// TUI's preview so it neither blocks the screen nor runs one cleaner after another.
pub fn preview_parallel(
    cleaners: Vec<(String, CleanerFn)>,
    opts: RunOptions,
) -> Vec<(String, std::result::Result<CleaningResult, String>)> {
    use rayon::prelude::*;
    debug_assert!(opts.dry_run, "preview_parallel only previews");
    crate::utils::scan_pool().install(|| {
        cleaners
            .into_par_iter()
            .map(|(name, f)| {
                let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| f(opts)))
                    .map_err(|_| "the cleaner crashed".to_string())
                    .and_then(|r| r.map_err(|e| format!("{e:#}")));
                (name, r)
            })
            .collect()
    })
}

fn risk_tag(r: Risk) -> &'static str {
    match r {
        Risk::Safe => "",
        Risk::Moderate => " ~",
        Risk::Caution => " !",
    }
}

/// Print outcomes grouped by category, biggest first, hiding empty ones.
/// `detail` also lists the biggest paths of each cleaner.
pub fn print_outcomes(outcomes: &[Outcome], dry_run: bool, detail: bool) {
    let verb = if dry_run { "reclaimable" } else { "freed" };
    let mut cats: Vec<&str> = Vec::new();
    for o in outcomes {
        if !cats.contains(&o.category.as_str()) {
            cats.push(&o.category);
        }
    }
    for cat in cats {
        let mut rows: Vec<&Outcome> = outcomes
            .iter()
            .filter(|o| o.category == cat && (o.bytes > 0 || o.status != OutcomeStatus::Ok))
            .collect();
        if rows.is_empty() {
            continue;
        }
        rows.sort_by_key(|r| std::cmp::Reverse(r.bytes));
        let total: u64 = rows.iter().map(|r| r.bytes).sum();
        println!("\n{cat}  —  {}", format_size(total));
        for r in rows {
            match &r.status {
                OutcomeStatus::Ok => {
                    println!(
                        "  {:>10}  {}{}",
                        format_size(r.bytes),
                        r.name,
                        risk_tag(r.risk)
                    );
                    if detail {
                        let mut it: Vec<&ItemOut> = r.items.iter().collect();
                        it.sort_by_key(|i| std::cmp::Reverse(i.bytes));
                        for i in it.iter().take(5) {
                            println!("              {:>10}  {}", format_size(i.bytes), i.path);
                        }
                        if it.len() > 5 {
                            println!("              … and {} more", it.len() - 5);
                        }
                    }
                }
                OutcomeStatus::Skipped(why) => {
                    println!("  {:>10}  {} — skipped: {why}", "-", r.name);
                }
                OutcomeStatus::Failed(why) => println!("  {:>10}  {} — FAILED: {why}", "✗", r.name),
            }
        }
    }
    let total: u64 = outcomes.iter().map(|o| o.bytes).sum();
    println!(
        "\nTotal {verb}: {}   (~ moderate, ! caution)",
        format_size(total)
    );
}

fn totals(outcomes: &[Outcome]) -> LastRun {
    LastRun {
        at: std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_secs()),
        bytes_freed: outcomes.iter().map(|o| o.bytes).sum(),
        items: outcomes.iter().map(|o| o.items.len()).sum(),
        cleaners_run: outcomes
            .iter()
            .filter(|o| o.status == OutcomeStatus::Ok)
            .count(),
        skipped: outcomes
            .iter()
            .filter(|o| matches!(o.status, OutcomeStatus::Skipped(_)))
            .count(),
        failed: outcomes
            .iter()
            .filter(|o| matches!(o.status, OutcomeStatus::Failed(_)))
            .count(),
        scheduled: false,
    }
}

// ── commands ──────────────────────────────────────────────────────────

/// Print every cleaner grouped by category (same order as the UIs).
pub fn print_list() {
    for cat in load_categories() {
        println!("\n{}:", cat.name);
        for i in &cat.items {
            let tag = match i.risk {
                Risk::Safe => "",
                Risk::Moderate => " (moderate)",
                Risk::Caution => " (CAUTION)",
            };
            println!("  • {:<28} {}{}", i.id, i.name, tag);
        }
    }
}

/// `scan` / `clean`.
pub fn run_selection(sel: &Selection, opts: RunOptions, json: bool) -> Result<u64> {
    let jobs = select(load_categories(), sel)?;
    if jobs.is_empty() {
        print_warning(
            "Nothing selected. Try `cleansys auto`, --recommended, --saved, --all, --category or --id.",
        );
        return Ok(0);
    }
    if opts.dry_run && !json {
        eprintln!("Scanning {} cleaner(s)…", jobs.len());
    }
    super::skip::set_skipped(sel.exclude.iter().cloned());
    // `--exclude` is only honoured when the run is told to look at the skip list: without
    // this a command-line exclusion was set and then never consulted (it deleted what the
    // user had asked to keep).
    let outcomes = execute(&jobs, opts.with_skips());
    super::skip::clear_skipped();
    if json {
        println!("{}", serde_json::to_string_pretty(&outcomes)?);
    } else {
        print_outcomes(&outcomes, opts.dry_run, opts.dry_run);
    }
    Ok(outcomes.iter().map(|o| o.bytes).sum())
}

/// Clears the process-wide skip set when dropped (covers early returns).
struct ClearSkip;
impl Drop for ClearSkip {
    fn drop(&mut self) {
        super::skip::clear_skipped();
    }
}

/// `auto`: scan the recommended set, show what would be freed, ask once, clean.
pub fn run_auto(extra: &Selection, yes: bool, dry_run: bool, json: bool) -> Result<u64> {
    let mut sel = extra.clone();
    sel.recommended = true;
    let jobs = select(load_categories(), &sel)?;
    if !json {
        eprintln!("Scanning {} cleaner(s)…", jobs.len());
    }
    super::skip::set_skipped(sel.exclude.iter().cloned());
    let _guard = ClearSkip;
    let preview = execute(&jobs, RunOptions::preview().with_skips());
    let reclaimable: u64 = preview.iter().map(|o| o.bytes).sum();

    if json && dry_run {
        println!("{}", serde_json::to_string_pretty(&preview)?);
        return Ok(reclaimable);
    }
    if !json {
        print_outcomes(&preview, true, false);
    }
    if dry_run {
        return Ok(reclaimable);
    }
    if reclaimable == 0 {
        if !json {
            print_success("Nothing to clean — your system is already tidy ✨");
        }
        return Ok(0);
    }
    if !yes && !confirm(&format!("\nFree {} now?", format_size(reclaimable)), true)? {
        return Ok(0);
    }
    let to_run: Vec<Job> = jobs
        .iter()
        .filter(|j| preview.iter().any(|o| o.id == j.id && o.bytes > 0))
        .cloned()
        .collect();
    let outcomes = execute(&to_run, RunOptions::execute().with_skips());
    let mut last = totals(&outcomes);
    last.save_for(super::schedule::DEFAULT_ID).ok();
    if json {
        println!("{}", serde_json::to_string_pretty(&outcomes)?);
    } else {
        print_outcomes(&outcomes, false, false);
    }
    last.scheduled = false;
    Ok(last.bytes_freed)
}

/// Selection for a saved schedule.
pub fn selection_for(schedule: &Schedule) -> Selection {
    match schedule.scope {
        Scope::Recommended => Selection {
            recommended: true,
            ..Default::default()
        },
        Scope::Extended => Selection {
            recommended: true,
            include_moderate: true,
            ..Default::default()
        },
        Scope::Selected => Selection {
            ids: schedule.ids.clone(),
            ..Default::default()
        },
    }
}

/// Entry point of the OS-scheduled job (`cleansys auto --scheduled [--schedule <id>]`).
/// Never prompts; cleans per the saved schedule `id` (default: the `default` one, else the
/// first); records [`LastRun`]. A paused schedule does nothing.
pub fn run_scheduled(id: Option<&str>) -> Result<u64> {
    let all = super::schedule::list();
    let found = match id {
        Some(id) => all.into_iter().find(|s| s.id == id),
        None => all
            .iter()
            .find(|s| s.id == super::schedule::DEFAULT_ID)
            .or(all.first())
            .cloned(),
    };
    let Some(schedule) = found else {
        bail!("no such schedule — run `cleansys schedule install` first");
    };
    if !schedule.enabled {
        println!(
            "[cleansys] schedule {} is paused — nothing to do",
            schedule.id
        );
        return Ok(0);
    }
    let mut sel = selection_for(&schedule);
    // Unattended runs never touch root cleaners that need a password.
    let jobs: Vec<Job> = select(load_categories(), &sel)?
        .into_iter()
        .filter(|j| !j.requires_root || check_root())
        .collect();
    sel.ids.clear();
    println!(
        "[cleansys] scheduled run — {} — {} cleaner(s)",
        schedule.describe(),
        jobs.len()
    );
    let outcomes = execute(&jobs, RunOptions::execute());
    for o in &outcomes {
        match &o.status {
            OutcomeStatus::Ok if o.bytes > 0 => {
                println!("[cleansys] {}: freed {}", o.name, format_size(o.bytes));
            }
            OutcomeStatus::Skipped(w) => println!("[cleansys] {}: skipped ({w})", o.name),
            OutcomeStatus::Failed(w) => {
                print_error(&format!("{}: {w}", o.name));
            }
            OutcomeStatus::Ok => {}
        }
    }
    let mut last = totals(&outcomes);
    last.scheduled = true;
    last.save_for(&schedule.id).ok();
    println!(
        "[cleansys] done — freed {} in {} item(s); {} skipped, {} failed",
        format_size(last.bytes_freed),
        last.items,
        last.skipped,
        last.failed
    );
    Ok(last.bytes_freed)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::load_categories;

    fn job(id: &str, root: bool, f: CleanerFn) -> Job {
        Job {
            id: id.into(),
            name: id.into(),
            category: "Test".into(),
            risk: Risk::Safe,
            requires_root: root,
            function: f,
        }
    }

    #[test]
    fn preview_parallel_keeps_order_and_reports_errors_and_crashes() {
        use crate::cleaners::cleaned_item::{CleanedItem, cleaner_fn};
        let sized = |n: u64| {
            cleaner_fn(move |o| {
                assert!(o.dry_run, "a preview never runs for real");
                let mut r = CleaningResult::new();
                r.add_item(CleanedItem::file(format!("/p/{n}").into(), n, "t"));
                Ok(r)
            })
        };
        let out = preview_parallel(
            vec![
                ("one".into(), sized(1)),
                ("bad".into(), cleaner_fn(|_| Err(anyhow::anyhow!("nope")))),
                (
                    "crash".into(),
                    cleaner_fn(|_| -> anyhow::Result<CleaningResult> {
                        panic!("test: crashes on purpose")
                    }),
                ),
                ("two".into(), sized(2)),
            ],
            RunOptions::preview(),
        );
        let names: Vec<&str> = out.iter().map(|(n, _)| n.as_str()).collect();
        assert_eq!(names, ["one", "bad", "crash", "two"], "given order");
        assert_eq!(out[0].1.as_ref().map(|r| r.total_bytes), Ok(1));
        assert!(matches!(&out[1].1, Err(m) if m.contains("nope")));
        assert!(matches!(&out[2].1, Err(m) if m.contains("crashed")));
        assert_eq!(out[3].1.as_ref().map(|r| r.total_bytes), Ok(2));
    }

    #[test]
    fn a_crashing_cleaner_in_a_parallel_preview_is_reported_not_dropped() {
        use crate::cleaners::cleaned_item::{CleaningResult, cleaner_fn};
        let jobs = vec![
            job("fine", false, cleaner_fn(|_| Ok(CleaningResult::new()))),
            job(
                "crash",
                false,
                cleaner_fn(|_| -> anyhow::Result<CleaningResult> {
                    panic!("test: this cleaner crashes on purpose")
                }),
            ),
        ];
        let out = execute(&jobs, RunOptions::preview());
        assert_eq!(out.len(), 2, "every job has an outcome");
        let crash = out.iter().find(|o| o.id == "crash").expect("crash outcome");
        assert!(matches!(&crash.status, OutcomeStatus::Failed(m) if m.contains("crashed")));
        let fine = out.iter().find(|o| o.id == "fine").expect("fine outcome");
        assert_eq!(fine.status, OutcomeStatus::Ok);
    }

    #[test]
    fn execute_reports_ok_failed_skipped_and_totals() {
        use crate::cleaners::cleaned_item::{
            CleanedItem, CleanedItemType, CleaningResult, cleaner_fn,
        };
        let ok = cleaner_fn(|_| {
            let mut r = CleaningResult::new();
            r.add_item(CleanedItem::new(
                "/x/a".into(),
                10,
                CleanedItemType::File,
                "a",
            ));
            r.add_item(CleanedItem::new(
                "/x/b".into(),
                5,
                CleanedItemType::File,
                "b",
            ));
            Ok(r)
        });
        let failing = cleaner_fn(|_| Err(anyhow::anyhow!("boom")));
        let busy = cleaner_fn(|_| Err(AppRunning("Firefox".into()).into()));
        let root = cleaner_fn(|_| Ok(CleaningResult::new()));
        let jobs = vec![
            job("ok", false, ok),
            job("fail", false, failing),
            job("busy", false, busy),
            job("root", true, root),
        ];
        let out = execute(&jobs, RunOptions::execute());
        assert_eq!(out.len(), 4, "real runs keep every job, in order");
        assert_eq!(out[0].status, OutcomeStatus::Ok);
        assert_eq!((out[0].bytes, out[0].items.len()), (15, 2));
        assert_eq!(out[0].items[0].path, "/x/a");
        assert!(matches!(&out[1].status, OutcomeStatus::Failed(m) if m.contains("boom")));
        assert!(matches!(&out[2].status, OutcomeStatus::Skipped(m) if m.contains("Firefox")));
        if !check_root() && crate::auth::cached_sudo_password().is_none() {
            assert!(matches!(&out[3].status, OutcomeStatus::Skipped(m) if m.contains("root")));
        }

        let t = totals(&out);
        assert_eq!((t.bytes_freed, t.items, t.failed), (15, 2, 1));
        assert!(t.skipped >= 1);
        assert!(!t.scheduled);
        // JSON shape used by `--json`.
        let v = serde_json::to_value(&out[1]).unwrap();
        assert_eq!(v["status"], "failed");
        assert_eq!(v["id"], "fail");
    }

    #[test]
    fn previews_run_root_cleaners_without_a_password() {
        use crate::cleaners::cleaned_item::{CleaningResult, cleaner_fn};
        let jobs = vec![job("root", true, cleaner_fn(|_| Ok(CleaningResult::new())))];
        let out = execute(&jobs, RunOptions::preview());
        assert_eq!(out[0].status, OutcomeStatus::Ok);
    }

    #[test]
    fn saved_selects_exactly_the_remembered_cleaners() {
        let cats = load_categories();
        let cat = &cats[0];
        let item = &cat.items[0];
        let settings = crate::Settings {
            selected_cleaners: vec![crate::Settings::selection_key(&cat.name, &item.name)],
            ..Default::default()
        };
        let sel = Selection {
            saved: true,
            ..Default::default()
        };
        let jobs = select_with(load_categories(), &sel, &settings).unwrap();
        assert_eq!(jobs.len(), 1);
        assert_eq!(jobs[0].id, item.id);
        let off = Selection::default();
        assert!(
            select_with(load_categories(), &off, &settings)
                .unwrap()
                .is_empty()
        );
    }

    #[test]
    fn recommended_is_safe_user_land_only() {
        let jobs = select(
            load_categories(),
            &Selection {
                recommended: true,
                ..Default::default()
            },
        )
        .unwrap();
        assert!(!jobs.is_empty());
        assert!(
            jobs.iter()
                .all(|j| j.risk == Risk::Safe && !j.requires_root)
        );
    }

    #[test]
    fn caution_needs_explicit_id_or_flag() {
        let cats = load_categories();
        let caution: Vec<String> = cats
            .iter()
            .flat_map(|c| &c.items)
            .filter(|i| i.risk == Risk::Caution)
            .map(|i| i.id.clone())
            .collect();
        if let Some(id) = caution.first() {
            let all = select(
                load_categories(),
                &Selection {
                    all: true,
                    ..Default::default()
                },
            )
            .unwrap();
            assert!(all.iter().all(|j| j.risk != Risk::Caution));
            let one = select(
                load_categories(),
                &Selection {
                    ids: vec![id.clone()],
                    ..Default::default()
                },
            )
            .unwrap();
            assert_eq!(one.len(), 1);
        }
    }

    #[test]
    fn user_and_system_aliases_partition_categories() {
        let u = select(
            load_categories(),
            &Selection {
                categories: vec!["user".into()],
                ..Default::default()
            },
        )
        .unwrap();
        assert!(
            u.iter()
                .all(|j| !j.requires_root && j.category != "System Cleaners")
        );
        let r = select(
            load_categories(),
            &Selection {
                categories: vec!["system".into()],
                ..Default::default()
            },
        )
        .unwrap();
        assert!(!r.is_empty());
        assert!(
            r.iter()
                .all(|j| j.category == "System Cleaners" || j.category.ends_with(ROOT_SUFFIX))
        );
    }

    #[test]
    fn unknown_id_and_category_error() {
        assert!(
            select(
                load_categories(),
                &Selection {
                    ids: vec!["nope".into()],
                    ..Default::default()
                }
            )
            .is_err()
        );
        assert!(
            select(
                load_categories(),
                &Selection {
                    categories: vec!["nope".into()],
                    ..Default::default()
                }
            )
            .is_err()
        );
    }

    #[test]
    fn scope_maps_to_selection() {
        let mut s = Schedule::default();
        assert!(selection_for(&s).recommended && !selection_for(&s).include_moderate);
        s.scope = Scope::Extended;
        assert!(selection_for(&s).include_moderate);
        s.scope = Scope::Selected;
        s.ids = vec!["a".into()];
        assert_eq!(selection_for(&s).ids, vec!["a".to_string()]);
    }
}
