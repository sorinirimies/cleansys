//! Application state for the CleanSys Iced GUI.

use cleansys_core::{CleanerCategory, Status};

use crate::theme::ThemeColors;

/// Tabs of the Settings / About dialog.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SettingsTab {
    Settings,
    About,
}

/// A drag of the activity panel's top edge.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LogDrag {
    /// Cursor y (window coordinates) when the drag began; `None` until the first move.
    pub anchor_y: Option<f32>,
    /// Panel height when the drag began.
    pub start_height: f32,
}

/// Smallest / default activity panel height.
pub const LOG_MIN_HEIGHT: f32 = 60.0;
pub const LOG_DEFAULT_HEIGHT: f32 = 120.0;

/// Keep the panel usable: at least [`LOG_MIN_HEIGHT`], at most 70% of the window.
pub fn clamp_log_height(height: f32, window_height: f32) -> f32 {
    let max = (window_height * 0.7).max(LOG_DEFAULT_HEIGHT);
    height.clamp(LOG_MIN_HEIGHT, max).round()
}

/// Top-level state for the `CleanSys` GUI application.
#[derive(Debug)]
pub struct CleanSysGui {
    /// Cleaner categories and items (shared domain model from `cleansys-core`).
    pub categories: Vec<CleanerCategory>,
    /// Rolling log of operation messages shown in the activity panel.
    pub logs: Vec<String>,
    /// Total bytes freed across all completed operations in the current run.
    pub total_bytes_cleaned: u64,
    /// Whether cleaners are currently running.
    pub is_running: bool,
    /// Whether the process is running with root/administrator privileges.
    /// Whether the *process* runs as root/administrator (e.g. `sudo cleansys-gui`).
    /// Never changed at run time; the ROOT/USER badge is based on it.
    pub is_root: bool,
    /// The user authenticated through the sudo dialog this session, so root cleaners can
    /// run without asking again. Deliberately separate from [`Self::is_root`]: being
    /// authenticated must not turn the header badge to ROOT for good.
    pub sudo_ok: bool,
    /// Whether the sudo authentication dialog is visible.
    pub needs_password: bool,
    /// The password currently typed into the authentication dialog.
    pub password_input: String,
    /// Error message shown in the authentication dialog, if any.
    pub password_error: Option<String>,
    /// Operations queued to run once sudo authentication succeeds.
    pub pending_root_ops: Vec<(usize, usize)>,
    /// Index of the currently active category tab.
    pub active_tab: usize,
    /// `Some(system)` while an "All" menu entry is open (then `active_tab` is ignored).
    pub active_all: Option<bool>,
    /// Index of the currently selected UI theme (see `cleansys_core::theme_names`).
    pub theme_index: usize,
    /// Follow the OS light/dark setting (`theme_index` is then derived, not chosen).
    pub follow_system: bool,
    /// Whether the "confirm this run" dialog is visible.
    pub confirm_run_pending: bool,
    /// Whether a preview (dry-run) is currently being computed.
    pub previewing: bool,
    /// Whether the preview results dialog is visible.
    pub preview_open: bool,
    /// Results of the most recent preview run: `(cleaner_name, result)`.
    pub preview_results: Vec<(String, cleansys_core::CleaningResult)>,
    /// Total number of operations in the current run (for the progress bar).
    pub operations_total: usize,
    /// Number of operations completed so far in the current run.
    pub operations_completed: usize,
    /// Whether the "needs Administrator" notice is visible (Windows only;
    /// Windows has no interactive sudo-password flow, so this replaces the
    /// password dialog when elevation is required there).
    pub needs_admin_notice: bool,
    /// Text in the search box ("" = no filter).
    pub search: String,
    /// Background scan results (sizes per cleaner/category).
    pub board: cleansys_core::ScanBoard,
    /// Stops the running scan (a clean started, or a setting changed).
    pub scan_handle: Option<cleansys_core::ScanHandle>,
    /// Counts scans, so results of a replaced one are recognised and dropped.
    /// Single-cleaner measurements started by switching scanning back on.
    pub extra_scans: Vec<cleansys_core::ScanHandle>,
    pub scan_gen: u64,
    /// Ids of cleaners the user opted out of scanning (saved in the settings).
    pub disabled_cleaners: Vec<String>,
    /// Whether cleaners with nothing to clean are hidden (after a scan).
    pub hide_empty: bool,
    /// Offer a cleaner per installed app's cache (applies from the next start).
    pub detect_apps: bool,
    /// Whether the activity log drawer is open.
    pub show_log: bool,
    /// Cleaners whose details (per-path list) are expanded: `(category, item)`.
    pub expanded: Vec<(usize, usize)>,
    /// Idle-day threshold for project build artifacts (day selector).
    pub min_age_days: u64,
    /// Whether the Settings / About dialog is visible, and which tab.
    pub settings_open: bool,
    pub settings_tab: SettingsTab,
    /// Working copy of the engine settings edited in the dialog.
    pub engine_cfg: cleansys_core::engine::EngineConfig,
    /// Text of the "add folder" / "add pattern" fields.
    pub new_root: String,
    /// Text field: a folder to add to the deep clean.
    pub new_deep_root: String,
    pub new_exclude: String,
    /// Feedback line in the dialog (validation errors, confirmations).
    pub settings_message: String,
    /// Ask before running a clean.
    pub confirm_before_run: bool,
    /// Height of the activity panel in pixels (drag its top edge to change it).
    pub log_height: f32,
    /// An activity-panel resize drag in progress.
    pub log_drag: Option<LogDrag>,
    /// Free-running animation counter (one step per ~50 ms) driving the spinner glyph and
    /// the highlight that sweeps along progress bars. Only advances while something is
    /// in progress (see [`CleanSysGui::is_animating`]).
    pub anim_tick: u32,
    /// Last known window size (logical pixels).
    pub window_size: (f32, f32),
    /// The size stored in `settings.json`, if any.
    pub saved_window_size: Option<(u32, u32)>,
    /// The window size changed since it was last saved.
    pub window_dirty: bool,
    /// Whether the window is full screen (toggled by F11 / ⌃⌘F).
    pub fullscreen: bool,
    /// The dashboard (disk use, reclaimable per category / risk / cleaner) is open.
    pub overview_open: bool,
    /// The fleet's machines (`⌘M`), when open.
    pub machines: Option<cleansys_fleet::panel::Panel>,
    /// The disk usage browser ("Where did my disk go?"), when open.
    pub usage: Option<cleansys_core::engine::usage::Browser>,
    /// A delete from the disk usage browser is being carried out.
    pub usage_deleting: bool,
    /// Whether the automatic-cleaning (schedule) dialog is visible.
    pub schedule_open: bool,
    /// `true` while editing one schedule; `false` while showing the list of all of them.
    pub schedule_editing: bool,
    /// All saved schedules (list view).
    pub schedule_rows: Vec<cleansys_core::engine::schedule::Row>,
    /// Id of the schedule whose delete button was pressed once (asks to confirm).
    pub schedule_confirm_delete: Option<String>,
    /// Schedule being edited in the dialog.
    pub schedule_draft: cleansys_core::engine::schedule::Schedule,
    /// Backend name when an OS job is installed ("launchd", "cron", ...).
    pub schedule_installed: Option<String>,
    /// Feedback line shown in the schedule dialog.
    pub schedule_message: String,
    /// Result of the most recent automatic run, if any.
    pub schedule_last_run: Option<cleansys_core::engine::schedule::LastRun>,
}

impl Default for CleanSysGui {
    fn default() -> Self {
        Self::new()
    }
}

impl CleanSysGui {
    /// Construct a fresh application state with all known cleaners loaded.
    pub fn new() -> Self {
        // Unit tests must never read the real ~/.config/cleansys/settings.json
        // — doing so made tests flaky/order-dependent, since every test in
        // this crate's test binary shares the same real file on disk (writes
        // from one test's `save_selections()`/`save_theme()` would leak into
        // whichever test happened to construct `CleanSysGui::new()` next).
        let settings = if cfg!(test) {
            cleansys_core::Settings::default()
        } else {
            cleansys_core::load_settings().unwrap_or_default()
        };
        // Start with nothing ticked: the user picks from the first scan's sizes.
        let mut categories = cleansys_core::load_categories();
        cleansys_core::scope::set_all_selected(&mut categories, false, true);
        let board = cleansys_core::ScanBoard::new(&categories);
        let disabled_cleaners = settings.scan_off_ids(&categories);
        Self {
            categories,
            logs: Vec::new(),
            total_bytes_cleaned: 0,
            is_running: false,
            is_root: cleansys_core::check_root(),
            sudo_ok: false,
            needs_password: false,
            password_input: String::new(),
            password_error: None,
            pending_root_ops: Vec::new(),
            active_tab: 0,
            active_all: None,
            theme_index: settings.theme_index(),
            follow_system: settings.follow_system_theme(),
            confirm_run_pending: false,
            previewing: false,
            preview_open: false,
            preview_results: Vec::new(),
            operations_total: 0,
            operations_completed: 0,
            needs_admin_notice: false,
            search: String::new(),
            board,
            scan_handle: None,
            scan_gen: 0,
            extra_scans: Vec::new(),
            disabled_cleaners,
            hide_empty: settings.hide_empty(),
            detect_apps: settings.detect_app_caches(),
            confirm_before_run: settings.confirm_before_run(),
            log_height: settings
                .log_height
                .map_or(LOG_DEFAULT_HEIGHT, |h| clamp_log_height(h as f32, 4000.0)),
            log_drag: None,
            anim_tick: 0,
            window_size: crate::window::initial_size(settings.saved_window_size()),
            saved_window_size: settings.saved_window_size(),
            window_dirty: false,
            fullscreen: false,
            settings_open: false,
            settings_tab: SettingsTab::Settings,
            engine_cfg: cleansys_core::engine::EngineConfig::load(),
            new_root: String::new(),
            new_deep_root: String::new(),
            new_exclude: String::new(),
            settings_message: String::new(),
            show_log: false,
            expanded: Vec::new(),
            min_age_days: cleansys_core::engine::EngineConfig::load().min_age_days,
            overview_open: false,
            machines: None,
            usage: None,
            usage_deleting: false,
            schedule_open: false,
            schedule_draft: cleansys_core::engine::schedule::Schedule::default(),
            schedule_editing: false,
            schedule_rows: Vec::new(),
            schedule_confirm_delete: None,
            schedule_installed: None,
            schedule_message: String::new(),
            schedule_last_run: None,
        }
    }

    /// Scan result for a cleaner, if measured.
    pub fn scan_info(&self, cat: usize, item: usize) -> Option<&cleansys_core::ScanInfo> {
        self.board.get(cat, item)
    }

    /// Cleaners to list in the main pane (search hits or active category).
    /// The category menu, with categories whose scanning is switched off moved to the
    /// end of their section (User land / System).
    pub fn nav_scopes(&self) -> Vec<cleansys_core::Scope> {
        cleansys_core::nav_scopes_with_off(&self.categories, |ci| {
            self.board.category_off(&self.categories, ci)
        })
    }

    pub fn visible_items(&self) -> Vec<(usize, usize)> {
        self.board.scope_items(
            &self.categories,
            self.scope(),
            &self.search,
            self.hide_empty,
        )
    }

    /// The menu entry that is open: an area's "All" list or one category.
    pub fn scope(&self) -> cleansys_core::Scope {
        match self.active_all {
            Some(system) => cleansys_core::Scope::All { system },
            None => cleansys_core::Scope::Category(self.active_tab),
        }
    }

    /// Number of ticked cleaners in a menu entry.
    pub fn selected_count_in_scope(&self, scope: cleansys_core::Scope) -> usize {
        scope.selected_count(&self.categories)
    }

    /// Tick or untick every cleaner of a menu entry.
    pub fn set_scope_selected(&mut self, scope: cleansys_core::Scope, on: bool) {
        scope.set_selected(&mut self.categories, on, true);
        self.board.sync_all_entries_to_items(&self.categories);
    }

    /// Whether a category should appear in the sidebar.
    pub fn category_visible(&self, cat: usize) -> bool {
        self.board
            .category_visible(&self.categories, cat, self.hide_empty)
    }

    /// Bytes a whole category could free, if any of it was scanned.
    pub fn category_bytes(&self, cat: usize) -> Option<u64> {
        self.board.category_bytes_when_done(cat)
    }

    /// Total the ticked, scanned cleaners would free.
    pub fn selected_reclaimable(&self) -> u64 {
        self.board.selected_bytes(&self.categories)
    }

    /// Total of everything scanned.
    pub fn total_reclaimable(&self) -> u64 {
        self.board.total_bytes()
    }

    /// If the active tab got hidden, move to the first visible category.
    pub fn ensure_active_visible(&mut self) {
        if !self.category_visible(self.active_tab)
            && let Some(first) = self
                .board
                .first_visible_category(&self.categories, self.hide_empty)
        {
            self.active_tab = first;
        }
    }

    /// Open the schedule dialog: the list of schedules, or — when there are none yet —
    /// straight the editor for a new one.
    pub fn open_schedule(&mut self) {
        self.schedule_message.clear();
        self.schedule_confirm_delete = None;
        self.schedule_open = true;
        self.schedule_reload();
        if self.schedule_rows.is_empty() {
            self.schedule_new();
        } else {
            self.schedule_editing = false;
        }
    }

    /// Re-read the saved schedules and what the OS says about each (skipped under
    /// `cfg!(test)` so tests never touch the real config or OS scheduler).
    pub fn schedule_reload(&mut self) {
        if !cfg!(test) {
            self.schedule_rows = cleansys_core::engine::schedule::rows();
        }
    }

    /// Start a new schedule (defaults, fresh id).
    pub fn schedule_new(&mut self) {
        use cleansys_core::engine::schedule as sch;
        self.schedule_confirm_delete = None;
        self.schedule_draft = sch::Schedule {
            id: sch::next_id(
                &self
                    .schedule_rows
                    .iter()
                    .map(|r| r.schedule.clone())
                    .collect::<Vec<_>>(),
            ),
            ..sch::Schedule::default()
        };
        self.schedule_installed = None;
        self.schedule_last_run = None;
        self.schedule_message = "New schedule — pick values and press Save.".into();
        self.schedule_editing = true;
    }

    /// Edit the schedule with `id`.
    pub fn schedule_edit(&mut self, id: &str) {
        use cleansys_core::engine::schedule::State;
        self.schedule_confirm_delete = None;
        let Some(row) = self.schedule_rows.iter().find(|r| r.schedule.id == id) else {
            return;
        };
        self.schedule_draft = row.schedule.clone();
        self.schedule_installed = match row.state {
            State::Active(b) => Some(b.to_string()),
            _ => None,
        };
        self.schedule_last_run = row.last_run.clone();
        self.schedule_message = "Change values and press Save.".into();
        self.schedule_editing = true;
    }

    /// Leave the editor: back to the list, or close when there is no list yet.
    pub fn schedule_back(&mut self) {
        self.schedule_reload();
        if self.schedule_rows.is_empty() {
            self.schedule_open = false;
            self.schedule_editing = false;
        } else {
            self.schedule_editing = false;
        }
    }

    /// Pause the schedule `id`, or resume it when paused.
    pub fn schedule_toggle(&mut self, id: &str) {
        self.schedule_confirm_delete = None;
        let Some(enabled) = self
            .schedule_rows
            .iter()
            .find(|r| r.schedule.id == id)
            .map(|r| r.schedule.enabled)
        else {
            return;
        };
        self.schedule_message = match cleansys_core::engine::schedule::set_enabled(id, !enabled) {
            Ok(_) if !enabled => format!("\u{2713} [{id}] resumed."),
            Ok(_) => format!("\u{2713} [{id}] paused."),
            Err(e) => format!("\u{2717} {e:#}"),
        };
        self.schedule_reload();
    }

    /// Delete the schedule `id`; the first press only arms it.
    pub fn schedule_delete(&mut self, id: &str) {
        if self.schedule_confirm_delete.as_deref() != Some(id) {
            self.schedule_confirm_delete = Some(id.to_string());
            self.schedule_message = format!("Press Confirm to delete [{id}].");
            return;
        }
        self.schedule_confirm_delete = None;
        self.schedule_message = match cleansys_core::engine::schedule::remove(id) {
            Ok(()) => format!("\u{2713} [{id}] deleted."),
            Err(e) => format!("\u{2717} {e:#}"),
        };
        self.schedule_reload();
    }

    /// Ids of ticked user-land cleaners (for the "Selected" scope).
    pub fn selected_user_ids(&self) -> Vec<String> {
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
                    "Scope \"Selected\" needs ticked cleaners — close this dialog, tick some (or press Recommended) and reopen.".into();
                return;
            }
        }
        match sch::upsert(&self.schedule_draft) {
            Ok(job) => {
                let id = self.schedule_draft.id.clone();
                self.schedule_message = match job {
                    Some(j) => format!(
                        "\u{2713} [{id}] {} via {}",
                        self.schedule_draft.describe(),
                        j.backend
                    ),
                    None => format!("\u{2713} [{id}] saved (paused)."),
                };
                let msg = std::mem::take(&mut self.schedule_message);
                self.schedule_reload();
                self.schedule_editing = false;
                self.schedule_message = msg;
            }
            Err(e) => self.schedule_message = format!("\u{2717} {e:#}"),
        }
    }

    /// Number of currently selected items across all categories.
    pub fn selected_count(&self) -> usize {
        self.categories
            .iter()
            .flat_map(|c| &c.items)
            .filter(|i| i.selected)
            .count()
    }

    /// Number of currently selected items within a specific category.
    pub fn selected_count_in(&self, cat_idx: usize) -> usize {
        self.categories
            .get(cat_idx)
            .map_or(0, |c| c.items.iter().filter(|i| i.selected).count())
    }

    /// Can root cleaners run right now: the process is root, or sudo was authenticated.
    pub fn can_run_root(&self) -> bool {
        self.is_root || self.sudo_ok
    }

    /// True if any selected item requires root and we don't already have it.
    pub fn selection_needs_root(&self) -> bool {
        !self.can_run_root()
            && self
                .categories
                .iter()
                .flat_map(|c| &c.items)
                .any(|i| i.selected && i.requires_root)
    }

    /// `(category_index, item_index)` pairs of every currently-selected item.
    pub fn selected_indices(&self) -> Vec<(usize, usize)> {
        self.categories
            .iter()
            .enumerate()
            .flat_map(|(ci, c)| {
                c.items
                    .iter()
                    .enumerate()
                    .filter(|(_, i)| i.selected)
                    .map(move |(ii, _)| (ci, ii))
            })
            .collect()
    }

    /// Fraction of the current run's operations completed so far, in
    /// `0.0..=1.0`. `0.0` when no run is in progress.
    /// Whether anything is in progress, i.e. the animation should be running (an idle
    /// window costs nothing).
    pub fn is_animating(&self) -> bool {
        self.is_running
            || self.previewing
            || self.board.is_scanning()
            || self.usage_deleting
            // The machines screen is live: it is read on every tick while it is open.
            || self.machines.is_some()
            // The disk usage browser is picked up on the animation tick.
            || self
                .usage
                .as_ref()
                .is_some_and(cleansys_core::engine::usage::Browser::measuring)
    }

    pub fn progress_fraction(&self) -> f32 {
        if self.operations_total == 0 {
            0.0
        } else {
            (self.operations_completed as f32 / self.operations_total as f32).clamp(0.0, 1.0)
        }
    }

    /// Whether this platform supports the interactive sudo-password
    /// elevation flow (Unix). Windows uses UAC/Administrator tokens instead.
    pub fn supports_sudo_prompt(&self) -> bool {
        cleansys_core::utils::supports_sudo_prompt()
    }

    /// Push a line to the activity log, keeping only the most recent entries.
    pub fn push_log(&mut self, line: impl Into<String>) {
        self.logs.push(line.into());
        if self.logs.len() > 500 {
            self.logs.remove(0);
        }
    }

    /// Mark every selected item as `Status::Pending` in preparation for a run.
    pub fn mark_selected_pending(&mut self) {
        for category in &mut self.categories {
            for item in &mut category.items {
                if item.selected {
                    item.status = Some(Status::Pending);
                }
            }
        }
    }

    /// Derive the full [`ThemeColors`] from the currently active core theme.
    ///
    /// Call this at the top of view functions: `let c = state.colors();`
    pub fn colors(&self) -> ThemeColors {
        ThemeColors::from_core(&cleansys_core::theme_by_index(self.theme_index))
    }

    /// Return a custom `iced::Theme` derived from the active core theme, for
    /// the top-level `iced::application(...).theme(...)` callback.
    pub fn iced_theme(&self) -> iced::Theme {
        crate::theme::iced_theme_for(self.theme_index)
    }

    /// The display name of the currently active theme.
    pub fn current_theme_name(&self) -> &'static str {
        cleansys_core::theme_names()
            .get(self.theme_index)
            .copied()
            .unwrap_or("Default")
    }

    /// Build the full [`cleansys_core::Settings`] snapshot for the current
    /// state (theme + selected cleaners), for persistence.
    pub fn current_settings(&self) -> cleansys_core::Settings {
        let selected_cleaners = self
            .categories
            .iter()
            .flat_map(|c| {
                let cat_name = c.name.clone();
                c.items
                    .iter()
                    .filter(|i| i.selected)
                    .map(move |i| cleansys_core::Settings::selection_key(&cat_name, &i.name))
            })
            .collect();

        let base = if cfg!(test) {
            cleansys_core::Settings::default()
        } else {
            cleansys_core::load_settings().unwrap_or_default()
        };
        cleansys_core::Settings {
            theme_name: Some(if self.follow_system {
                cleansys_core::SYSTEM_THEME_NAME.to_string()
            } else {
                self.current_theme_name().to_string()
            }),
            selected_cleaners,
            hide_empty: Some(self.hide_empty),
            confirm_before_run: Some(self.confirm_before_run),
            window_size: self.saved_window_size,
            log_height: Some(self.log_height.round() as u32),
            // Not edited here (scan threads, the scan opt-in/out lists): keep what is in
            // settings.json. The scan lists are written by `save_scan_pref`.
            detect_app_caches: Some(self.detect_apps),
            ..base
        }
    }

    /// Persist the current theme and cleaner selections to `settings.json`
    /// (best-effort; failures are logged but never surfaced to the UI).
    ///
    /// A no-op under `cfg(test)` so unit tests never touch the real
    /// `~/.config/cleansys/settings.json` (see the comment in [`Self::new`]).
    pub fn save_theme(&self) {
        if cfg!(test) {
            return;
        }
        if let Err(e) = cleansys_core::save_settings(&self.current_settings()) {
            log::warn!("failed to save theme preference: {e}");
        }
    }

    /// Remember a scan opt-in/out in `settings.json` (no-op under `cfg(test)`).
    pub fn save_scan_pref(&self, change: impl FnOnce(&mut cleansys_core::Settings)) {
        if cfg!(test) {
            return;
        }
        if let Err(e) = cleansys_core::update_settings(change) {
            log::warn!("failed to save scan preference: {e}");
        }
    }

    /// Persist the engine settings being edited (no-op under `cfg(test)`). `false` = failed.
    pub fn save_engine(&mut self) -> bool {
        if cfg!(test) {
            return true;
        }
        let mine = self.engine_cfg.clone();
        match cleansys_core::engine::EngineConfig::update(|c| {
            c.scan_roots = mine.scan_roots;
            c.max_depth = mine.max_depth;
            c.min_age_days = mine.min_age_days;
            c.exclude = mine.exclude;
            c.deep_roots = mine.deep_roots;
        }) {
            Ok(()) => true,
            Err(e) => {
                self.settings_message = format!("Could not save: {e}");
                false
            }
        }
    }

    /// Open the Settings / About dialog on `tab`, refreshing the engine settings from disk.
    pub fn open_settings(&mut self, tab: SettingsTab) {
        if !cfg!(test) {
            self.engine_cfg = cleansys_core::engine::EngineConfig::load();
            self.min_age_days = self.engine_cfg.min_age_days;
        }
        self.settings_tab = tab;
        self.settings_open = true;
        self.settings_message.clear();
        self.new_root.clear();
        self.new_deep_root.clear();
        self.new_exclude.clear();
    }

    /// Persist the current cleaner selections (and theme) to `settings.json`.
    /// A no-op under `cfg(test)` — see [`Self::save_theme`].
    pub fn save_selections(&self) {
        if cfg!(test) {
            return;
        }
        if let Err(e) = cleansys_core::save_settings(&self.current_settings()) {
            log::warn!("failed to save cleaner selections: {e}");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn new_loads_categories_and_defaults() {
        let state = CleanSysGui::new();
        assert!(state.categories.len() >= 2);
        assert_eq!(state.active_tab, 0);
        assert_eq!(state.selected_count(), 0);
        assert_eq!(state.logs, [] as [std::string::String; 0]);
        assert_eq!(state.total_bytes_cleaned, 0);
        assert!(!state.is_running);
        assert!(!state.needs_password);
    }

    #[test]
    fn selected_count_tracks_selections() {
        let mut state = CleanSysGui::new();
        assert_eq!(state.selected_count(), 0);
        state.categories[0].items[0].selected = true;
        assert_eq!(state.selected_count(), 1);
        assert_eq!(state.selected_count_in(0), 1);
        assert_eq!(state.selected_count_in(1), 0);
        state.categories[1].items[0].selected = true;
        assert_eq!(state.selected_count(), 2);
    }

    #[test]
    fn selected_count_in_out_of_range_is_zero() {
        let state = CleanSysGui::new();
        assert_eq!(state.selected_count_in(99), 0);
    }

    /// Find `(cat_idx, item_idx)` of a system item that actually requires
    /// root on this platform (not every "System Cleaners" entry does —
    /// e.g. Homebrew on macOS must not run as root).
    fn first_root_required_item(state: &CleanSysGui) -> (usize, usize) {
        for (ci, category) in state.categories.iter().enumerate() {
            for (ii, item) in category.items.iter().enumerate() {
                if item.requires_root {
                    return (ci, ii);
                }
            }
        }
        panic!("expected at least one root-requiring cleaner on this platform");
    }

    #[test]
    fn selection_needs_root_when_not_root_and_system_item_selected() {
        let mut state = CleanSysGui::new();
        state.is_root = false;
        assert!(!state.selection_needs_root());

        let (ci, ii) = first_root_required_item(&state);
        state.categories[ci].items[ii].selected = true;
        assert!(state.selection_needs_root());
    }

    #[test]
    fn selection_needs_root_false_when_already_root() {
        let mut state = CleanSysGui::new();
        state.is_root = true;
        let (ci, ii) = first_root_required_item(&state);
        state.categories[ci].items[ii].selected = true;
        assert!(!state.selection_needs_root());
    }

    #[test]
    fn selection_needs_root_false_for_user_only_selection() {
        let mut state = CleanSysGui::new();
        state.is_root = false;
        state.categories[0].items[0].selected = true;
        assert!(!state.selection_needs_root());
    }

    #[test]
    fn push_log_caps_at_500_entries() {
        let mut state = CleanSysGui::new();
        for i in 0..600 {
            state.push_log(format!("line {i}"));
        }
        assert_eq!(state.logs.len(), 500);
        // Oldest entries should have been evicted; the log should end with the
        // most recent line.
        assert_eq!(state.logs.last().unwrap(), "line 599");
    }

    #[test]
    fn mark_selected_pending_only_affects_selected_items() {
        let mut state = CleanSysGui::new();
        state.categories[0].items[0].selected = true;
        state.mark_selected_pending();

        assert!(matches!(
            state.categories[0].items[0].status,
            Some(Status::Pending)
        ));
        assert!(state.categories[0].items[1].status.is_none());
    }

    #[test]
    fn follow_system_is_saved_as_system_name() {
        let mut state = CleanSysGui::new();
        state.follow_system = true;
        assert_eq!(
            state.current_settings().theme_name.as_deref(),
            Some(cleansys_core::SYSTEM_THEME_NAME)
        );
        state.follow_system = false;
        assert_eq!(
            state.current_settings().theme_name.as_deref(),
            Some(state.current_theme_name())
        );
    }

    #[test]
    fn theme_index_defaults_in_range() {
        let state = CleanSysGui::new();
        assert!(state.theme_index < cleansys_core::theme_count());
    }

    #[test]
    fn current_theme_name_matches_index() {
        let mut state = CleanSysGui::new();
        state.theme_index = cleansys_core::theme_index_by_name("Dracula");
        assert_eq!(state.current_theme_name(), "Dracula");
    }

    #[test]
    fn current_theme_name_falls_back_for_out_of_range_index() {
        let mut state = CleanSysGui::new();
        state.theme_index = 9999;
        assert_eq!(state.current_theme_name(), "Default");
    }

    #[test]
    fn colors_does_not_panic_for_any_theme() {
        let mut state = CleanSysGui::new();
        for i in 0..cleansys_core::theme_count() {
            state.theme_index = i;
            let _ = state.colors();
            let _ = state.iced_theme();
        }
    }

    #[test]
    fn selected_indices_returns_selected_pairs() {
        let mut state = CleanSysGui::new();
        state.categories[0].items[0].selected = true;
        state.categories[0].items[2].selected = true;
        let indices = state.selected_indices();
        assert_eq!(indices, vec![(0, 0), (0, 2)]);
    }

    #[test]
    fn log_height_is_clamped_to_a_usable_range() {
        assert_eq!(clamp_log_height(1.0, 800.0), LOG_MIN_HEIGHT);
        assert_eq!(clamp_log_height(10_000.0, 800.0), 560.0);
        assert_eq!(clamp_log_height(200.4, 800.0), 200.0);
        // A tiny window still allows the default height.
        assert_eq!(clamp_log_height(500.0, 100.0), LOG_DEFAULT_HEIGHT);
    }

    #[test]
    fn progress_fraction_is_zero_with_no_operations() {
        let state = CleanSysGui::new();
        assert_eq!(state.progress_fraction(), 0.0);
    }

    #[test]
    fn progress_fraction_computes_ratio() {
        let mut state = CleanSysGui::new();
        state.operations_total = 4;
        state.operations_completed = 1;
        assert_eq!(state.progress_fraction(), 0.25);
        state.operations_completed = 4;
        assert_eq!(state.progress_fraction(), 1.0);
    }

    #[test]
    fn current_settings_includes_selected_cleaners() {
        let mut state = CleanSysGui::new();
        state.categories[0].items[0].selected = true;
        let name = state.categories[0].items[0].name.clone();
        let cat_name = state.categories[0].name.clone();
        let settings = state.current_settings();
        assert!(settings.is_selected(&cat_name, &name));
    }

    #[test]
    fn new_restores_selection_from_settings() {
        // Can't easily isolate the real config dir in a unit test, but we can
        // at least confirm current_settings() round-trips through is_selected
        // the same way new() consults it.
        let mut state = CleanSysGui::new();
        state.categories[0].items[1].selected = true;
        let settings = state.current_settings();
        let cat_name = state.categories[0].name.clone();
        let item_name = state.categories[0].items[1].name.clone();
        assert!(settings.is_selected(&cat_name, &item_name));
        assert!(!settings.is_selected(&cat_name, "Definitely Not A Real Cleaner"));
    }
}
