//! # cleansys-core
//!
//! Shared, framework-free logic reused by both the `cleansys-tui` (Ratatui)
//! and `cleansys-gui` (Iced) front-ends of `CleanSys`.
//!
//! | Module | What lives here |
//! |--------|-----------------|
//! | [`cleaners`] | System- and user-level cleaner implementations |
//! | [`model`] | UI-agnostic domain model (`CleanerItem`, `CleanerCategory`, `Status`) |
//! | [`auth`] | Sudo/root authentication helpers |
//! | [`utils`] | Permission checks, formatting, confirmation prompts |
//!
//! This crate has NO TUI or GUI dependencies.

#![allow(missing_docs)]

/// Shared progress-indicator look: spinner frames and the sweeping bar highlight.
pub mod anim;

/// About information (version, developer, links) shared by all front-ends.
pub mod appinfo;

/// Authentication helpers (sudo elevation) shared by all front-ends.
pub mod auth;

/// Cleaner implementations for system and user-level cleanup operations.
pub mod cleaners;

/// Declarative (TOML) cleaner engine: global caches, project build output, AI/LLM caches.
pub mod engine;

/// Framework-agnostic domain model (cleaner items, categories, run status).
pub mod model;

/// church (resilience, sagas, an injectable clock) for synchronous code.
pub mod resilience;

/// Background scanning: how much can every cleaner free?
pub mod scan;

/// What the category menu shows: one category, or all the cleaners of an area.
pub mod scope;

/// Persisted user preferences (theme, etc.), shared by the TUI and GUI.
pub mod settings;

/// Platform-agnostic UI theme presets, shared by the TUI and GUI.
pub mod theme;

/// Utility functions for permissions, formatting, and error handling.
pub mod utils;

// Convenience re-exports
pub use auth::{
    AuthFailure, SudoGate, authenticate_sudo, cache_sudo_password, cached_sudo_password,
    check_sudo_password, classify_sudo_failure, clear_cached_sudo_password, sudo_gate,
};
pub use cleaners::cleaned_item::{
    CleanedItem, CleanedItemType, CleanerFn, CleaningResult, RunOptions, cleaner_fn,
};
pub use cleaners::{system_cleaners, user_cleaners};
pub use model::{CleanerCategory, CleanerItem, Risk, Status, load_categories, select_recommended};
pub use scan::{
    Drained, EntryState, OVERVIEW_TOP, Overview, RISK_NAMES, ScanBoard, ScanEntry, ScanHandle,
    ScanInfo, ScanJob, ScanJobs, disabled_positions, scan_off_badge, scan_off_count, scan_off_note,
    spawn_scan, spawn_scan_filtered, spawn_scan_with,
};
pub use scope::{Scope, nav_scopes, nav_scopes_with_off};
pub use settings::{Settings, load_settings, save_settings, update_settings};
pub use theme::system::{
    SYSTEM_THEME_NAME, current_system_theme_index, detect_system_dark, is_system_name,
    system_dark_cached, system_theme_index,
};
pub use theme::{
    AppTheme, CURATED_THEME_COUNT, CURATED_THEME_NAMES, Rgb, theme_by_index, theme_count,
    theme_index_by_name, theme_names,
};
pub use utils::{
    check_root, confirm, format_size, get_size, print_error, print_header, remove_dir_all_parallel,
};
