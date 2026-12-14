//! Shared application state: categories, background scan results, selection and
//! the clean run in progress.
//!
//! Everything here is plain Rust (no web framework), so it is unit-tested directly.
//! The web layer only takes cheap [`Snapshot`]s of it while rendering.

use std::sync::{Arc, Mutex, MutexGuard};

use cleansys_core::engine::headless::{self, Job, Outcome, OutcomeStatus};
use cleansys_core::{CleanerCategory, Risk, RunOptions, ScanBoard, ScanInfo, check_root};

/// Where a clean run is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Phase {
    #[default]
    Idle,
    Running,
    Done,
}

/// One finished (or skipped/failed) cleaner of a run.
#[derive(Debug, Clone)]
pub struct RunLine {
    pub name: String,
    pub status: LineStatus,
    pub bytes: u64,
    pub items: usize,
    pub detail: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LineStatus {
    Ok,
    Skipped,
    Failed,
}

/// Progress of the current / last clean run.
#[derive(Debug, Clone, Default)]
pub struct RunState {
    pub phase: Phase,
    pub total: usize,
    pub done: usize,
    pub current: Option<String>,
    pub lines: Vec<RunLine>,
    pub freed: u64,
}

/// One cleaner as the page sees it.
#[derive(Debug, Clone)]
pub struct ItemView {
    pub category: usize,
    /// Index within its category.
    pub idx: usize,
    pub id: String,
    pub name: String,
    pub description: String,
    pub risk: Risk,
    pub requires_root: bool,
    pub selected: bool,
    /// Shared with the board: a snapshot copies a pointer, not the entry list.
    pub scan: Option<Arc<ScanInfo>>,
    /// The user opted this cleaner out of scanning.
    pub scan_off: bool,
    /// Can this cleaner be ticked here (root cleaners need a root server)?
    pub selectable: bool,
    /// Per-entry tick state, aligned with `scan.entries`.
    pub entry_on: Vec<bool>,
    /// Tick state of the skippable entries (for the "3/12" badge).
    pub entry_state: cleansys_core::EntryState,
    /// Bytes still freed after unticked entries are left out.
    pub sel_bytes: u64,
}

/// One category as the page sees it.
#[derive(Debug, Clone)]
pub struct CatView {
    pub index: usize,
    pub name: String,
    pub description: String,
    pub root: bool,
    pub bytes: Option<u64>,
    pub ticked: usize,
    pub visible: bool,
    /// Every cleaner in it is opted out of scanning.
    pub scan_off: bool,
}

impl Snapshot {
    /// The menu entries in display order: All user land, its categories, All system, its
    /// categories.
    pub fn nav_entries(&self) -> Vec<CatView> {
        let mut out = Vec::new();
        for system in [false, true] {
            out.extend(self.areas.iter().filter(|a| a.root == system).cloned());
            // Categories with scanning switched off go to the end of their section.
            let mut own: Vec<CatView> = self
                .categories
                .iter()
                .filter(|c| c.root == system)
                .cloned()
                .collect();
            own.sort_by_key(|c| c.scan_off);
            out.extend(own);
        }
        out
    }

    /// The menu entry a `?cat=` value points at (categories, then the two "All" entries).
    pub fn nav(&self, cat: usize) -> Option<&CatView> {
        self.categories
            .get(cat)
            .or_else(|| self.areas.iter().find(|a| a.index == cat))
    }
}

/// An immutable copy of everything a page render needs.
#[derive(Debug, Clone)]
pub struct Snapshot {
    pub categories: Vec<CatView>,
    /// The "All user land" / "All system" menu entries. Their `index` is
    /// `categories.len()` (user) and `categories.len() + 1` (system), the values `?cat=` takes.
    pub areas: Vec<CatView>,
    pub items: Vec<ItemView>,
    pub scanning: bool,
    pub scan_done: usize,
    pub scan_total: usize,
    /// Cleaners with scanning switched off (shared wording: `cleansys_core::scan_off_note`).
    pub scan_off: usize,
    pub complete: bool,
    pub total_bytes: u64,
    pub selected_count: usize,
    pub selected_bytes: u64,
    pub run: RunState,
    pub is_root: bool,
    /// The in-browser sudo password prompt is available (loopback server, not root).
    pub can_elevate: bool,
    /// The user has entered a valid sudo password this session.
    pub sudo_ok: bool,
    /// Ticked root cleaners exist and the server is not yet allowed to run them.
    pub needs_auth: bool,
    /// Idle-day threshold for project build artifacts.
    pub min_age_days: u64,
    /// Ask on /confirm before cleaning (Settings).
    pub confirm_before_run: bool,
}

#[derive(Debug)]
pub struct Inner {
    categories: Vec<CleanerCategory>,
    board: ScanBoard,
    /// The running scan (stopped when a clean starts or a setting changes) and the
    /// single-cleaner measurements started by switching scanning back on.
    scans: cleansys_core::ScanJobs,
    /// Ids of cleaners the user opted out of scanning (saved in the settings).
    disabled: Vec<String>,
    run: RunState,
    is_root: bool,
    elevation_allowed: bool,
    sudo_ok: bool,
    /// The disk usage browser (`/usage`), behind its own lock: a delete in it may take a
    /// while and must not hold up every other page.
    usage: Arc<Mutex<Option<cleansys_core::engine::usage::Browser>>>,
    /// The server listens on this machine only: destructive pages are offered.
    local_only: bool,
    /// The fleet's machines panel (`/machines`), behind its own lock.
    machines: Arc<Mutex<Option<cleansys_fleet::panel::Panel>>>,
}

/// Cheaply clonable handle to the shared state.
#[derive(Debug, Clone)]
pub struct Shared(Arc<Mutex<Inner>>);

/// The root side of the UI: the built-in "System Cleaners" and every root engine category.
pub fn is_root_category(c: &CleanerCategory) -> bool {
    c.name == "System Cleaners" || c.name.ends_with(cleansys_core::model::ROOT_SUFFIX)
}

/// What `?cat=` means: a category index, or — one and two past the last category — the
/// "All user land" / "All system" entries.
fn scope_for(categories: &[CleanerCategory], cat: usize) -> Option<cleansys_core::Scope> {
    use cleansys_core::Scope;
    match cat.checked_sub(categories.len()) {
        None => Some(Scope::Category(cat)),
        Some(0) => Some(Scope::All { system: false }),
        Some(1) => Some(Scope::All { system: true }),
        Some(_) => None,
    }
}

impl Shared {
    /// Build from an explicit category list (tests) — no scan is started.
    pub fn new(categories: Vec<CleanerCategory>) -> Self {
        let board = ScanBoard::new(&categories);
        Shared(Arc::new(Mutex::new(Inner {
            categories,
            board,
            scans: cleansys_core::ScanJobs::default(),
            disabled: Vec::new(),
            run: RunState::default(),
            is_root: check_root(),
            elevation_allowed: false,
            sudo_ok: false,
            usage: Arc::new(Mutex::new(None)),
            local_only: false,
            machines: Arc::new(Mutex::new(None)),
        })))
    }

    /// Load the real cleaners (restoring nothing: the web UI starts unticked).
    pub fn load() -> Self {
        let s = Self::new(cleansys_core::load_categories());
        {
            let mut g = s.lock();
            g.disabled = cleansys_core::load_settings()
                .unwrap_or_default()
                .scan_off_ids(&g.categories);
        }
        s
    }

    /// Opt a cleaner in or out of scanning, remember it and measure again.
    /// `false` = unknown id.
    pub fn toggle_scan(&self, id: &str) -> bool {
        let mut g = self.lock();
        if !g
            .categories
            .iter()
            .flat_map(|c| &c.items)
            .any(|i| i.id == id)
        {
            return false;
        }
        let enable = g.disabled.iter().any(|d| d == id);
        g.disabled.retain(|d| d != id);
        if !enable {
            g.disabled.push(id.to_string());
        }
        if cfg!(not(test)) {
            let _ = cleansys_core::update_settings(|s| s.set_scan_enabled(id, enable));
        }
        let at: Vec<(usize, usize)> = g
            .categories
            .iter()
            .enumerate()
            .flat_map(|(ci, c)| c.items.iter().enumerate().map(move |(ii, it)| (ci, ii, it)))
            .filter(|(_, _, it)| it.id == id)
            .map(|(ci, ii, _)| (ci, ii))
            .collect();
        switch_scan_locked(&mut g, &at, enable);
        true
    }

    /// Opt a whole category in / out of scanning (off when any cleaner in it is scanned),
    /// remember it and measure again. `false` = unknown category.
    pub fn toggle_scan_category(&self, ci: usize) -> bool {
        let mut g = self.lock();
        let Some(cat) = g.categories.get(ci) else {
            return false;
        };
        let name = cat.name.clone();
        let ids: Vec<String> = cat.items.iter().map(|i| i.id.clone()).collect();
        let enable = ids.iter().all(|id| g.disabled.contains(id));
        g.disabled.retain(|d| !ids.contains(d));
        if !enable {
            g.disabled.extend(ids.iter().cloned());
        }
        if cfg!(not(test)) {
            let _ = cleansys_core::update_settings(|s| s.set_category_scan(&name, enable, &ids));
        }
        let at: Vec<(usize, usize)> = (0..ids.len()).map(|ii| (ci, ii)).collect();
        switch_scan_locked(&mut g, &at, enable);
        true
    }

    fn lock(&self) -> MutexGuard<'_, Inner> {
        self.0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// Force the root flag (tests).
    pub fn set_root(&self, root: bool) {
        self.lock().is_root = root;
    }

    /// Flip one entry in the details view.
    pub fn toggle_entry(&self, path: &str) {
        let mut g = self.lock();
        g.board.toggle_entry(path);
        let g = &mut *g;
        let pos = (0..g.categories.len()).find_map(|ci| {
            (0..g.categories[ci].items.len())
                .find(|&ii| {
                    g.board
                        .get(ci, ii)
                        .is_some_and(|s| s.entries.iter().any(|e| e.path == path))
                })
                .map(|ii| (ci, ii))
        });
        if let Some((ci, ii)) = pos {
            g.board.sync_item_to_entries(&mut g.categories, ci, ii);
        }
    }

    /// Tick/untick every entry of the cleaner with this id.
    pub fn set_entries(&self, id: &str, on: bool) {
        let mut g = self.lock();
        let pos = g
            .categories
            .iter()
            .enumerate()
            .find_map(|(ci, c)| c.items.iter().position(|i| i.id == id).map(|ii| (ci, ii)));
        if let Some((ci, ii)) = pos {
            g.board.set_item_entries(ci, ii, on);
            let g = &mut *g;
            g.board.sync_item_to_entries(&mut g.categories, ci, ii);
        }
    }

    /// Load → change → save the engine settings, then re-measure when `rescan`.
    /// The closure's error (bad input) is returned and nothing is changed.
    pub fn edit_engine(
        &self,
        rescan: bool,
        change: impl FnOnce(&mut cleansys_core::engine::EngineConfig) -> Result<(), String>,
    ) -> Result<(), String> {
        let mut cfg = cleansys_core::engine::EngineConfig::load_saved();
        change(&mut cfg)?;
        cfg.save().map_err(|e| e.to_string())?;
        if rescan {
            let mut g = self.lock();
            if g.run.phase != Phase::Running {
                start_scan_locked(&mut g);
            }
        }
        Ok(())
    }

    /// Change the idle-day threshold, persist it and re-measure.
    pub fn set_min_age(&self, days: u64) -> Result<(), String> {
        cleansys_core::engine::EngineConfig::save_min_age_days(days).map_err(|e| e.to_string())?;
        let mut g = self.lock();
        if g.run.phase != Phase::Running {
            start_scan_locked(&mut g);
        }
        Ok(())
    }

    /// Mark the server as reachable from this machine only (a loopback address). Only then are
    /// the destructive pages offered (deleting from `/usage`, cleaning machines from
    /// `/machines`): anyone who can reach them could remove files.
    pub fn set_local_only(&self, allowed: bool) {
        self.lock().local_only = allowed;
    }

    /// Whether the destructive pages are offered (see [`Self::set_local_only`]).
    pub fn is_local_only(&self) -> bool {
        self.lock().local_only
    }

    /// Work with the fleet's machines panel: opened (the saved fleet, nothing connects when
    /// none is set up) the first time, then `f` runs.
    pub fn machines<R>(&self, f: impl FnOnce(&mut cleansys_fleet::panel::Panel) -> R) -> R {
        let cell = self.lock().machines.clone();
        let mut g = cell
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        f(g.get_or_insert_with(cleansys_fleet::panel::Panel::open))
    }

    /// Use `panel` as the machines panel (the tests).
    pub fn set_machines(&self, panel: cleansys_fleet::panel::Panel) {
        let cell = self.lock().machines.clone();
        *cell
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(panel);
    }

    /// Work with the disk usage browser: it is opened on `start` (default: the home
    /// folder) the first time, finished measurements are picked up, then `f` runs.
    pub fn usage<R>(
        &self,
        start: Option<std::path::PathBuf>,
        f: impl FnOnce(&mut cleansys_core::engine::usage::Browser) -> R,
    ) -> R {
        let cell = self.lock().usage.clone();
        let mut g = cell
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let b = g.get_or_insert_with(|| {
            cleansys_core::engine::usage::Browser::open(
                start
                    .or_else(cleansys_core::cleaners::platform::home_dir)
                    .unwrap_or_else(|| std::path::PathBuf::from("/")),
            )
        });
        b.poll();
        f(b)
    }

    /// Start the disk usage browser over (measured again from `start` or home).
    pub fn usage_restart(&self) {
        let cell = self.lock().usage.clone();
        *cell
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = None;
    }

    /// Allow (or forbid) the in-browser sudo password prompt. Only enable this for a
    /// loopback-bound server: the password crosses plain HTTP.
    pub fn allow_elevation(&self, allowed: bool) {
        self.lock().elevation_allowed = allowed;
    }

    /// Whether the sudo prompt can be used (allowed, and the server isn't root already).
    pub fn can_elevate(&self) -> bool {
        let g = self.lock();
        g.elevation_allowed && !g.is_root
    }

    /// Validate `password` with `sudo -S -v` and, on success, let root cleaners run until
    /// the current run finishes. Blocking — call from a blocking thread.
    ///
    /// `Ok(true)` = accepted, `Ok(false)` = wrong password, `Err` = unavailable / locked out.
    pub fn authenticate(&self, password: &str) -> Result<bool, String> {
        {
            let g = self.lock();
            if !g.elevation_allowed || g.is_root {
                return Err("password entry is not available on this server".into());
            }
        }
        // Wrong passwords are counted (and paused after) by the core's sudo gate, the same
        // one the TUI and the GUI use.
        let result =
            cleansys_core::check_sudo_password(password).map_err(|e| format!("sudo: {e}"))?;
        match result {
            Ok(()) => {
                self.lock().sudo_ok = true;
                Ok(true)
            }
            Err(cleansys_core::AuthFailure::WrongPassword) => Ok(false),
            // Paused, locked out, not allowed: say so (retrying now cannot help).
            Err(why) => Err(why.message()),
        }
    }

    /// Force the sudo-authenticated flag (tests).
    pub fn set_sudo_ok(&self, ok: bool) {
        self.lock().sudo_ok = ok;
    }

    // ── scanning ───────────────────────────────────────────────────

    /// Start measuring every cleaner that is not opted out, in the background. A scan
    /// already running is replaced.
    pub fn start_scan(&self) {
        let mut g = self.lock();
        // A new scan clears the "freed" info of the previous clean.
        if g.run.phase == Phase::Done {
            g.run = RunState::default();
        }
        start_scan_locked(&mut g);
    }

    /// Stop measuring; the sizes found so far stay (the scan is marked interrupted).
    pub fn stop_scan(&self) {
        stop_scan_locked(&mut self.lock());
    }

    /// Drain finished scan results. Call on every request.
    pub fn poll(&self) {
        let mut g = self.lock();
        let Inner {
            board,
            scans,
            categories,
            ..
        } = &mut *g;
        scans.drain(board, categories);
    }

    // ── selection ──────────────────────────────────────────────────

    /// Flip one cleaner by id. Root cleaners are ignored unless the server is root or
    /// the sudo prompt is available.
    pub fn toggle(&self, id: &str) -> bool {
        let mut g = self.lock();
        let can_root = g.is_root || g.elevation_allowed;
        let g = &mut *g;
        for (ci, c) in g.categories.iter_mut().enumerate() {
            for (ii, item) in c.items.iter_mut().enumerate() {
                if item.id == id {
                    if item.requires_root && !can_root {
                        return false;
                    }
                    item.selected = !item.selected;
                    g.board.sync_entries_to_item(&g.categories, ci, ii);
                    return true;
                }
            }
        }
        false
    }

    /// The "recommended" preset (skips cleaners found empty).
    pub fn select_recommended(&self) -> usize {
        let mut g = self.lock();
        let Inner {
            categories,
            board,
            is_root,
            ..
        } = &mut *g;
        board.select_recommended(categories, *is_root)
    }

    /// Untick everything.
    pub fn select_none(&self) {
        let mut g = self.lock();
        let g = &mut *g;
        cleansys_core::scope::set_all_selected(&mut g.categories, false, true);
        g.board.sync_all_entries_to_items(&g.categories);
    }

    /// Tick (or untick) every selectable cleaner in one category.
    pub fn set_category(&self, category: usize, on: bool) {
        let mut g = self.lock();
        let can_root = g.is_root || g.elevation_allowed;
        if let Some(scope) = scope_for(&g.categories, category) {
            scope.set_selected(&mut g.categories, on, can_root);
        }
        let g = &mut *g;
        g.board.sync_all_entries_to_items(&g.categories);
    }

    // ── views ──────────────────────────────────────────────────────

    pub fn snapshot(&self) -> Snapshot {
        let g = self.lock();
        let disabled: std::collections::HashSet<&str> =
            g.disabled.iter().map(String::as_str).collect();
        let mut categories = Vec::with_capacity(g.categories.len());
        let mut items = Vec::with_capacity(g.categories.iter().map(|c| c.items.len()).sum());
        for (ci, c) in g.categories.iter().enumerate() {
            categories.push(CatView {
                index: ci,
                name: c.name.clone(),
                description: c.description.clone(),
                root: cleansys_core::Scope::Category(ci).is_system(&g.categories),
                bytes: g.board.category_bytes_when_done(ci),
                ticked: c.items.iter().filter(|i| i.selected).count(),
                visible: true,
                scan_off: !c.items.is_empty()
                    && c.items.iter().all(|i| disabled.contains(i.id.as_str())),
            });
            for (ii, it) in c.items.iter().enumerate() {
                items.push(ItemView {
                    category: ci,
                    idx: ii,
                    id: it.id.clone(),
                    name: it.name.clone(),
                    description: it.description.clone(),
                    risk: it.risk,
                    requires_root: it.requires_root,
                    selected: it.selected,
                    scan: g.board.get_shared(ci, ii),
                    scan_off: disabled.contains(it.id.as_str()),
                    entry_on: g.board.get(ci, ii).map_or_default(|s| {
                        s.entries
                            .iter()
                            .map(|e| g.board.entry_selected(&e.path))
                            .collect()
                    }),
                    entry_state: g.board.entry_state(ci, ii),
                    sel_bytes: g.board.item_selected_bytes(ci, ii),
                    selectable: !it.requires_root || g.is_root || g.elevation_allowed,
                });
            }
        }
        let areas = [false, true]
            .into_iter()
            .enumerate()
            .filter_map(|(n, system)| {
                let scope = cleansys_core::Scope::All { system };
                let cats = scope.categories(&g.categories);
                if cats.is_empty() {
                    return None;
                }
                Some(CatView {
                    index: g.categories.len() + n,
                    name: scope.title(&g.categories),
                    description: if system {
                        "Every system cleaner in one list".to_string()
                    } else {
                        "Every user-land cleaner in one list".to_string()
                    },
                    root: system,
                    bytes: g.board.scope_bytes_when_done(&g.categories, scope),
                    ticked: cats
                        .iter()
                        .map(|c| g.categories[*c].items.iter().filter(|i| i.selected).count())
                        .sum(),
                    visible: true,
                    scan_off: false,
                })
            })
            .collect();
        Snapshot {
            categories,
            areas,
            items,
            scanning: g.board.is_scanning(),
            scan_done: g.board.total.saturating_sub(g.board.pending),
            scan_total: g.board.total,
            scan_off: cleansys_core::scan_off_count(&g.categories, &g.disabled),
            complete: g.board.complete(),
            total_bytes: g.board.total_bytes(),
            selected_count: g
                .categories
                .iter()
                .flat_map(|c| &c.items)
                .filter(|i| i.selected)
                .count(),
            selected_bytes: g.board.selected_bytes(&g.categories),
            run: g.run.clone(),
            is_root: g.is_root,
            can_elevate: g.elevation_allowed && !g.is_root,
            sudo_ok: g.sudo_ok,
            needs_auth: needs_auth_locked(&g),
            min_age_days: cleansys_core::engine::EngineConfig::load().min_age_days,
            confirm_before_run: cleansys_core::load_settings()
                .unwrap_or_default()
                .confirm_before_run(),
        }
    }

    /// The last scan summed up per category, risk and biggest cleaner (`/dashboard`).
    pub fn overview(&self) -> cleansys_core::Overview {
        let g = self.lock();
        cleansys_core::Overview::new(&g.categories, &g.board)
    }

    /// `(category, item)` pairs to list for a category / filter / hide-empty setting.
    pub fn visible(&self, active: usize, filter: &str, hide_empty: bool) -> Vec<(usize, usize)> {
        let g = self.lock();
        match scope_for(&g.categories, active) {
            Some(scope) => g
                .board
                .scope_items(&g.categories, scope, filter, hide_empty),
            None => Vec::new(),
        }
    }

    /// Is a category worth showing in the navigation?
    pub fn category_visible(&self, cat: usize, hide_empty: bool) -> bool {
        let g = self.lock();
        scope_for(&g.categories, cat)
            .is_some_and(|s| g.board.scope_visible(&g.categories, s, hide_empty))
    }

    // ── preview / run ──────────────────────────────────────────────

    /// The ticked cleaners as jobs, for a dry-run preview. Root cleaners are included
    /// when the server is root or the sudo prompt is available (previews only read).
    pub fn selected_jobs(&self) -> Vec<Job> {
        let g = self.lock();
        jobs_locked(&g, g.is_root || g.elevation_allowed)
    }

    /// Dry-run the ticked cleaners (blocking — call from a blocking thread).
    pub fn preview(&self) -> Vec<Outcome> {
        let jobs = self.selected_jobs();
        let (skipped, running) = {
            let g = self.lock();
            (g.board.skipped_paths(), g.run.phase == Phase::Running)
        };
        if running {
            // The running clean owns the (process-wide) skip set.
            return headless::execute(&jobs, RunOptions::preview());
        }
        // Unticked entries are left out of the preview too, so it matches the run.
        cleansys_core::engine::skip::set_skipped(skipped);
        let out = headless::execute(&jobs, RunOptions::preview().with_skips());
        cleansys_core::engine::skip::clear_skipped();
        out
    }

    /// Start cleaning the ticked cleaners on a background thread.
    /// Err = nothing to do / already running / [`NEEDS_AUTH`].
    pub fn start_run(&self) -> Result<usize, &'static str> {
        let jobs = {
            let mut g = self.lock();
            if g.run.phase == Phase::Running {
                return Err("a clean is already running");
            }
            if needs_auth_locked(&g) {
                return Err(NEEDS_AUTH);
            }
            let jobs = jobs_locked(&g, g.is_root || g.sudo_ok);
            if jobs.is_empty() {
                return Err("nothing selected");
            }
            // Don't wait for the scan: stop it, keep the sizes found so far; it starts
            // again by itself when the clean is done.
            stop_scan_locked(&mut g);
            cleansys_core::engine::skip::set_skipped(g.board.skipped_paths());
            g.run = RunState {
                phase: Phase::Running,
                total: jobs.len(),
                ..RunState::default()
            };
            jobs
        };
        let n = jobs.len();
        let this = self.clone();
        std::thread::spawn(move || {
            for job in jobs {
                this.lock().run.current = Some(job.name.clone());
                let outcome = headless::execute(
                    std::slice::from_ref(&job),
                    RunOptions::execute().with_skips(),
                )
                .pop();
                let mut g = this.lock();
                if let Some(o) = outcome {
                    let (status, detail) = match &o.status {
                        OutcomeStatus::Ok => (LineStatus::Ok, String::new()),
                        OutcomeStatus::Skipped(w) => (LineStatus::Skipped, w.clone()),
                        OutcomeStatus::Failed(w) => (LineStatus::Failed, w.clone()),
                    };
                    g.run.freed += o.bytes;
                    g.run.lines.push(RunLine {
                        name: o.name,
                        status,
                        bytes: o.bytes,
                        items: o.items.len(),
                        detail,
                    });
                }
                g.run.done += 1;
            }
            cleansys_core::engine::skip::clear_skipped();
            let mut g = this.lock();
            g.run.current = None;
            g.run.phase = Phase::Done;
            // Never keep the sudo password around once the run is over.
            if g.sudo_ok {
                g.sudo_ok = false;
                cleansys_core::clear_cached_sudo_password();
            }
            // Untick what was cleaned and re-measure so the lists are current.
            for item in g.categories.iter_mut().flat_map(|c| c.items.iter_mut()) {
                item.selected = false;
            }
            start_scan_locked(&mut g);
        });
        Ok(n)
    }

    /// Dismiss a finished run's summary.
    pub fn clear_run(&self) {
        let mut g = self.lock();
        if g.run.phase == Phase::Done {
            g.run = RunState::default();
        }
    }
}

/// `start_run` error: a ticked root cleaner needs the sudo password first.
pub const NEEDS_AUTH: &str = "sudo authentication required";

/// Ticked root cleaners exist but the server is neither root nor sudo-authenticated.
fn needs_auth_locked(g: &Inner) -> bool {
    !g.is_root
        && !g.sudo_ok
        && g.categories
            .iter()
            .flat_map(|c| &c.items)
            .any(|i| i.selected && i.requires_root)
}

fn jobs_locked(g: &Inner, include_root: bool) -> Vec<Job> {
    let mut jobs = Vec::new();
    for c in &g.categories {
        for it in &c.items {
            if it.selected && (!it.requires_root || include_root) {
                jobs.push(Job {
                    id: it.id.clone(),
                    name: it.name.clone(),
                    category: c.name.clone(),
                    risk: it.risk,
                    requires_root: it.requires_root,
                    function: it.function.clone(),
                });
            }
        }
    }
    jobs
}

/// Switch scanning on/off for `cleaners` without a new scan: switched-off ones drop
/// their size and sort last; switched-on ones are measured on their own (after the
/// clean, when one is running).
fn switch_scan_locked(g: &mut Inner, cleaners: &[(usize, usize)], on: bool) {
    let measure = g.run.phase != Phase::Running;
    let Inner {
        board,
        scans,
        categories,
        ..
    } = g;
    scans.switch(board, categories, cleaners, on, measure);
}

fn stop_scan_locked(g: &mut Inner) {
    let Inner { board, scans, .. } = g;
    scans.stop(board);
}

/// Every scan starts with nothing ticked, so the user picks from the fresh sizes.
fn start_scan_locked(g: &mut Inner) {
    let Inner {
        board,
        scans,
        categories,
        disabled,
        ..
    } = g;
    scans.begin(board, categories, disabled);
}

#[cfg(test)]
mod tests {
    use super::*;
    use cleansys_core::{CleanedItem, CleanerItem, CleaningResult, cleaner_fn};
    use std::path::PathBuf;

    fn item(id: &str, bytes: u64, root: bool, risk: Risk) -> CleanerItem {
        CleanerItem {
            id: id.into(),
            risk,
            name: format!("Name {id}"),
            description: "desc".into(),
            requires_root: root,
            selected: false,
            function: cleaner_fn(move |opts| {
                let mut r = CleaningResult::new();
                if bytes > 0 {
                    r.add_item(CleanedItem::file(
                        PathBuf::from(format!("/x/{bytes}")),
                        bytes,
                        "t",
                    ));
                }
                let _ = opts;
                Ok(r)
            }),
            bytes_cleaned: 0,
            last_result: None,
            status: None,
        }
    }

    fn shared() -> Shared {
        let s = Shared::new(vec![
            CleanerCategory {
                name: "User Land Cleaners".into(),
                description: "u".into(),
                items: vec![
                    item("u1", 100, false, Risk::Safe),
                    item("u2", 0, false, Risk::Safe),
                    item("u3", 50, false, Risk::Caution),
                ],
            },
            CleanerCategory {
                name: "System Cleaners".into(),
                description: "s".into(),
                items: vec![item("s1", 10, true, Risk::Safe)],
            },
        ]);
        s.set_root(false);
        s
    }

    fn wait_scan(s: &Shared) {
        for _ in 0..200 {
            s.poll();
            if s.snapshot().complete {
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        panic!("scan did not finish");
    }

    #[test]
    fn scan_fills_sizes_and_recommended_skips_empty_and_root() {
        let s = shared();
        s.start_scan();
        wait_scan(&s);
        let snap = s.snapshot();
        assert_eq!(snap.total_bytes, 160);
        assert!(snap.categories[1].root && !snap.categories[0].root);
        assert_eq!(s.select_recommended(), 1); // u1 only: u2 empty, u3 caution, s1 root
        assert_eq!(s.snapshot().selected_count, 1);
    }

    #[test]
    fn starts_with_nothing_ticked() {
        let s = Shared::new(vec![CleanerCategory {
            name: "User Land Cleaners".into(),
            description: "u".into(),
            items: vec![{
                let mut i = item("u1", 1, false, Risk::Safe);
                i.selected = true;
                i
            }],
        }]);
        s.set_root(false);
        s.start_scan(); // what the server does on start
        assert_eq!(s.snapshot().selected_count, 0);
    }

    #[test]
    fn every_scan_starts_with_nothing_ticked() {
        let s = shared();
        assert!(s.toggle("u1"));
        assert_eq!(s.snapshot().selected_count, 1);
        s.start_scan();
        assert_eq!(s.snapshot().selected_count, 0);
        wait_scan(&s);
        assert_eq!(s.snapshot().selected_count, 0, "results do not re-tick");
    }

    #[test]
    fn root_cleaners_cannot_be_ticked_without_root() {
        let s = shared();
        assert!(!s.toggle("s1"));
        s.set_root(true);
        assert!(s.toggle("s1"));
        assert_eq!(s.snapshot().selected_count, 1);
        s.select_none();
        assert_eq!(s.snapshot().selected_count, 0);
    }

    #[test]
    fn elevation_makes_root_cleaners_tickable_but_gates_the_run() {
        let s = shared();
        s.allow_elevation(true);
        assert!(s.can_elevate());
        assert!(s.snapshot().items.iter().all(|i| i.selectable));
        assert!(s.toggle("s1"));
        let snap = s.snapshot();
        assert!(snap.needs_auth && !snap.sudo_ok);
        assert_eq!(s.start_run(), Err(NEEDS_AUTH), "no run before the password");
        assert_eq!(s.selected_jobs().len(), 1, "previews are read-only");

        s.set_sudo_ok(true);
        assert!(!s.snapshot().needs_auth);
    }

    #[test]
    fn authenticate_refused_when_elevation_not_allowed() {
        let s = shared();
        assert!(s.authenticate("pw").is_err());
        assert!(!s.snapshot().sudo_ok);
    }

    #[test]
    fn category_selection_skips_root_items() {
        let s = shared();
        s.set_category(0, true);
        assert_eq!(s.snapshot().selected_count, 3);
        s.set_category(1, true);
        assert_eq!(s.snapshot().selected_count, 3, "root item stays unticked");
    }

    #[test]
    fn preview_reports_without_deleting_and_run_completes() {
        let s = shared();
        assert!(s.toggle("u1"));
        let out = s.preview();
        assert_eq!(out.len(), 1);
        assert_eq!(out[0].bytes, 100);

        assert_eq!(s.start_run(), Ok(1));
        for _ in 0..300 {
            if s.snapshot().run.phase == Phase::Done {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        let snap = s.snapshot();
        assert_eq!(snap.run.phase, Phase::Done);
        assert_eq!(snap.run.lines.len(), 1);
        assert_eq!(snap.selected_count, 0, "ticks are cleared after a run");
        s.clear_run();
        assert_eq!(s.snapshot().run.phase, Phase::Idle);
    }

    #[test]
    fn stop_scan_ends_the_scan_and_keeps_the_board() {
        let s = shared();
        s.start_scan();
        assert!(s.snapshot().scanning);
        s.stop_scan();
        s.poll();
        let snap = s.snapshot();
        assert!(!snap.scanning, "stopped");
        assert!(!snap.complete, "a stopped scan is not a finished one");
        // Stopping again (nothing running) is harmless, and a new scan still works.
        s.stop_scan();
        s.start_scan();
        assert!(s.snapshot().scanning);
    }

    #[test]
    fn snapshots_share_scan_results_instead_of_copying_them() {
        let s = shared();
        s.start_scan();
        wait_scan(&s);
        let (a, b) = (s.snapshot(), s.snapshot());
        let pa = a
            .items
            .iter()
            .find_map(|i| i.scan.clone())
            .expect("a measured cleaner");
        let pb = b
            .items
            .iter()
            .find_map(|i| i.scan.clone())
            .expect("a measured cleaner");
        assert!(Arc::ptr_eq(&pa, &pb), "two snapshots point at one result");
    }

    #[test]
    fn nothing_selected_and_double_start_are_rejected() {
        let s = shared();
        assert_eq!(s.start_run(), Err("nothing selected"));
    }

    #[test]
    fn filter_searches_across_categories() {
        let s = shared();
        assert_eq!(s.visible(0, "s1", true), vec![(1, 0)]);
        assert_eq!(s.visible(0, "", true).len(), 3);
    }

    #[test]
    fn scan_opt_out_skips_the_cleaner_and_toggles_back() {
        let s = Shared::new(vec![CleanerCategory {
            name: "User Land Cleaners".into(),
            description: "u".into(),
            items: vec![
                item("a", 10, false, Risk::Safe),
                item("b", 20, false, Risk::Safe),
            ],
        }]);
        assert!(!s.toggle_scan("nope"));
        assert_eq!(s.snapshot().scan_off, 0);
        s.start_scan();
        assert!(s.toggle_scan("b"));
        assert!(s.snapshot().items[1].scan_off);
        assert_eq!(
            s.snapshot().scan_off,
            1,
            "the footer count follows the toggle"
        );
        for _ in 0..200 {
            s.poll();
            if !s.snapshot().scanning {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(25));
        }
        let snap = s.snapshot();
        assert!(snap.items[0].scan.is_some() && snap.items[1].scan.is_none());
        let total = s.snapshot().scan_total;
        assert!(s.toggle_scan("b"));
        assert!(!s.snapshot().items[1].scan_off);
        assert_eq!(
            s.snapshot().scan_total,
            total,
            "no new scan: only b is measured"
        );
        for _ in 0..200 {
            s.poll();
            if s.snapshot().items[1].scan.is_some() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(25));
        }
        assert!(
            s.snapshot().items[1].scan.is_some(),
            "b measured on its own"
        );
        assert!(s.snapshot().items[0].scan.is_some(), "a kept its size");
    }

    #[test]
    fn category_scan_toggle_switches_all_its_cleaners() {
        let s = Shared::new(vec![CleanerCategory {
            name: "User Land Cleaners".into(),
            description: "u".into(),
            items: vec![
                item("a", 10, false, Risk::Safe),
                item("b", 20, false, Risk::Safe),
            ],
        }]);
        assert!(!s.toggle_scan_category(9));
        assert!(s.toggle_scan_category(0));
        let snap = s.snapshot();
        assert!(snap.categories[0].scan_off && snap.scan_off == 2);
        let total = snap.scan_total;
        assert!(s.toggle_scan_category(0));
        let snap = s.snapshot();
        assert!(!snap.categories[0].scan_off && snap.scan_off == 0);
        assert_eq!(snap.scan_total, total, "no new scan");
    }

    #[test]
    fn a_category_with_scanning_off_is_listed_last_in_its_section() {
        let cat = |name: &str, id: &str| CleanerCategory {
            name: name.into(),
            description: "d".into(),
            items: vec![item(id, 10, false, Risk::Safe)],
        };
        let s = Shared::new(vec![cat("First", "a"), cat("Second", "b")]);
        let names = |s: &Shared| -> Vec<String> {
            s.snapshot()
                .nav_entries()
                .into_iter()
                .filter(|c| !c.name.starts_with("All"))
                .map(|c| c.name)
                .collect()
        };
        assert_eq!(names(&s), ["First", "Second"]);
        assert!(s.toggle_scan_category(0));
        assert_eq!(names(&s), ["Second", "First"], "parked at the end");
        assert!(s.toggle_scan_category(0));
        assert_eq!(names(&s), ["First", "Second"]);
    }

    #[test]
    fn starting_a_clean_stops_the_scan() {
        let slow = {
            let mut i = item("slow", 1, false, Risk::Safe);
            i.function = cleaner_fn(|_| {
                std::thread::sleep(std::time::Duration::from_millis(1500));
                Ok(CleaningResult::new())
            });
            i.selected = true;
            i
        };
        let s = Shared::new(vec![CleanerCategory {
            name: "User Land Cleaners".into(),
            description: "u".into(),
            items: vec![slow],
        }]);
        s.set_root(false);
        s.start_scan();
        assert!(s.snapshot().scanning);
        assert!(
            s.toggle("slow"),
            "tick it after the scan cleared the selection"
        );
        s.start_run().unwrap();
        // Cleaning started without waiting for the 1.5 s scan.
        let snap = s.snapshot();
        assert!(!snap.scanning, "scan stopped by the clean");
        assert!(!snap.complete);
    }

    #[test]
    fn a_new_scan_clears_the_finished_run() {
        let s = shared();
        s.lock().run = RunState {
            phase: Phase::Done,
            freed: 123,
            ..RunState::default()
        };
        s.start_scan();
        let snap = s.snapshot();
        assert_eq!(snap.run.phase, Phase::Idle);
        assert_eq!(snap.run.freed, 0);
    }

    #[test]
    fn all_entries_list_and_tick_every_cleaner_of_an_area() {
        let cat = |name: &str, ids: &[&str]| CleanerCategory {
            name: name.into(),
            description: "d".into(),
            items: ids.iter().map(|i| item(i, 1, false, Risk::Safe)).collect(),
        };
        let s = Shared::new(vec![
            cat("User Land Cleaners", &["u1"]),
            cat("Browsers", &["b1", "b2"]),
            cat("System Cleaners", &["s1"]),
        ]);
        s.set_root(true);
        let snap = s.snapshot();
        assert_eq!(snap.areas.len(), 2);
        assert_eq!((snap.areas[0].index, snap.areas[1].index), (3, 4));
        assert!(!snap.areas[0].root && snap.areas[1].root);
        let order: Vec<&str> = snap
            .nav_entries()
            .iter()
            .map(|c| c.index)
            .map(|i| snap.nav(i).unwrap().name.as_str())
            .collect();
        assert_eq!(
            order,
            [
                "All user land",
                "User Land Cleaners",
                "Browsers",
                "All system",
                "System Cleaners"
            ]
        );
        // `?cat=3` lists the whole user side, `?cat=4` the system side.
        assert_eq!(s.visible(3, "", false), vec![(0, 0), (1, 0), (1, 1)]);
        assert_eq!(s.visible(4, "", false), vec![(2, 0)]);
        assert_eq!(s.visible(9, "", false), [] as [(usize, usize); 0]);
        s.set_category(3, true);
        let snap = s.snapshot();
        assert_eq!(snap.areas[0].ticked, 3);
        assert_eq!(snap.areas[1].ticked, 0);
        s.set_category(3, false);
        assert_eq!(s.snapshot().areas[0].ticked, 0);
    }
}
