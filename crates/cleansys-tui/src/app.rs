use anyhow::Result;
use crossterm::event::{KeyCode, KeyEvent, KeyEventKind, KeyModifiers};
use crossterm::terminal;
use ratatui::widgets::ListState;
use std::time::Instant;

use crate::components::password_prompt::PasswordPrompt;
use cleansys_core::{CleanerCategory, CleanerFn, Scope, Status, check_root, format_size};

/// One line of the schedule list: a saved schedule, what it is doing, and its last run.
pub use cleansys_core::engine::schedule::Row as ScheduleRow;

/// One editable row of the schedule overlay.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ScheduleField {
    Frequency,
    /// Interval for "every N minutes" schedules.
    Interval,
    Hour,
    Minute,
    /// Weekday (weekly) or day of month (monthly).
    Day,
    Scope,
    /// Linux only: systemd timer vs crontab.
    Backend,
}

/// Tabs of the Settings / About overlay.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InfoTab {
    Settings,
    About,
}

/// One selectable row of the Settings tab.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SettingsRow {
    IdleDays,
    ScanDepth,
    DetectApps,
    HideEmpty,
    Confirm,
    Root(usize),
    AddRoot,
    DeepRoot(usize),
    AddDeepRoot,
    Exclude(usize),
    AddExclude,
}

/// What a text entry in the Settings tab is for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InputKind {
    Root,
    DeepRoot,
    Exclude,
}

/// A text field being edited in the Settings tab.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SettingsInput {
    pub kind: InputKind,
    pub text: String,
}

/// Outcome of the last finished clean, shown under the cleaner list (like the GUI's
/// "✓ Freed X" headline and the web UI's "Done" summary).
#[derive(Debug, Clone, Default)]
pub struct RunSummary {
    /// Bytes freed.
    pub freed: u64,
    /// Cleaners that ran (including ones that found nothing).
    pub ok: usize,
    /// Cleaners that failed or were cancelled.
    pub failed: usize,
    /// Wall-clock time of the run.
    pub elapsed: String,
    /// The run was cancelled before finishing.
    pub cancelled: bool,
}

/// Cap on activity-log lines kept in memory.
const MAX_LOG_LINES: usize = 500;

/// Type alias for pending operations: (`category_index`, `item_index`, name, function, `requires_root`)
pub type PendingOperation = (usize, usize, String, CleanerFn, bool);

// `Status`, `CleanerItem`, and `CleanerCategory` now live in `cleansys-core`
// so the TUI and GUI front-ends share the exact same domain model.

/// Which main-screen pane the arrow keys act on (`Tab` / `Shift+Tab` cycle them).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Focus {
    /// Category list: ↑/↓ switch category. Focused on start.
    #[default]
    Categories,
    /// Cleaner list: ↑/↓ move, → opens the details.
    Items,
    /// Activity log: ↑/↓ scroll.
    Activity,
}

/// What a background preview delivers: each cleaner's name and result (or why it failed).
type PreviewResults = Vec<(
    String,
    std::result::Result<cleansys_core::CleaningResult, String>,
)>;

#[derive(Debug)]
pub struct App {
    pub categories: Vec<CleanerCategory>,
    pub category_index: usize,
    pub item_list_state: ListState,
    /// Render-side list state (rows of an expanded cleaner are interleaved, so its
    /// selection index differs from `item_list_state`); keeps the scroll offset.
    pub list_view_state: ListState,
    /// Cleaner whose per-path details are expanded: `(category, item)`.
    pub expanded: Option<(usize, usize)>,
    /// Highlighted entry inside the expanded details (`Some` = details have focus).
    pub entry_cursor: Option<usize>,
    /// Idle-day threshold for project build output (shown/adjusted with `[` `]`).
    pub min_age_days: u64,
    /// Working copy of the engine settings edited in the Settings tab.
    pub engine_cfg: cleansys_core::engine::EngineConfig,
    /// Write settings to disk when they change. Off by default so tests and embedders
    /// never touch the user's real config; `main` turns it on.
    pub persist: bool,
    /// Whether the Settings / About overlay is open, and which tab.
    pub info_open: bool,
    pub info_tab: InfoTab,
    /// Highlighted row in the Settings tab (index into [`App::settings_rows`]).
    pub settings_cursor: usize,
    /// Highlighted row in the About tab.
    pub about_cursor: usize,
    /// Render-side list state of the overlay (keeps the scroll offset).
    pub list_info_state: ListState,
    /// Text field being edited in the Settings tab, if any.
    pub settings_input: Option<SettingsInput>,
    /// Feedback line in the overlay (errors, confirmations).
    pub settings_message: String,
    pub is_root: bool,
    pub is_running: bool,
    pub operation_start_time: Option<Instant>,
    pub operation_end_time: Option<Instant>,
    /// Bytes freed so far by the current / last run.
    pub total_bytes_cleaned: u64,
    pub show_help: bool,
    /// First visible line of the help screen.
    pub help_scroll: u16,
    /// Index of the active theme in [`crate::theme::entries`] (derived while following the system).
    pub theme_index: usize,
    /// Follow the OS light/dark setting instead of a fixed preset.
    pub follow_system: bool,
    /// Colours of the active theme (what every view reads).
    pub theme: std::sync::Arc<tui_nuances::Theme>,
    /// Whether the theme picker popup is open.
    pub theme_picker_open: bool,
    /// Last time the OS appearance was polled (while following the system).
    pub last_system_check: Instant,
    pub animation_frame: usize,
    /// Free-running animation counter (one step per ~100 ms): drives the spinner and the
    /// highlight that sweeps along progress bars.
    pub anim_tick: u32,
    pub last_frame_time: Instant,
    pub terminal_width: u16,
    pub terminal_height: u16,
    /// Worker running the current clean (None when idle).
    pub run: Option<crate::run::RunHandle>,
    /// Cleaners in the current / last run, and how many have finished.
    pub run_total: usize,
    pub run_done: usize,
    /// Name of the cleaner being run right now.
    pub run_current: Option<String>,
    /// Summary of the last finished run (shown under the list until dismissed).
    pub run_summary: Option<RunSummary>,
    /// Whether the activity log panel is open (`L`).
    pub show_log: bool,
    /// Pane the arrow keys act on.
    pub focus: Focus,
    /// Activity log scroll: lines above the newest one (`0` = follow the tail).
    pub log_scroll: usize,
    /// Side panel with the live options (`O`).
    pub options_open: bool,
    /// Activity log lines (most recent last, capped).
    pub operation_logs: Vec<String>,
    /// One-line notice shown under the list (cleared on the next key).
    pub notice: Option<String>,
    /// Ask for confirmation before running (`y` toggles).
    pub confirmation_mode: bool,
    pub password_prompt: PasswordPrompt,
    pub needs_sudo: bool,
    pub pending_operations: Vec<PendingOperation>,
    /// Whether the "confirm this run" overlay is currently shown, awaiting
    /// a yes/no answer before `pending_operations` actually executes.
    pub awaiting_run_confirmation: bool,
    /// Whether the preview (dry-run) results overlay is currently shown.
    pub preview_open: bool,
    /// Results of the most recent preview run: `(cleaner_name, result)`.
    pub preview_results: Vec<(String, cleansys_core::CleaningResult)>,
    /// A preview is being measured in the background (results land in `preview_results`).
    pub previewing: bool,
    /// Where the background preview delivers its results.
    preview_rx: Option<std::sync::mpsc::Receiver<PreviewResults>>,
    /// Whether the "needs Administrator" notice is shown (Windows only;
    /// there is no interactive sudo-password flow there).
    pub needs_admin_notice: bool,
    /// Selected cleaners staged while `awaiting_run_confirmation` is true.
    pub pending_run_selection: Vec<PendingOperation>,
    /// Background scan results (sizes per cleaner/category).
    pub board: cleansys_core::ScanBoard,
    /// The running scan and single-cleaner measurements (drained by [`App::poll_scan`]).
    pub scan_jobs: cleansys_core::ScanJobs,
    /// Ids of cleaners the user opted out of scanning (saved in the settings).
    pub disabled_cleaners: Vec<String>,
    /// Hide cleaners that were scanned and have nothing to clean.
    pub hide_empty: bool,
    /// Offer a cleaner per installed app's cache (applies from the next start).
    pub detect_apps: bool,
    /// Live filter text for the cleaner list ("" = none).
    pub filter: String,
    /// Whether keystrokes currently go to the filter box.
    pub filter_active: bool,
    /// Graphical system dashboard overlay (`D`).
    pub dashboard_open: bool,
    /// The disk-usage browser (`U`), when open.
    pub usage: Option<crate::usage_view::UsageView>,
    /// The machines of the fleet (`M`), when open.
    pub machines: Option<cleansys_fleet::panel::Panel>,
    /// The last [`cleansys_fleet::panel::Panel::generation`] drawn.
    machines_seen: u64,
    /// Graphical per-cleaner detail overlay (`v`).
    pub detail_open: bool,
    /// Graphical clean report overlay (opens when a run finishes, `P` reopens).
    pub report_open: bool,
    /// Bytes the current / last run was expected to free (selected cleaners, per the scan).
    pub run_planned: u64,
    /// Disk usage when the current / last run started.
    pub disk_before: Option<cleansys_core::utils::DiskUsage>,
    /// Whether the schedule (automatic cleaning) overlay is open.
    pub schedule_open: bool,
    /// `true` while editing one schedule; `false` while showing the list of all of them.
    pub schedule_editing: bool,
    /// All saved schedules (list view).
    pub schedule_rows: Vec<ScheduleRow>,
    /// Highlighted row of the list.
    pub schedule_selected: usize,
    /// The next `d` deletes the highlighted schedule (a first `d` arms it).
    pub schedule_confirm_delete: bool,
    /// The schedule being edited in the overlay.
    pub schedule_draft: cleansys_core::engine::schedule::Schedule,
    /// Index into [`App::schedule_fields`] of the highlighted row.
    pub schedule_field: usize,
    /// Feedback line shown at the bottom of the overlay.
    pub schedule_message: String,
    /// Backend name when a job is installed ("launchd", "cron", ...).
    pub schedule_installed: Option<String>,
    /// Result of the most recent automatic run, if any.
    pub schedule_last_run: Option<cleansys_core::engine::schedule::LastRun>,
}

impl Default for App {
    fn default() -> Self {
        Self::new()
    }
}

impl App {
    pub fn new() -> Self {
        // Get initial terminal size
        let (width, height) = terminal::size().unwrap_or((80, 24));

        let mut app = App {
            categories: Vec::new(),
            category_index: 0,
            item_list_state: ListState::default(),
            list_view_state: ListState::default(),
            expanded: None,
            entry_cursor: None,
            min_age_days: cleansys_core::engine::EngineConfig::load().min_age_days,
            engine_cfg: cleansys_core::engine::EngineConfig::load(),
            persist: false,
            info_open: false,
            info_tab: InfoTab::Settings,
            settings_cursor: 0,
            about_cursor: 0,
            list_info_state: ListState::default(),
            settings_input: None,
            settings_message: String::new(),
            is_root: check_root(),
            is_running: false,
            operation_start_time: None,
            operation_end_time: None,
            total_bytes_cleaned: 0,
            show_help: false,
            help_scroll: 0,
            theme_index: 0,
            follow_system: false,
            theme: crate::theme::by_index(0),
            theme_picker_open: false,
            last_system_check: Instant::now(),
            animation_frame: 0,
            anim_tick: 0,
            last_frame_time: Instant::now(),
            terminal_width: width,
            terminal_height: height,
            run: None,
            run_total: 0,
            run_done: 0,
            run_current: None,
            run_summary: None,
            show_log: false,
            focus: Focus::Categories,
            log_scroll: 0,
            options_open: false,
            operation_logs: Vec::new(),
            notice: None,
            confirmation_mode: true,
            password_prompt: PasswordPrompt::new(),
            needs_sudo: false,
            pending_operations: Vec::new(),
            awaiting_run_confirmation: false,
            preview_open: false,
            preview_results: Vec::new(),
            previewing: false,
            preview_rx: None,
            needs_admin_notice: false,
            pending_run_selection: Vec::new(),
            board: cleansys_core::ScanBoard::default(),
            scan_jobs: cleansys_core::ScanJobs::default(),
            disabled_cleaners: Vec::new(),
            hide_empty: true,
            detect_apps: true,
            filter: String::new(),
            filter_active: false,
            dashboard_open: false,
            usage: None,
            machines: None,
            machines_seen: 0,
            detail_open: false,
            report_open: false,
            run_planned: 0,
            disk_before: None,
            schedule_open: false,
            schedule_draft: cleansys_core::engine::schedule::Schedule::default(),
            schedule_field: 0,
            schedule_message: String::new(),
            schedule_editing: false,
            schedule_rows: Vec::new(),
            schedule_selected: 0,
            schedule_confirm_delete: false,
            schedule_installed: None,
            schedule_last_run: None,
        };
        app.item_list_state.select(Some(0));

        app
    }

    // ── scanning, filtering, list navigation ──────────────────────────

    /// Start measuring every cleaner the user did not opt out of, in the background
    /// (read-only). A scan already running is replaced: its results are stale.
    /// Every scan starts with nothing ticked, so the user picks from the fresh sizes.
    pub fn start_scan(&mut self) {
        // A new scan clears the "freed" info of the previous clean.
        if !self.is_running {
            self.run_summary = None;
            self.total_bytes_cleaned = 0;
            for category in &mut self.categories {
                for item in &mut category.items {
                    item.bytes_cleaned = 0;
                    item.status = None;
                }
            }
        }
        self.begin_scan();
    }

    /// Start the scan without clearing the last clean's result (used right after a clean).
    fn begin_scan(&mut self) {
        self.collapse_details();
        self.scan_jobs.begin(
            &mut self.board,
            &mut self.categories,
            &self.disabled_cleaners,
        );
    }

    /// The category the highlighted cleaner belongs to (or the open category).
    fn current_category(&self) -> Option<usize> {
        match self.scope() {
            Some(Scope::Category(ci)) => Some(ci),
            _ => self.current_item().map(|(ci, _)| ci),
        }
    }

    /// Switch scanning on or off for the whole category of the highlighted cleaner
    /// (off when any of its cleaners is scanned), remember it and re-measure.
    pub fn toggle_scan_category(&mut self) {
        let Some(ci) = self.current_category() else {
            return;
        };
        let name = self.categories[ci].name.clone();
        let ids: Vec<String> = self.categories[ci]
            .items
            .iter()
            .map(|i| i.id.clone())
            .collect();
        let enable = ids.iter().all(|id| self.disabled_cleaners.contains(id));
        self.disabled_cleaners.retain(|d| !ids.contains(d));
        if !enable {
            self.disabled_cleaners.extend(ids.iter().cloned());
        }
        if self.persist
            && let Err(e) =
                cleansys_core::update_settings(|s| s.set_category_scan(&name, enable, &ids))
        {
            self.log(format!("✗ Could not save preferences: {e}"));
        }
        self.set_notice(format!(
            "{name}: scan {}",
            if enable { "on" } else { "off" }
        ));
        let cleaners: Vec<(usize, usize)> = (0..ids.len()).map(|ii| (ci, ii)).collect();
        // The category may move (switched-off ones go to the end of their section): keep
        // the cursor on it.
        let at = self.scopes().get(self.category_index).copied();
        self.apply_scan_switch(&cleaners, enable);
        if let Some(at) = at
            && let Some(pos) = self.scopes().iter().position(|s| *s == at)
        {
            self.category_index = pos;
        }
    }

    /// Switch scanning on/off for `cleaners` without a new scan: switched-off ones drop
    /// their size and move to the end of the list; switched-on ones are measured alone.
    fn apply_scan_switch(&mut self, cleaners: &[(usize, usize)], on: bool) {
        if !on && self.expanded.is_some_and(|e| cleaners.contains(&e)) {
            self.collapse_details();
        }
        // While a clean runs, everything is measured again when it ends.
        let measure = !self.is_running;
        self.scan_jobs
            .switch(&mut self.board, &mut self.categories, cleaners, on, measure);
    }

    /// Stop the running scan (if any) and keep what it measured so far, so a clean can
    /// start right away without waiting for the slow cleaners.
    pub fn stop_scan(&mut self) {
        self.scan_jobs.stop(&mut self.board);
    }

    /// Opt the highlighted cleaner in or out of scanning, remember it and re-measure.
    pub fn toggle_scan_enabled(&mut self) {
        let Some((ci, ii)) = self.current_item() else {
            return;
        };
        let id = self.categories[ci].items[ii].id.clone();
        let enabled = self.disabled_cleaners.contains(&id);
        if enabled {
            self.disabled_cleaners.retain(|d| d != &id);
        } else {
            self.disabled_cleaners.push(id.clone());
        }
        if self.persist
            && let Err(e) = cleansys_core::update_settings(|s| s.set_scan_enabled(&id, enabled))
        {
            self.log(format!("✗ Could not save preferences: {e}"));
        }
        let name = self.categories[ci].items[ii].name.clone();
        self.set_notice(format!(
            "{name}: scan {}",
            if enabled { "on" } else { "off" }
        ));
        self.apply_scan_switch(&[(ci, ii)], enabled);
        // It moved (switched-off cleaners sort last): keep the cursor on it.
        if let Some(pos) = self.view_items().iter().position(|&p| p == (ci, ii)) {
            self.item_list_state.select(Some(pos));
        }
    }

    /// Drain finished scan results (call every tick). Returns `true` if
    /// anything changed.
    pub fn poll_scan(&mut self) -> bool {
        let mut changed = false;
        if let Some(u) = self.usage.as_mut() {
            changed |= u.poll();
        }
        let drained = self.scan_jobs.drain(&mut self.board, &self.categories);
        changed |= drained.changed;
        if drained.finished {
            self.ensure_category_visible();
        }
        changed
    }

    // ── details (per-path) view ────────────────────────────────────────

    /// Per-path entries of the expanded cleaner.
    pub fn expanded_entries(&self) -> &[cleansys_core::ScanEntry] {
        self.expanded
            .and_then(|(c, i)| self.board.get(c, i))
            .map_or(&[], |s| s.entries.as_slice())
    }

    /// Expand the highlighted cleaner's paths and move focus into them.
    pub fn expand_current(&mut self) {
        let Some((c, i)) = self.current_item() else {
            return;
        };
        if self.board.get(c, i).is_some_and(|s| !s.entries.is_empty()) {
            self.expanded = Some((c, i));
            // Row 0 is the "All" row; paths follow at 1..=n.
            self.entry_cursor = Some(0);
        }
    }

    pub fn collapse_details(&mut self) {
        self.expanded = None;
        self.entry_cursor = None;
    }

    pub fn entry_next(&mut self) {
        let n = self.expanded_entries().len();
        if let (Some(cur), true) = (self.entry_cursor, n > 0) {
            self.entry_cursor = Some((cur + 1).min(n));
        }
    }

    pub fn entry_previous(&mut self) {
        if let Some(cur) = self.entry_cursor {
            self.entry_cursor = Some(cur.saturating_sub(1));
        }
    }

    /// Tick state of the expanded cleaner's skippable paths: `(ticked, total)`.
    #[must_use]
    pub fn entry_tick_counts(&self) -> (usize, usize) {
        let skippable = self.expanded_entries().iter().filter(|e| e.skippable);
        let total = skippable.clone().count();
        let ticked = skippable
            .filter(|e| self.board.entry_selected(&e.path))
            .count();
        (ticked, total)
    }

    /// Tick/untick the highlighted row: the "All" row (cursor 0) flips every path
    /// (all ticked → none, otherwise all); a path row flips just that path
    /// (no-op for paths that can't be skipped).
    pub fn entry_toggle(&mut self) {
        let Some(cur) = self.entry_cursor else { return };
        if cur == 0 {
            let (ticked, total) = self.entry_tick_counts();
            self.entry_set_all(ticked < total);
            return;
        }
        let target = self
            .expanded_entries()
            .get(cur - 1)
            .filter(|e| e.skippable)
            .map(|e| e.path.clone());
        if let Some(path) = target {
            self.board.toggle_entry(&path);
            self.sync_parent_selection();
        }
    }

    /// Keep the expanded cleaner's checkbox in step with its path ticks: ticking any
    /// path selects the cleaner, unticking every path deselects it.
    fn sync_parent_selection(&mut self) {
        if let Some((c, i)) = self.expanded {
            self.board.sync_item_to_entries(&mut self.categories, c, i);
        }
    }

    /// Tick/untick every path of the expanded cleaner.
    pub fn entry_set_all(&mut self, on: bool) {
        if let Some((c, i)) = self.expanded {
            self.board.set_item_entries(c, i, on);
            self.sync_parent_selection();
        }
    }

    /// Step the idle-day threshold (`[` = fewer days, `]` = more), save it and re-measure.
    pub fn step_min_age(&mut self, step: i32) {
        if self.is_running {
            return;
        }
        let next = cleansys_core::engine::config::step_min_age(self.engine_cfg.min_age_days, step);
        if next == self.engine_cfg.min_age_days {
            return;
        }
        self.min_age_days = next;
        self.engine_cfg.min_age_days = next;
        if self.save_engine() {
            self.start_scan();
        }
    }

    /// Persist the working engine settings (no-op unless [`App::persist`]). `false` = failed.
    fn save_engine(&mut self) -> bool {
        if !self.persist {
            return true;
        }
        // Edit on top of what is on disk so a change made elsewhere (CLI, GUI) is not lost.
        let mine = self.engine_cfg.clone();
        // Roots the environment overrides for this session are not the user's settings.
        let (scan_env, deep_env) = cleansys_core::engine::EngineConfig::env_overrides();
        match cleansys_core::engine::EngineConfig::update(|c| {
            if !scan_env {
                c.scan_roots = mine.scan_roots;
            }
            c.max_depth = mine.max_depth;
            c.min_age_days = mine.min_age_days;
            c.exclude = mine.exclude;
            if !deep_env {
                c.deep_roots = mine.deep_roots;
            }
        }) {
            Ok(()) => true,
            Err(e) => {
                self.settings_message = format!("Could not save: {e}");
                self.log(format!("✗ Could not save settings: {e}"));
                false
            }
        }
    }

    /// Persist the UI preferences (no-op unless [`App::persist`]).
    fn save_prefs(&mut self) {
        if !self.persist {
            return;
        }
        let (hide, confirm) = (self.hide_empty, self.confirmation_mode);
        if let Err(e) = cleansys_core::update_settings(|s| {
            s.hide_empty = Some(hide);
            s.confirm_before_run = Some(confirm);
        }) {
            self.log(format!("✗ Could not save preferences: {e}"));
        }
    }

    fn apply_theme_index(&mut self, index: usize) {
        self.theme_index = index.min(crate::theme::count() - 1);
        self.theme = crate::theme::by_index(self.theme_index);
    }

    /// Pick preset `index` (stops following the system) and remember it.
    pub fn set_theme(&mut self, index: usize) {
        self.follow_system = false;
        self.apply_theme_index(index);
        self.save_theme();
    }

    /// Follow the OS light/dark setting and remember that.
    pub fn set_follow_system(&mut self) {
        self.follow_system = true;
        self.apply_theme_index(crate::theme::index_of_core(
            cleansys_core::current_system_theme_index(),
        ));
        self.save_theme();
    }

    /// Position of the active choice in the picker (`0` = System).
    pub fn picker_index(&self) -> usize {
        if self.follow_system {
            0
        } else {
            self.theme_index + 1
        }
    }

    /// Select picker entry `i` (`0` = System, `n + 1` = preset `n`).
    pub fn select_picker(&mut self, i: usize) {
        let i = i.min(crate::theme::picker_len() - 1);
        if i == 0 {
            self.set_follow_system();
        } else {
            self.set_theme(i - 1);
        }
    }

    /// Move `delta` entries through the picker, wrapping.
    pub fn cycle_theme(&mut self, delta: isize) {
        let n = crate::theme::picker_len() as isize;
        let next = (self.picker_index() as isize + delta).rem_euclid(n) as usize;
        self.select_picker(next);
    }

    /// Re-read the OS appearance (throttled) while following the system.
    /// Follow an OS light/dark switch. Returns `true` when the theme changed. Cheap: the
    /// OS is asked off the UI thread (see `cleansys_core::system_dark_cached`).
    pub fn refresh_system_theme(&mut self) -> bool {
        if !self.follow_system || self.last_system_check.elapsed().as_secs() < 1 {
            return false;
        }
        self.last_system_check = Instant::now();
        let before = self.theme_index;
        self.apply_theme_index(crate::theme::index_of_core(
            cleansys_core::current_system_theme_index(),
        ));
        self.theme_index != before
    }

    /// Persist the theme choice (no-op unless [`App::persist`]).
    fn save_theme(&mut self) {
        if !self.persist {
            return;
        }
        let name = if self.follow_system {
            cleansys_core::SYSTEM_THEME_NAME.to_string()
        } else {
            crate::theme::name_for_save(self.theme_index)
        };
        if let Err(e) = cleansys_core::update_settings(|s| s.theme_name = Some(name)) {
            self.log(format!("✗ Could not save theme: {e}"));
        }
    }

    /// Apply saved UI preferences (called once at start-up).
    pub fn apply_settings(&mut self, s: &cleansys_core::Settings) {
        self.follow_system = s.follow_system_theme();
        self.apply_theme_index(if self.follow_system {
            crate::theme::index_of_core(s.theme_index())
        } else {
            crate::theme::index_for_settings(s)
        });
        self.hide_empty = s.hide_empty();
        self.confirmation_mode = s.confirm_before_run();
        self.disabled_cleaners = s.scan_off_ids(&self.categories);
        self.detect_apps = s.detect_app_caches();
    }

    // ── settings / about overlay ───────────────────────────────────────

    pub fn open_info(&mut self, tab: InfoTab) {
        self.engine_cfg = cleansys_core::engine::EngineConfig::load();
        self.min_age_days = self.engine_cfg.min_age_days;
        self.info_tab = tab;
        self.info_open = true;
        self.settings_input = None;
        self.settings_message.clear();
        self.settings_cursor = 0;
        self.about_cursor = 0;
    }

    pub fn close_info(&mut self) {
        self.info_open = false;
        self.settings_input = None;
    }

    pub fn switch_info_tab(&mut self) {
        self.info_tab = match self.info_tab {
            InfoTab::Settings => InfoTab::About,
            InfoTab::About => InfoTab::Settings,
        };
        self.settings_input = None;
        self.settings_message.clear();
    }

    /// Selectable rows of the Settings tab, in display order.
    pub fn settings_rows(&self) -> Vec<SettingsRow> {
        let mut rows = vec![
            SettingsRow::IdleDays,
            SettingsRow::ScanDepth,
            SettingsRow::DetectApps,
            SettingsRow::HideEmpty,
            SettingsRow::Confirm,
        ];
        rows.extend((0..self.engine_cfg.roots_for_editing().len()).map(SettingsRow::Root));
        rows.push(SettingsRow::AddRoot);
        rows.extend((0..self.engine_cfg.deep_roots_for_editing().len()).map(SettingsRow::DeepRoot));
        rows.push(SettingsRow::AddDeepRoot);
        rows.extend((0..self.engine_cfg.exclude.len()).map(SettingsRow::Exclude));
        rows.push(SettingsRow::AddExclude);
        rows
    }

    pub fn current_settings_row(&self) -> Option<SettingsRow> {
        self.settings_rows().get(self.settings_cursor).copied()
    }

    /// Move the highlight in the active tab.
    pub fn info_move(&mut self, delta: i32) {
        let len = match self.info_tab {
            InfoTab::Settings => self.settings_rows().len(),
            InfoTab::About => cleansys_core::appinfo::about_rows().len(),
        };
        if len == 0 {
            return;
        }
        let cursor = match self.info_tab {
            InfoTab::Settings => &mut self.settings_cursor,
            InfoTab::About => &mut self.about_cursor,
        };
        *cursor = (*cursor as i32 + delta).rem_euclid(len as i32) as usize;
    }

    /// ←/→ on the highlighted row: change a value.
    pub fn settings_adjust(&mut self, dir: i32) {
        match self.current_settings_row() {
            Some(SettingsRow::IdleDays) => self.step_min_age(dir),
            Some(SettingsRow::ScanDepth) => {
                if self.is_running {
                    return;
                }
                let next =
                    cleansys_core::engine::config::step_max_depth(self.engine_cfg.max_depth, dir);
                if next != self.engine_cfg.max_depth {
                    self.engine_cfg.max_depth = next;
                    if self.save_engine() {
                        self.start_scan();
                    }
                }
            }
            Some(SettingsRow::HideEmpty) => {
                self.toggle_hide_empty();
            }
            Some(SettingsRow::Confirm) => self.toggle_confirmation_mode(),
            Some(SettingsRow::DetectApps) => self.toggle_detect_apps(),
            _ => {}
        }
    }

    /// Space/Enter on the highlighted row: toggle a switch, or start typing a new entry.
    pub fn settings_activate(&mut self) {
        match self.current_settings_row() {
            Some(SettingsRow::HideEmpty) => self.toggle_hide_empty(),
            Some(SettingsRow::Confirm) => self.toggle_confirmation_mode(),
            Some(SettingsRow::DetectApps) => self.toggle_detect_apps(),
            Some(SettingsRow::AddRoot) => {
                self.settings_message.clear();
                self.settings_input = Some(SettingsInput {
                    kind: InputKind::Root,
                    text: String::new(),
                });
            }
            Some(SettingsRow::AddDeepRoot) => {
                self.settings_message.clear();
                self.settings_input = Some(SettingsInput {
                    kind: InputKind::DeepRoot,
                    text: String::new(),
                });
            }
            Some(SettingsRow::AddExclude) => {
                self.settings_message.clear();
                self.settings_input = Some(SettingsInput {
                    kind: InputKind::Exclude,
                    text: String::new(),
                });
            }
            _ => {}
        }
    }

    /// `d` / Delete on a folder or exclusion row.
    pub fn settings_remove(&mut self) {
        let row = self.current_settings_row();
        let result = match row {
            Some(SettingsRow::Root(i)) => self.engine_cfg.remove_scan_root(i),
            Some(SettingsRow::DeepRoot(i)) => self.engine_cfg.remove_deep_root(i),
            Some(SettingsRow::Exclude(i)) => self.engine_cfg.remove_exclude(i),
            _ => return,
        };
        match result {
            Ok(()) => {
                self.settings_message = "Removed.".into();
                self.settings_cursor = self.settings_cursor.min(self.settings_rows().len() - 1);
                if self.save_engine()
                    && matches!(row, Some(SettingsRow::Root(_) | SettingsRow::DeepRoot(_)))
                {
                    self.start_scan();
                }
            }
            Err(e) => self.settings_message = e,
        }
    }

    /// Keys while a text field is open.
    pub fn settings_input_key(&mut self, code: KeyCode) {
        let Some(input) = self.settings_input.as_mut() else {
            return;
        };
        match code {
            KeyCode::Esc => self.settings_input = None,
            KeyCode::Backspace => {
                input.text.pop();
            }
            KeyCode::Char(c) => input.text.push(c),
            KeyCode::Enter => {
                let (kind, text) = (input.kind, input.text.clone());
                let result = match kind {
                    InputKind::Root => self.engine_cfg.add_scan_root(&text),
                    InputKind::DeepRoot => self.engine_cfg.add_deep_root(&text),
                    InputKind::Exclude => self.engine_cfg.add_exclude(&text),
                };
                match result {
                    Ok(()) => {
                        self.settings_input = None;
                        self.settings_message = "Added.".into();
                        if self.save_engine() && kind != InputKind::Exclude {
                            self.start_scan();
                        }
                    }
                    Err(e) => self.settings_message = e,
                }
            }
            _ => {}
        }
    }

    /// The link on the highlighted About row, if it is one.
    pub fn about_selected_link(&self) -> Option<String> {
        cleansys_core::appinfo::about_rows()
            .get(self.about_cursor)
            .map(|(_, v)| v.clone())
            .filter(|v| cleansys_core::appinfo::is_link(v))
    }

    /// The category menu: an "All" entry per area, then its categories.
    pub fn scopes(&self) -> Vec<Scope> {
        cleansys_core::nav_scopes_with_off(&self.categories, |ci| {
            self.board.category_off(&self.categories, ci)
        })
    }

    /// The menu entry that is open (`category_index` is a position in [`Self::scopes`]).
    pub fn scope(&self) -> Option<Scope> {
        self.scopes().get(self.category_index).copied()
    }

    /// `(category, item)` pairs shown in the list right now.
    pub fn view_items(&self) -> Vec<(usize, usize)> {
        match self.scope() {
            Some(scope) => {
                self.board
                    .scope_items(&self.categories, scope, &self.filter, self.hide_empty)
            }
            None => Vec::new(),
        }
    }

    /// The highlighted cleaner, if any.
    pub fn current_item(&self) -> Option<(usize, usize)> {
        self.view_items()
            .get(self.item_list_state.selected()?)
            .copied()
    }

    /// Is menu entry `idx` worth showing (not empty once hidden-empty applies)?
    pub fn category_shown(&self, idx: usize) -> bool {
        self.scopes().get(idx).is_some_and(|s| {
            self.board
                .scope_visible(&self.categories, *s, self.hide_empty)
        })
    }

    /// If the active category got hidden (empty after a scan), move on.
    pub fn ensure_category_visible(&mut self) {
        if self.categories.is_empty() || self.category_shown(self.category_index) {
            return;
        }
        if let Some(first) = (0..self.scopes().len()).find(|i| self.category_shown(*i)) {
            self.category_index = first;
            self.item_list_state.select(Some(0));
        }
    }

    pub fn toggle_hide_empty(&mut self) {
        self.hide_empty = !self.hide_empty;
        self.ensure_category_visible();
        self.item_list_state.select(Some(0));
        self.save_prefs();
    }

    pub fn start_filter(&mut self) {
        self.filter_active = true;
    }

    pub fn clear_filter(&mut self) {
        self.filter.clear();
        self.filter_active = false;
        self.item_list_state.select(Some(0));
    }

    /// Key handling while the filter box has focus. Returns `true` if the key
    /// was consumed.
    pub fn handle_filter_key(&mut self, code: KeyCode) {
        match code {
            KeyCode::Esc => self.clear_filter(),
            KeyCode::Enter => self.filter_active = false,
            KeyCode::Backspace => {
                self.filter.pop();
                self.item_list_state.select(Some(0));
            }
            KeyCode::Down => self.next_item(),
            KeyCode::Up => self.previous_item(),
            KeyCode::Char(c) => {
                self.filter.push(c);
                self.item_list_state.select(Some(0));
            }
            _ => {}
        }
    }

    pub fn next_item(&mut self) {
        let len = self.view_items().len();
        if len == 0 {
            return;
        }
        let i = match self.item_list_state.selected() {
            Some(i) if i + 1 < len => i + 1,
            _ => 0,
        };
        self.item_list_state.select(Some(i));
    }

    pub fn previous_item(&mut self) {
        let len = self.view_items().len();
        if len == 0 {
            return;
        }
        let i = match self.item_list_state.selected() {
            Some(0) | None => len - 1,
            Some(i) => i - 1,
        };
        self.item_list_state.select(Some(i));
    }

    pub fn toggle_selected(&mut self) {
        // On the category list, Space ticks every cleaner in the category
        // (all ticked → untick all), not just the first one.
        if self.focus == Focus::Categories {
            let items = self.view_items();
            let all_on = !items.is_empty()
                && items
                    .iter()
                    .all(|&(c, i)| self.categories[c].items[i].selected);
            for (c, i) in items {
                self.categories[c].items[i].selected = !all_on;
            }
            self.board.sync_all_entries_to_items(&self.categories);
            return;
        }
        if let Some((ci, ii)) = self.current_item() {
            // Allow selection even for root items, will prompt for password later
            let item = &mut self.categories[ci].items[ii];
            item.selected = !item.selected;
            self.board.sync_entries_to_item(&self.categories, ci, ii);
        }
    }

    pub fn next_category(&mut self) {
        let n = self.scopes().len();
        for step in 1..=n {
            let cand = (self.category_index + step) % n;
            if self.category_shown(cand) {
                self.category_index = cand;
                break;
            }
        }
        self.item_list_state.select(Some(0));
    }

    pub fn previous_category(&mut self) {
        let n = self.scopes().len();
        for step in 1..=n {
            let cand = (self.category_index + n - step) % n;
            if self.category_shown(cand) {
                self.category_index = cand;
                break;
            }
        }
        self.item_list_state.select(Some(0));
    }

    /// Panes `Tab` cycles through, in order.
    fn focus_order(&self) -> Vec<Focus> {
        let mut v = vec![Focus::Categories, Focus::Items];
        if self.show_log {
            v.push(Focus::Activity);
        }
        v
    }

    /// Move the focus `step` panes along (`Tab` = 1, `Shift+Tab` = -1).
    pub fn cycle_focus(&mut self, step: isize) {
        let order = self.focus_order();
        let at = order.iter().position(|f| *f == self.focus).unwrap_or(1) as isize;
        self.focus = order[(at + step).rem_euclid(order.len() as isize) as usize];
    }

    /// Scroll the activity log by `lines` (positive = towards older lines).
    pub fn scroll_log(&mut self, lines: isize) {
        let max = self.operation_logs.len().saturating_sub(1);
        self.log_scroll = (self.log_scroll as isize + lines).clamp(0, max as isize) as usize;
    }

    /// ↑/↓ (`step` = ∓1) in whichever pane has the focus.
    fn move_focused(&mut self, step: isize) {
        match self.focus {
            Focus::Items => {
                if step > 0 {
                    self.next_item();
                } else {
                    self.previous_item();
                }
            }
            Focus::Categories => {
                if step > 0 {
                    self.next_category();
                } else {
                    self.previous_category();
                }
            }
            // Down = towards newer lines.
            Focus::Activity => self.scroll_log(-step),
        }
    }

    pub fn toggle_help(&mut self) {
        self.show_help = !self.show_help;
        self.help_scroll = 0;
    }

    /// Tick every cleaner currently listed (the category, or the filter hits).
    pub fn select_all(&mut self) {
        for (ci, ii) in self.view_items() {
            // Allow selection of all items, will handle root permissions later
            self.categories[ci].items[ii].selected = true;
        }
        self.board.sync_all_entries_to_items(&self.categories);
    }

    /// Untick every cleaner currently listed.
    pub fn deselect_all(&mut self) {
        for (ci, ii) in self.view_items() {
            self.categories[ci].items[ii].selected = false;
        }
        self.board.sync_all_entries_to_items(&self.categories);
    }

    /// Select every item across every category (not just the active tab).
    pub fn select_all_everywhere(&mut self) {
        cleansys_core::scope::set_all_selected(&mut self.categories, true, true);
        self.board.sync_all_entries_to_items(&self.categories);
    }

    /// Deselect every item across every category (not just the active tab).
    pub fn deselect_all_everywhere(&mut self) {
        cleansys_core::scope::set_all_selected(&mut self.categories, false, true);
        self.board.sync_all_entries_to_items(&self.categories);
    }

    /// Gather selected cleaners and either show the confirmation overlay
    /// (when `confirmation_mode` is on) or start execution immediately.
    pub fn request_run(&mut self) -> Result<()> {
        if self.is_running {
            self.set_notice("A clean is already running — q cancels it");
            return Ok(());
        }

        let has_selected = self
            .categories
            .iter()
            .any(|c| c.items.iter().any(|i| i.selected));

        if !has_selected {
            self.set_notice(
                "Nothing selected — tick cleaners first (Space, or r for recommended).",
            );
            return Ok(());
        }

        let mut selected_cleaners = Vec::new();
        for (cat_idx, category) in self.categories.iter().enumerate() {
            for (item_idx, item) in category.items.iter().enumerate() {
                if item.selected {
                    let name = item.name.clone();
                    let function = item.function.clone();
                    selected_cleaners.push((cat_idx, item_idx, name, function, item.requires_root));
                }
            }
        }

        if selected_cleaners.is_empty() {
            self.set_notice(
                "Nothing selected — tick cleaners first (Space, or r for recommended).",
            );
            return Ok(());
        }

        if self.confirmation_mode {
            self.pending_run_selection = selected_cleaners;
            self.awaiting_run_confirmation = true;
            Ok(())
        } else {
            self.begin_execution(selected_cleaners)
        }
    }

    /// User confirmed the run in the confirmation overlay.
    pub fn confirm_pending_run(&mut self) -> Result<()> {
        self.awaiting_run_confirmation = false;
        let selected_cleaners = std::mem::take(&mut self.pending_run_selection);
        self.begin_execution(selected_cleaners)
    }

    /// User cancelled the confirmation overlay.
    pub fn cancel_run_confirmation(&mut self) {
        self.awaiting_run_confirmation = false;
        self.pending_run_selection.clear();
    }

    /// Preview (dry-run) every selected cleaner in the background, side by side:
    /// measures real sizes/paths without deleting anything or invoking any mutating
    /// external command. The overlay opens when every result is in ([`Self::poll_preview`]).
    pub fn run_preview(&mut self) {
        if self.is_running || self.previewing {
            return;
        }

        let selected: Vec<(String, cleansys_core::CleanerFn)> = self
            .categories
            .iter()
            .flat_map(|c| c.items.iter())
            .filter(|i| i.selected)
            .map(|i| (i.name.clone(), i.function.clone()))
            .collect();

        if selected.is_empty() {
            self.set_notice(
                "Nothing selected — tick cleaners first (Space, or r for recommended).",
            );
            return;
        }

        self.preview_results.clear();
        self.previewing = true;
        self.set_notice(format!(
            "Previewing {} cleaner{}… (deletes nothing)",
            selected.len(),
            if selected.len() == 1 { "" } else { "s" }
        ));
        // Paths unticked in the details view are left out of the preview too.
        let skipped = self.board.skipped_paths();
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            cleansys_core::engine::skip::set_skipped(skipped);
            let out = cleansys_core::engine::headless::preview_parallel(
                selected,
                cleansys_core::RunOptions::preview().with_skips(),
            );
            cleansys_core::engine::skip::clear_skipped();
            let _ = tx.send(out);
        });
        self.preview_rx = Some(rx);
    }

    /// Pick up a finished preview and open its overlay. `true` if anything changed.
    pub fn poll_preview(&mut self) -> bool {
        let Some(rx) = &self.preview_rx else {
            return false;
        };
        let out = match rx.try_recv() {
            Ok(out) => out,
            Err(std::sync::mpsc::TryRecvError::Empty) => return false,
            Err(std::sync::mpsc::TryRecvError::Disconnected) => Vec::new(),
        };
        self.preview_rx = None;
        self.previewing = false;
        self.notice = None;
        for (name, r) in out {
            match r {
                Ok(result) => self.preview_results.push((name, result)),
                Err(e) => self.log(format!("! Preview failed for {name}: {e}")),
            }
        }
        self.preview_open = true;
        true
    }

    /// Tick exactly the recommended cleaners (safe, user-land unless root).
    /// Returns how many are now selected.
    pub fn select_recommended(&mut self) -> usize {
        self.board
            .select_recommended(&mut self.categories, self.is_root)
    }

    // ── schedule overlay ───────────────────────────────────────────────

    /// Open the schedule overlay: the list of schedules, or — when there are none yet —
    /// straight the editor for a new one.
    pub fn open_schedule(&mut self) {
        self.schedule_message.clear();
        self.schedule_confirm_delete = false;
        self.schedule_open = true;
        self.schedule_reload();
        if self.schedule_rows.is_empty() {
            self.schedule_new();
        } else {
            self.schedule_editing = false;
        }
    }

    pub fn close_schedule(&mut self) {
        self.schedule_open = false;
        self.schedule_editing = false;
        self.schedule_confirm_delete = false;
    }

    /// Re-read the saved schedules and what the OS says about each.
    pub fn schedule_reload(&mut self) {
        // Tests (persist = false) never read the developer's real schedules or OS jobs.
        if self.persist {
            self.schedule_rows = cleansys_core::engine::schedule::rows();
        }
        self.schedule_selected = self
            .schedule_selected
            .min(self.schedule_rows.len().saturating_sub(1));
    }

    pub fn schedule_select_next(&mut self) {
        self.schedule_confirm_delete = false;
        let n = self.schedule_rows.len();
        if n > 0 {
            self.schedule_selected = (self.schedule_selected + 1) % n;
        }
    }

    pub fn schedule_select_prev(&mut self) {
        self.schedule_confirm_delete = false;
        let n = self.schedule_rows.len();
        if n > 0 {
            self.schedule_selected = (self.schedule_selected + n - 1) % n;
        }
    }

    /// Edit the highlighted schedule.
    pub fn schedule_edit_selected(&mut self) {
        self.schedule_confirm_delete = false;
        let Some(row) = self.schedule_rows.get(self.schedule_selected) else {
            return;
        };
        self.schedule_draft = row.schedule.clone();
        self.schedule_installed = match row.state {
            cleansys_core::engine::schedule::State::Active(b) => Some(b.to_string()),
            _ => None,
        };
        self.schedule_last_run = row.last_run.clone();
        self.schedule_field = 0;
        self.schedule_message = "Change values and press Enter to save.".into();
        self.schedule_editing = true;
    }

    /// Start a new schedule (defaults, fresh id).
    pub fn schedule_new(&mut self) {
        self.schedule_confirm_delete = false;
        use cleansys_core::engine::schedule as sch;
        let existing: Vec<_> = self
            .schedule_rows
            .iter()
            .map(|r| r.schedule.clone())
            .collect();
        self.schedule_draft = sch::Schedule {
            id: sch::next_id(&existing),
            ..sch::Schedule::default()
        };
        self.schedule_installed = None;
        self.schedule_last_run = None;
        self.schedule_field = 0;
        self.schedule_message = "New schedule. Pick values and press Enter to enable.".into();
        self.schedule_editing = true;
    }

    /// Leave the editor: back to the list, or close when there is no list yet.
    pub fn schedule_back(&mut self) {
        self.schedule_reload();
        if self.schedule_rows.is_empty() {
            self.close_schedule();
        } else {
            self.schedule_editing = false;
        }
    }

    /// Pause the highlighted schedule, or resume it when paused.
    pub fn schedule_toggle_pause(&mut self) {
        self.schedule_confirm_delete = false;
        let Some(row) = self.schedule_rows.get(self.schedule_selected) else {
            return;
        };
        let (id, now_enabled) = (row.schedule.id.clone(), !row.schedule.enabled);
        self.schedule_message = match cleansys_core::engine::schedule::set_enabled(&id, now_enabled)
        {
            Ok(_) if now_enabled => format!("✓ [{id}] resumed."),
            Ok(_) => format!("✓ [{id}] paused."),
            Err(e) => format!("✗ {e:#}"),
        };
        self.schedule_reload();
    }

    /// Delete the highlighted schedule; needs `d` pressed twice in a row.
    pub fn schedule_delete_selected(&mut self) {
        let Some(row) = self.schedule_rows.get(self.schedule_selected) else {
            return;
        };
        let id = row.schedule.id.clone();
        if !self.schedule_confirm_delete {
            self.schedule_confirm_delete = true;
            self.schedule_message =
                format!("Press d again to delete [{id}] (any other key cancels).");
            return;
        }
        self.schedule_confirm_delete = false;
        self.schedule_message = match cleansys_core::engine::schedule::remove(&id) {
            Ok(()) => format!("✓ [{id}] deleted."),
            Err(e) => format!("✗ {e:#}"),
        };
        self.schedule_reload();
    }

    /// Rows shown for the current draft (day/backend rows are conditional).
    pub fn schedule_fields(&self) -> Vec<ScheduleField> {
        use cleansys_core::engine::schedule::Frequency;
        let freq = self.schedule_draft.frequency;
        let mut f = vec![ScheduleField::Frequency];
        match freq {
            Frequency::Minutes => f.push(ScheduleField::Interval),
            Frequency::Hourly => f.push(ScheduleField::Minute),
            _ => f.extend([ScheduleField::Hour, ScheduleField::Minute]),
        }
        if matches!(freq, Frequency::Weekly | Frequency::Monthly) {
            f.push(ScheduleField::Day);
        }
        f.push(ScheduleField::Scope);
        if cfg!(all(unix, not(target_os = "macos"))) {
            f.push(ScheduleField::Backend);
        }
        f
    }

    pub fn schedule_next_field(&mut self) {
        let n = self.schedule_fields().len();
        self.schedule_field = (self.schedule_field + 1) % n;
    }

    pub fn schedule_prev_field(&mut self) {
        let n = self.schedule_fields().len();
        self.schedule_field = (self.schedule_field + n - 1) % n;
    }

    /// Change the highlighted field by `delta` (−1 / +1; wraps).
    pub fn schedule_adjust(&mut self, delta: i32) {
        use cleansys_core::engine::schedule::{Backend, Frequency, Scope};
        let fields = self.schedule_fields();
        let Some(field) = fields.get(self.schedule_field).copied() else {
            return;
        };
        let d = &mut self.schedule_draft;
        let wrap = |v: i32, lo: i32, hi: i32| -> i32 {
            let span = hi - lo + 1;
            lo + (v - lo).rem_euclid(span)
        };
        match field {
            ScheduleField::Frequency => {
                let order = [
                    Frequency::Minutes,
                    Frequency::Hourly,
                    Frequency::Daily,
                    Frequency::Weekly,
                    Frequency::Monthly,
                ];
                let i = order.iter().position(|f| *f == d.frequency).unwrap_or(3) as i32;
                d.frequency = order[wrap(i + delta, 0, 4) as usize];
            }
            ScheduleField::Interval => {
                d.interval_minutes = wrap(i32::from(d.interval_minutes) + delta, 1, 59) as u8;
            }
            ScheduleField::Hour => d.hour = wrap(i32::from(d.hour) + delta, 0, 23) as u8,
            ScheduleField::Minute => {
                // 5-minute steps keep the UI quick; CLI allows any minute.
                d.minute = wrap(i32::from(d.minute) + delta * 5, 0, 59) as u8;
                if !d.minute.is_multiple_of(5) && delta != 0 {
                    d.minute -= d.minute % 5;
                }
            }
            ScheduleField::Day => match d.frequency {
                Frequency::Weekly => d.weekday = wrap(i32::from(d.weekday) + delta, 0, 6) as u8,
                Frequency::Monthly => {
                    d.day_of_month = wrap(i32::from(d.day_of_month) + delta, 1, 28) as u8;
                }
                Frequency::Minutes | Frequency::Hourly | Frequency::Daily => {}
            },
            ScheduleField::Scope => {
                let order = [Scope::Recommended, Scope::Extended, Scope::Selected];
                let i = order.iter().position(|s| *s == d.scope).unwrap_or(0) as i32;
                d.scope = order[wrap(i + delta, 0, 2) as usize];
            }
            ScheduleField::Backend => {
                let order = [Backend::Auto, Backend::Systemd, Backend::Cron];
                let i = order.iter().position(|b| *b == d.backend).unwrap_or(0) as i32;
                d.backend = order[wrap(i + delta, 0, 2) as usize];
            }
        }
        // Keep the highlighted row valid if rows appeared/disappeared.
        let n = self.schedule_fields().len();
        if self.schedule_field >= n {
            self.schedule_field = n - 1;
        }
    }

    /// Ids of the currently ticked user-land cleaners (for `Scope::Selected`).
    fn selected_user_ids(&self) -> Vec<String> {
        self.categories
            .iter()
            .flat_map(|c| &c.items)
            .filter(|i| i.selected && !i.requires_root)
            .map(|i| i.id.clone())
            .collect()
    }

    /// Install/update the OS job from the draft.
    pub fn schedule_apply(&mut self) {
        use cleansys_core::engine::schedule as sch;
        if self.schedule_draft.scope == sch::Scope::Selected {
            self.schedule_draft.ids = self.selected_user_ids();
            if self.schedule_draft.ids.is_empty() {
                self.schedule_message =
                    "Scope 'selected' needs ticked cleaners — close this, tick some, reopen (or press r for the recommended set).".into();
                return;
            }
        }
        match sch::upsert(&self.schedule_draft) {
            Ok(job) => {
                let id = self.schedule_draft.id.clone();
                let msg = match job {
                    Some(j) => format!(
                        "✓ [{id}] {} via {}",
                        self.schedule_draft.describe(),
                        j.backend
                    ),
                    None => format!("✓ [{id}] saved (paused)."),
                };
                self.schedule_reload();
                if let Some(i) = self.schedule_rows.iter().position(|r| r.schedule.id == id) {
                    self.schedule_selected = i;
                }
                self.schedule_editing = false;
                self.schedule_message = msg;
            }
            Err(e) => self.schedule_message = format!("✗ {e:#}"),
        }
    }

    /// Close the preview results overlay.
    pub fn close_preview(&mut self) {
        self.preview_open = false;
        self.preview_results.clear();
    }

    /// Test-only public wrapper around the private `Self::start_operations`,
    /// so integration tests in `tests/` (a separate crate, which can only
    /// see `pub` items) can drive the exact same post-authentication code
    /// path `handle_key` uses. Only compiled into debug builds.
    #[cfg(debug_assertions)]
    pub fn start_operations_for_tests(&mut self, selected_cleaners: &[PendingOperation]) {
        self.start_operations(selected_cleaners);
    }

    /// Append a line to the activity log (bounded).
    pub fn log(&mut self, line: impl Into<String>) {
        self.operation_logs.push(line.into());
        // Keep the scrolled-to lines in place while new ones arrive.
        if self.log_scroll > 0 {
            self.log_scroll += 1;
        }
        if self.operation_logs.len() > MAX_LOG_LINES {
            let excess = self.operation_logs.len() - MAX_LOG_LINES;
            self.operation_logs.drain(..excess);
        }
    }

    /// Show a one-line notice under the list (cleared on the next key press).
    pub fn set_notice(&mut self, msg: impl Into<String>) {
        self.notice = Some(msg.into());
    }

    /// Start the given cleaners on a background worker: mark them queued, open the
    /// activity log and return immediately. Progress arrives through [`App::poll_run`].
    /// Shared by the direct (already-elevated) path in [`Self::begin_execution`] and
    /// the post-password-authentication path in [`Self::handle_key`].
    fn start_operations(&mut self, selected_cleaners: &[PendingOperation]) {
        // Don't wait for the scan: stop it, keep the sizes found so far, and re-scan
        // automatically once the clean is done.
        self.stop_scan();
        self.is_running = true;
        self.run_planned = self.board.selected_bytes(&self.categories);
        self.disk_before = cleansys_core::utils::disk_usage();
        self.operation_start_time = Some(Instant::now());
        self.operation_end_time = None;
        self.total_bytes_cleaned = 0;
        self.run_summary = None;
        self.run_total = selected_cleaners.len();
        self.run_done = 0;
        self.run_current = None;
        self.show_log = true;
        self.operation_logs.clear();
        self.collapse_details();

        // Reset status for all items, then queue the selection.
        for category in &mut self.categories {
            for item in &mut category.items {
                item.bytes_cleaned = 0;
                item.status = None;
            }
        }
        for (cat_idx, item_idx, _, _, _) in selected_cleaners {
            self.categories[*cat_idx].items[*item_idx].status = Some(Status::Pending);
        }
        self.log(format!("Cleaning {} cleaner(s)…", selected_cleaners.len()));

        self.run = Some(crate::run::spawn(
            selected_cleaners.to_vec(),
            self.board.skipped_paths(),
            self.is_root,
        ));
    }

    /// Drain worker messages (call every tick). Returns `true` if anything changed.
    pub fn poll_run(&mut self) -> bool {
        use crate::run::RunMsg;
        let mut msgs = Vec::new();
        if let Some(run) = &self.run {
            while let Ok(m) = run.rx.try_recv() {
                msgs.push(m);
            }
        }
        let changed = !msgs.is_empty();
        let mut finished = false;
        for m in msgs {
            match m {
                RunMsg::Started(c, i) => {
                    if let Some(item) = self.categories.get_mut(c).and_then(|c| c.items.get_mut(i))
                    {
                        item.status = Some(Status::Running);
                        let name = item.name.clone();
                        self.log(format!("▶ Running: {name}"));
                        self.run_current = Some(name);
                    }
                }
                RunMsg::Finished(c, i, result) => self.finish_cleaner(c, i, result),
                RunMsg::Cancelled(c, i) => {
                    if let Some(item) = self.categories.get_mut(c).and_then(|c| c.items.get_mut(i))
                    {
                        item.status = Some(Status::Error("Cancelled".to_string()));
                    }
                    self.run_done += 1;
                }
                RunMsg::Done => finished = true,
            }
        }
        if finished {
            self.finish_run();
        }
        changed
    }

    fn finish_cleaner(
        &mut self,
        c: usize,
        i: usize,
        result: Result<cleansys_core::CleaningResult, String>,
    ) {
        self.run_done += 1;
        let Some(item) = self.categories.get_mut(c).and_then(|c| c.items.get_mut(i)) else {
            return;
        };
        let name = item.name.clone();
        let root = item.requires_root;
        match result {
            Ok(res) => {
                let bytes = res.total_bytes;
                item.status = Some(Status::Success(format!(
                    "Cleaned {name}{} ({}, {} item(s))",
                    if root { " (root)" } else { "" },
                    format_size(bytes),
                    res.item_count()
                )));
                item.bytes_cleaned = bytes;
                item.last_result = Some(res.clone());
                self.total_bytes_cleaned += bytes;
                if bytes == 0 {
                    self.log(format!("ℹ️  {name}: nothing to clean"));
                } else {
                    self.log(format!(
                        "✓ {name}: freed {} across {} item(s)",
                        format_size(bytes),
                        res.item_count()
                    ));
                    for it in res.items.iter().take(20) {
                        self.log(format!("   → {} ({})", it.path_str(), format_size(it.size)));
                    }
                    if res.items.len() > 20 {
                        self.log(format!("   … and {} more", res.items.len() - 20));
                    }
                }
            }
            Err(msg) => {
                item.status = Some(Status::Error(msg.clone()));
                self.log(format!("✗ {name}: {msg}"));
            }
        }
    }

    fn finish_run(&mut self) {
        self.run = None;
        self.is_running = false;
        self.run_current = None;
        self.operation_end_time = Some(Instant::now());
        let (mut ok, mut failed) = (0, 0);
        let mut cancelled = false;
        for item in self.categories.iter().flat_map(|c| &c.items) {
            match &item.status {
                Some(Status::Success(_)) => ok += 1,
                Some(Status::Error(m)) => {
                    failed += 1;
                    cancelled |= m == "Cancelled";
                }
                _ => {}
            }
        }
        let summary = RunSummary {
            freed: self.total_bytes_cleaned,
            ok,
            failed,
            elapsed: self.get_elapsed_time(),
            cancelled,
        };
        let line = format!(
            "✓ Cleaning {} — freed {}",
            if cancelled { "cancelled" } else { "complete" },
            format_size(summary.freed)
        );
        self.log(line.clone());
        crate::notifications::notify_completion(&line);
        // The run panel under the list already shows what was freed; the full chart report
        // is opt-in (`P`) instead of covering the screen the moment a clean ends.
        self.run_summary = Some(summary);
        // Sizes changed — measure again so the list shows what is left.
        self.begin_scan();
    }

    /// Stop the run after the cleaner currently executing (remaining ones are
    /// marked cancelled by the worker).
    pub fn cancel_run(&mut self) {
        if let Some(run) = &self.run {
            run.cancel();
            self.log("⏹ Cancelling after the current cleaner…");
        }
    }

    /// Dismiss the finished-run summary.
    pub fn dismiss_summary(&mut self) {
        self.run_summary = None;
    }

    pub fn get_elapsed_time(&self) -> String {
        match self.operation_start_time {
            Some(start) => {
                let elapsed = self
                    .operation_end_time
                    .map_or_else(|| start.elapsed(), |end| end.duration_since(start));
                if elapsed.as_secs() < 60 {
                    format!("{}s", elapsed.as_secs())
                } else {
                    format!("{}m {}s", elapsed.as_secs() / 60, elapsed.as_secs() % 60)
                }
            }
            None => "0s".to_string(),
        }
    }

    /// Advance the spinner animation (called every frame).
    /// Advance the animations (call every tick). Returns `true` when the screen must be
    /// drawn again: the theme followed the OS, or something on it moves. An idle screen
    /// is not redrawn ten times a second for nothing.
    pub fn update_animation(&mut self) -> bool {
        let theme_changed = self.refresh_system_theme();
        let now = Instant::now();
        if now.duration_since(self.last_frame_time).as_millis() > 100 {
            self.animation_frame = (self.animation_frame + 1) % 10;
            self.anim_tick = self.anim_tick.wrapping_add(1);
            self.last_frame_time = now;
        }
        // The "scan off" marker pulses one step every 6 ticks.
        theme_changed
            || self.is_busy()
            || (self.anim_tick.is_multiple_of(6) && self.any_category_off())
    }

    /// Spinners and progress bars are on screen: a clean, a preview, a scan or a disk
    /// usage measurement is running.
    pub fn is_busy(&self) -> bool {
        self.is_running
            || self.previewing
            || self.board.is_scanning()
            || !self.scan_jobs.is_idle()
            || self
                .usage
                .as_ref()
                .is_some_and(crate::usage_view::UsageView::loading)
            || self
                .machines
                .as_ref()
                .is_some_and(cleansys_fleet::panel::Panel::busy)
    }

    /// The machines screen changed since it was last drawn (a machine went up or down, an
    /// answer arrived). Call every tick; `true` means draw.
    pub fn machines_changed(&mut self) -> bool {
        let Some(p) = &self.machines else {
            return false;
        };
        let g = p.generation();
        std::mem::replace(&mut self.machines_seen, g) != g
    }

    /// Some category has scanning switched off (its marker pulses).
    fn any_category_off(&self) -> bool {
        (0..self.categories.len()).any(|c| self.board.category_off(&self.categories, c))
    }

    /// Actually start execution of the given selected cleaners: prompts for
    /// elevation if needed (sudo password on Unix, an "Administrator
    /// required" notice on Windows), or starts the run directly.
    fn begin_execution(&mut self, selected_cleaners: Vec<PendingOperation>) -> Result<()> {
        let has_root_operations = selected_cleaners.iter().any(|(_, _, _, _, root)| *root);

        // Check if we need elevation. `is_root` reflects whether the process
        // itself was launched with actual root privileges (e.g. `sudo
        // cleansys`) and never changes at runtime; `password_prompt` tracks
        // whether the user has already authenticated via the in-app sudo
        // dialog this session. Both must be considered here, or a user who
        // already authenticated once would be re-prompted for their
        // password on every subsequent run.
        if has_root_operations && !self.is_root && !self.password_prompt.is_authenticated() {
            self.pending_operations.clone_from(&selected_cleaners);
            if cleansys_core::utils::supports_sudo_prompt() {
                self.needs_sudo = true;
                self.password_prompt.show();
            } else {
                self.needs_admin_notice = true;
            }
            return Ok(());
        }

        self.start_operations(&selected_cleaners);

        Ok(())
    }

    pub fn handle_key(&mut self, key: KeyEvent) -> Result<bool> {
        // Ignore key-release events (emitted on Windows and Kitty-protocol
        // terminals) so a single keypress never triggers an action twice.
        if key.kind == KeyEventKind::Release {
            return Ok(false);
        }

        // If password prompt is visible, handle password input first
        if self.password_prompt.is_visible() {
            match key.code {
                KeyCode::Enter => {
                    // Submit password and authenticate
                    match self.password_prompt.submit() {
                        Ok(true) => {
                            // Authentication successful, proceed with operations
                            self.needs_sudo = false;
                            self.password_prompt.hide();

                            // Now start the actual cleaning operations
                            let selected_cleaners = self.pending_operations.clone();
                            self.pending_operations.clear();

                            if !selected_cleaners.is_empty() {
                                self.start_operations(&selected_cleaners);
                            }
                        }
                        Ok(false) => {
                            // Authentication failed, stay on prompt
                        }
                        Err(e) => {
                            self.log(format!("✗ Authentication error: {e}"));
                            self.password_prompt.hide();
                            self.needs_sudo = false;
                            self.pending_operations.clear();
                        }
                    }
                }
                KeyCode::Esc => {
                    // Cancel password prompt
                    self.password_prompt.cancel();
                    self.needs_sudo = false;
                    self.pending_operations.clear();
                }
                KeyCode::Char(c) => {
                    self.password_prompt.add_char(c);
                }
                KeyCode::Backspace => {
                    self.password_prompt.remove_char();
                }
                _ => {}
            }
            return Ok(false);
        }

        // "Needs Administrator" notice (Windows only — no interactive sudo flow there)
        if self.needs_admin_notice {
            match key.code {
                KeyCode::Esc | KeyCode::Enter | KeyCode::Char('q') => {
                    self.needs_admin_notice = false;
                    self.pending_operations.clear();
                }
                _ => {}
            }
            return Ok(false);
        }

        // Run confirmation overlay
        if self.awaiting_run_confirmation {
            match key.code {
                KeyCode::Enter | KeyCode::Char('y') => {
                    self.confirm_pending_run()?;
                }
                KeyCode::Esc | KeyCode::Char('n') => {
                    self.cancel_run_confirmation();
                }
                _ => {}
            }
            return Ok(false);
        }

        // Theme picker: moving the cursor applies (previews) and saves the theme.
        if self.theme_picker_open {
            match key.code {
                KeyCode::Down | KeyCode::Char('j') | KeyCode::Tab => self.cycle_theme(1),
                KeyCode::Up | KeyCode::Char('k') | KeyCode::BackTab => self.cycle_theme(-1),
                KeyCode::PageDown => self.cycle_theme(10),
                KeyCode::PageUp => self.cycle_theme(-10),
                KeyCode::Home | KeyCode::Char('g') => self.select_picker(0),
                KeyCode::End | KeyCode::Char('G') => {
                    self.select_picker(crate::theme::picker_len() - 1);
                }
                KeyCode::Esc | KeyCode::Enter | KeyCode::Char('T' | 'q') => {
                    self.theme_picker_open = false;
                }
                _ => {}
            }
            return Ok(false);
        }

        // Graphical overlays (dashboard / cleaner detail / clean report)
        if self.report_open {
            match key.code {
                KeyCode::Esc | KeyCode::Enter | KeyCode::Char('q' | 'P') => {
                    self.report_open = false;
                }
                _ => {}
            }
            return Ok(false);
        }
        if let Some(p) = self.machines.as_mut() {
            if crate::machines_view::handle_key(p, key.code) {
                self.machines = None;
            }
            return Ok(false);
        }
        if let Some(u) = self.usage.as_mut() {
            if u.pending.is_some() {
                crate::usage_view::confirm_key(u, key.code, &self.engine_cfg);
                return Ok(false);
            }
            match key.code {
                KeyCode::Esc | KeyCode::Char('q' | 'U') => self.usage = None,
                KeyCode::Char('d') | KeyCode::Delete => u.request_delete(),
                KeyCode::Down | KeyCode::Char('j') => u.move_cursor(1),
                KeyCode::Up | KeyCode::Char('k') => u.move_cursor(-1),
                KeyCode::PageDown => u.move_cursor(10),
                KeyCode::PageUp => u.move_cursor(-10),
                KeyCode::Home => u.move_cursor(i32::MIN / 2),
                KeyCode::End => u.move_cursor(i32::MAX / 2),
                KeyCode::Enter | KeyCode::Right | KeyCode::Char('l') => u.descend(),
                KeyCode::Left | KeyCode::Backspace | KeyCode::Char('h') => u.ascend(),
                _ => {}
            }
            return Ok(false);
        }
        if self.dashboard_open {
            match key.code {
                KeyCode::Esc | KeyCode::Enter | KeyCode::Char('q' | 'D') => {
                    self.dashboard_open = false;
                }
                KeyCode::Char('S' | 'R') if !self.is_running => self.start_scan(),
                _ => {}
            }
            return Ok(false);
        }
        if self.detail_open {
            match key.code {
                KeyCode::Esc | KeyCode::Enter | KeyCode::Left | KeyCode::Char('q' | 'v') => {
                    self.detail_open = false;
                }
                KeyCode::Down | KeyCode::Char('j') => self.next_item(),
                KeyCode::Up | KeyCode::Char('k') => self.previous_item(),
                _ => {}
            }
            return Ok(false);
        }

        // Settings / About overlay
        if self.info_open {
            self.handle_info_key(key.code);
            return Ok(false);
        }

        // Filter box has focus: every key is text (or navigation)
        if self.filter_active && !self.show_help {
            self.handle_filter_key(key.code);
            return Ok(false);
        }

        // Schedule overlay
        if self.schedule_open {
            if self.schedule_editing {
                match key.code {
                    KeyCode::Esc | KeyCode::Char('q' | 'S') => self.schedule_back(),
                    KeyCode::Down | KeyCode::Char('j') | KeyCode::Tab => {
                        self.schedule_next_field();
                    }
                    KeyCode::Up | KeyCode::Char('k') | KeyCode::BackTab => {
                        self.schedule_prev_field();
                    }
                    KeyCode::Left | KeyCode::Char('h') => self.schedule_adjust(-1),
                    KeyCode::Right | KeyCode::Char('l' | ' ') => self.schedule_adjust(1),
                    KeyCode::Enter => self.schedule_apply(),
                    _ => {}
                }
            } else {
                match key.code {
                    KeyCode::Esc | KeyCode::Char('q' | 'S') => self.close_schedule(),
                    KeyCode::Down | KeyCode::Char('j') | KeyCode::Tab => {
                        self.schedule_select_next();
                    }
                    KeyCode::Up | KeyCode::Char('k') | KeyCode::BackTab => {
                        self.schedule_select_prev();
                    }
                    KeyCode::Enter | KeyCode::Char('e') => self.schedule_edit_selected(),
                    KeyCode::Char('n') => self.schedule_new(),
                    KeyCode::Char('p' | ' ') => self.schedule_toggle_pause(),
                    KeyCode::Char('d') | KeyCode::Delete => self.schedule_delete_selected(),
                    _ => self.schedule_confirm_delete = false,
                }
            }
            return Ok(false);
        }

        // Preview results overlay
        if self.preview_open {
            match key.code {
                KeyCode::Esc | KeyCode::Enter | KeyCode::Char('q') => {
                    self.close_preview();
                }
                _ => {}
            }
            return Ok(false);
        }

        // Details focus: ↑/↓ move between paths, Space ticks one, a/n all/none,
        // ←/Esc/q leave. Everything else is ignored while inside the details.
        if self.entry_cursor.is_some() && !self.show_help && !self.is_running {
            match key.code {
                KeyCode::Down | KeyCode::Char('j') => self.entry_next(),
                KeyCode::Up | KeyCode::Char('k') => self.entry_previous(),
                KeyCode::Char(' ') => self.entry_toggle(),
                KeyCode::Char('a') => self.entry_set_all(true),
                KeyCode::Char('n') => self.entry_set_all(false),
                KeyCode::Enter => {
                    self.collapse_details();
                    self.request_run()?;
                }
                // → / v: go one level deeper into the graphical view.
                KeyCode::Right | KeyCode::Char('v') => self.detail_open = true,
                KeyCode::Left | KeyCode::Esc | KeyCode::Char('q') => {
                    self.collapse_details();
                }
                _ => {}
            }
            return Ok(false);
        }

        // Any key clears the transient notice.
        self.notice = None;

        match (key.code, key.modifiers) {
            // Quit (or leave help / cancel a running clean)
            (KeyCode::Char('q'), _) => {
                if self.show_help {
                    self.show_help = false;
                } else if self.is_running {
                    self.cancel_run();
                } else {
                    return Ok(true);
                }
            }

            // Navigation (stays usable while a clean is running): ↑/↓ act on the focused pane.
            (KeyCode::Down | KeyCode::Char('j'), _) => {
                if self.show_help {
                    self.help_scroll = self.help_scroll.saturating_add(1);
                } else {
                    self.move_focused(1);
                }
            }
            (KeyCode::Up | KeyCode::Char('k'), _) => {
                if self.show_help {
                    self.help_scroll = self.help_scroll.saturating_sub(1);
                } else {
                    self.move_focused(-1);
                }
            }
            (KeyCode::PageDown, _) if self.show_help => {
                self.help_scroll = self.help_scroll.saturating_add(8);
            }
            (KeyCode::PageUp, _) if self.show_help => {
                self.help_scroll = self.help_scroll.saturating_sub(8);
            }
            (KeyCode::Tab, _) => {
                if !self.show_help {
                    self.cycle_focus(1);
                }
            }
            (KeyCode::BackTab, _) => {
                if !self.show_help {
                    self.cycle_focus(-1);
                }
            }
            (KeyCode::PageDown, _) if !self.show_help => match self.focus {
                Focus::Activity => self.scroll_log(-5),
                _ => (0..5).for_each(|_| self.move_focused(1)),
            },
            (KeyCode::PageUp, _) if !self.show_help => match self.focus {
                Focus::Activity => self.scroll_log(5),
                _ => (0..5).for_each(|_| self.move_focused(-1)),
            },
            (KeyCode::Home, _) if !self.show_help => match self.focus {
                Focus::Items => self.item_list_state.select(Some(0)),
                Focus::Categories => {
                    if let Some(c) = (0..self.scopes().len()).find(|c| self.category_shown(*c)) {
                        self.category_index = c;
                        self.item_list_state.select(Some(0));
                    }
                }
                Focus::Activity => self.scroll_log(isize::MAX / 2),
            },
            (KeyCode::End, _) if !self.show_help => match self.focus {
                Focus::Items => {
                    let len = self.view_items().len();
                    if len > 0 {
                        self.item_list_state.select(Some(len - 1));
                    }
                }
                Focus::Categories => {
                    if let Some(c) = (0..self.scopes().len())
                        .rev()
                        .find(|c| self.category_shown(*c))
                    {
                        self.category_index = c;
                        self.item_list_state.select(Some(0));
                    }
                }
                Focus::Activity => self.log_scroll = 0,
            },
            // ← goes back out one level: details → cleaners → categories.
            (KeyCode::Left, _) if !self.show_help => match self.focus {
                Focus::Activity => self.focus = Focus::Items,
                Focus::Items => self.focus = Focus::Categories,
                Focus::Categories => {}
            },
            // → goes one level in: categories → cleaners → details.
            (KeyCode::Right, _) => {
                if !self.show_help {
                    match self.focus {
                        Focus::Categories => self.focus = Focus::Items,
                        Focus::Activity => {}
                        Focus::Items => {
                            if !self.is_running {
                                self.expand_current();
                            }
                            // Nothing to expand: show the charts instead (not mid-clean,
                            // when the numbers are changing under you).
                            if self.entry_cursor.is_none()
                                && !self.is_running
                                && self.current_item().is_some()
                            {
                                self.detail_open = true;
                            }
                        }
                    }
                }
            }
            // Options side panel
            (KeyCode::Char('O'), _) if !self.show_help => self.options_open = !self.options_open,
            // Theme picker
            (KeyCode::Char('T'), _) if !self.show_help => {
                self.theme_picker_open = true;
            }
            // Idle-day selector for project build output
            (KeyCode::Char('['), _) => {
                if !self.show_help {
                    self.step_min_age(-1);
                }
            }
            (KeyCode::Char(']'), _) => {
                if !self.show_help {
                    self.step_min_age(1);
                }
            }
            // Selection
            (KeyCode::Char(' '), KeyModifiers::NONE) => {
                if !self.show_help && !self.is_running {
                    self.toggle_selected();
                }
            }
            // Run cleaners (shows a confirmation overlay first, unless
            // confirmation prompts are disabled via 'y').
            (KeyCode::Enter, _) => {
                if !self.show_help {
                    self.request_run()?;
                }
            }
            // Preview (dry-run) selected cleaners — measures real sizes/paths
            // without deleting anything.
            (KeyCode::Char('d'), _) => {
                if !self.show_help && !self.is_running {
                    self.run_preview();
                }
            }
            // Recommended preset: tick only the safe, user-land cleaners
            (KeyCode::Char('r'), _) => {
                if !self.show_help && !self.is_running {
                    self.select_recommended();
                }
            }
            // Graphical views
            (KeyCode::Char('D'), _) if !self.show_help => self.dashboard_open = true,
            (KeyCode::Char('M'), _) if !self.show_help => {
                self.machines = Some(cleansys_fleet::panel::Panel::open());
                self.machines_seen = 0;
            }
            (KeyCode::Char('U'), _) if !self.show_help => {
                if let Some(home) = cleansys_core::cleaners::platform::home_dir() {
                    self.usage = Some(crate::usage_view::UsageView::open(home));
                }
            }
            (KeyCode::Char('v'), _)
                if !self.show_help && !self.is_running && self.current_item().is_some() =>
            {
                self.detail_open = true;
            }
            (KeyCode::Char('P'), _) if !self.show_help => {
                if self.run_summary.is_some() && !self.is_running {
                    self.report_open = true;
                } else if self.is_running {
                    self.set_notice("The report is available once the clean has finished");
                } else {
                    self.set_notice(
                        "No clean report yet — run a clean first (D shows what is on disk)",
                    );
                }
            }
            // Schedule automatic cleaning
            (KeyCode::Char('C'), _) => {
                if !self.show_help && !self.is_running {
                    self.open_schedule();
                }
            }
            // Settings / About
            (KeyCode::Char('o'), _) => {
                if !self.show_help && !self.is_running {
                    self.open_info(InfoTab::Settings);
                }
            }
            (KeyCode::Char('i'), _) => {
                if !self.show_help && !self.is_running {
                    self.open_info(InfoTab::About);
                }
            }
            // Help dialog
            (KeyCode::Char('?' | 'h'), _) => {
                self.toggle_help();
            }
            // Activity log panel
            (KeyCode::Char('L'), _) => {
                if !self.show_help {
                    if self.show_log && self.focus != Focus::Activity {
                        self.focus = Focus::Activity;
                    } else {
                        self.show_log = !self.show_log;
                        self.focus = if self.show_log {
                            Focus::Activity
                        } else {
                            Focus::Items
                        };
                    }
                }
            }
            // Filter across every category
            (KeyCode::Char('/'), _) => {
                if !self.show_help {
                    self.start_filter();
                }
            }
            // Hide / show cleaners that have nothing to clean
            (KeyCode::Char('e'), _) => {
                if !self.show_help && !self.is_running {
                    self.toggle_hide_empty();
                }
            }
            // Opt the highlighted cleaner in / out of scanning
            (KeyCode::Char('x'), _) => {
                if !self.show_help && !self.is_running {
                    self.toggle_scan_enabled();
                }
            }
            // Opt the whole category of the highlighted cleaner in / out of scanning
            (KeyCode::Char('X'), _) => {
                if !self.show_help && !self.is_running {
                    self.toggle_scan_category();
                }
            }
            // Scan: measure everything (`R` is the old key, kept as an alias)
            (KeyCode::Char('S' | 'R'), _) => {
                if !self.show_help && !self.is_running {
                    self.start_scan();
                }
            }
            // Toggle the "ask before running" confirmation
            (KeyCode::Char('y'), _) => {
                if !self.show_help {
                    self.toggle_confirmation_mode();
                }
            }
            // Dismiss the run summary / cancel a clean / clear the filter / stop the scan
            (KeyCode::Esc, _) => {
                if self.show_help {
                    self.show_help = false;
                } else if self.focus == Focus::Activity {
                    self.focus = Focus::Items;
                } else if self.is_running {
                    self.cancel_run();
                } else if self.run_summary.is_some() {
                    self.dismiss_summary();
                } else if !self.filter.is_empty() {
                    self.clear_filter();
                } else if self.board.is_scanning() {
                    self.stop_scan();
                    self.set_notice("Scan stopped — the sizes found so far stay (S scans again)");
                }
            }
            // Select / deselect in this category or everywhere
            (KeyCode::Char('a'), _) => {
                if !self.show_help && !self.is_running {
                    self.select_all();
                }
            }
            (KeyCode::Char('n'), _) => {
                if !self.show_help && !self.is_running {
                    self.deselect_all();
                }
            }
            (KeyCode::Char('A'), _) => {
                if !self.show_help && !self.is_running {
                    self.select_all_everywhere();
                }
            }
            (KeyCode::Char('N'), _) if !self.show_help && !self.is_running => {
                self.deselect_all_everywhere();
            }
            _ => {}
        }

        Ok(false)
    }

    fn handle_info_key(&mut self, code: KeyCode) {
        if self.settings_input.is_some() {
            self.settings_input_key(code);
            return;
        }
        match code {
            KeyCode::Esc | KeyCode::Char('q') => self.close_info(),
            KeyCode::Tab | KeyCode::BackTab => self.switch_info_tab(),
            KeyCode::Char('o') if self.info_tab == InfoTab::About => self.switch_info_tab(),
            KeyCode::Char('i') if self.info_tab == InfoTab::Settings => self.switch_info_tab(),
            KeyCode::Down | KeyCode::Char('j') => self.info_move(1),
            KeyCode::Up | KeyCode::Char('k') => self.info_move(-1),
            _ => match self.info_tab {
                InfoTab::Settings => match code {
                    KeyCode::Left => self.settings_adjust(-1),
                    KeyCode::Right => self.settings_adjust(1),
                    KeyCode::Char(' ') | KeyCode::Enter => self.settings_activate(),
                    KeyCode::Char('d') | KeyCode::Delete | KeyCode::Backspace => {
                        self.settings_remove();
                    }
                    _ => {}
                },
                InfoTab::About => {
                    if matches!(code, KeyCode::Enter | KeyCode::Char(' ' | 'g')) {
                        match self.about_selected_link() {
                            Some(url) => {
                                self.settings_message = match cleansys_core::appinfo::open_url(&url)
                                {
                                    Ok(()) => format!("Opened {url}"),
                                    Err(e) => format!("Could not open a browser: {e}"),
                                };
                            }
                            None => self.settings_message.clear(),
                        }
                    }
                }
            },
        }
    }

    pub fn handle_resize(&mut self, width: u16, height: u16) {
        self.terminal_width = width;
        self.terminal_height = height;
    }

    pub fn toggle_detect_apps(&mut self) {
        self.detect_apps = !self.detect_apps;
        let on = self.detect_apps;
        if self.persist
            && let Err(e) = cleansys_core::update_settings(|s| s.detect_app_caches = Some(on))
        {
            self.settings_message = format!("Could not save: {e}");
            return;
        }
        self.settings_message = "Detected app caches change on the next start".into();
    }

    pub fn toggle_confirmation_mode(&mut self) {
        self.confirmation_mode = !self.confirmation_mode;
        self.save_prefs();
    }
}

#[cfg(test)]
mod theme_tests {
    use super::*;

    #[test]
    fn picker_cycles_through_system_then_presets_and_wraps() {
        let mut app = App::new();
        app.select_picker(0);
        assert!(app.follow_system);
        app.cycle_theme(1);
        assert!(!app.follow_system);
        assert_eq!(app.theme_index, 0);
        app.cycle_theme(-1);
        assert!(app.follow_system);
        app.cycle_theme(-1);
        assert_eq!(app.theme_index, crate::theme::count() - 1);
        assert_eq!(app.theme, crate::theme::by_index(app.theme_index));
    }

    #[test]
    fn the_picker_can_reach_every_theme_and_cycling_visits_each_once() {
        let mut app = App::new();
        app.persist = false;
        app.select_picker(0);
        let mut seen = std::collections::HashSet::new();
        for _ in 0..crate::theme::count() {
            app.cycle_theme(1);
            assert!(
                seen.insert(app.theme_index),
                "theme {} visited twice",
                app.theme_index
            );
        }
        assert_eq!(seen.len(), crate::theme::count());
        app.cycle_theme(1);
        assert!(app.follow_system, "one more step wraps back to System");
    }

    #[test]
    fn apply_settings_restores_theme_and_system() {
        let mut app = App::new();
        let nord = crate::theme::index_for_name("Nord").unwrap();
        app.apply_settings(&cleansys_core::Settings {
            theme_name: Some("Nord".into()),
            ..Default::default()
        });
        assert_eq!((app.theme_index, app.follow_system), (nord, false));
        // A theme only tui-nuances has round-trips by its slug.
        let pip = crate::theme::index_for_name("pip-boy").unwrap();
        app.apply_settings(&cleansys_core::Settings {
            theme_name: Some("pip-boy".into()),
            ..Default::default()
        });
        assert_eq!((app.theme_index, app.follow_system), (pip, false));
        // An old settings file naming a theme tui-nuances spelled differently still works.
        app.apply_settings(&cleansys_core::Settings {
            theme_name: Some("Gruvbox Dark".into()),
            ..Default::default()
        });
        assert_eq!(
            app.theme_index,
            crate::theme::index_for_name("gruvbox").unwrap()
        );
        app.apply_settings(&cleansys_core::Settings {
            theme_name: Some("System".into()),
            ..Default::default()
        });
        assert!(app.follow_system);
    }
}
