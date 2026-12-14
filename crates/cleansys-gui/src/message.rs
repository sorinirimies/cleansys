//! Message type for the CleanSys Iced GUI.

/// All state-transition triggers for the `CleanSys` GUI.
#[derive(Debug, Clone)]
pub enum Message {
    /// Toggle whether a cleaner item (`category_index`, `item_index`) is selected.
    ToggleItem(usize, usize),
    /// Select every item in a category.
    SelectAllCategory(usize),
    /// Deselect every item in a category.
    DeselectAllCategory(usize),
    /// Deselect every item across every category.
    DeselectAllEverywhere,
    /// Switch the active category tab.
    SwitchCategoryTab(usize),
    /// Open the "All" entry of the user-land (`false`) or system (`true`) side.
    SwitchAllTab(bool),
    /// Tick / untick every cleaner of that side.
    SelectAllScope(bool, bool),
    /// User picked a different theme from the theme selector.
    ThemeChanged(usize),
    /// Periodic re-check of the OS appearance while following the system theme.
    SystemThemeTick,
    /// User clicked "Run selected" — shows the confirmation dialog rather
    /// than cleaning immediately.
    RequestRun,
    /// User confirmed the run in the confirmation dialog.
    ConfirmRun,
    /// User cancelled the run confirmation dialog.
    CancelRunRequest,
    /// User clicked "Preview" — measure what would be cleaned without
    /// deleting anything.
    RequestPreview,
    /// User dismissed the preview results dialog.
    ClosePreview,
    /// A single cleaner's preview measurement finished.
    PreviewFinished(usize, usize, Result<cleansys_core::CleaningResult, String>),
    /// The password field in the sudo authentication dialog changed.
    PasswordChanged(String),
    /// User pressed Enter / clicked "Authenticate" on the password dialog.
    PasswordSubmit,
    /// User cancelled the sudo authentication dialog.
    PasswordCancel,
    /// A background sudo authentication attempt finished.
    AuthenticationResult(Result<(), String>),
    /// User acknowledged the "needs Administrator" notice (Windows).
    AdminNoticeAcknowledged,
    /// User clicked "Relaunch as Administrator" (Windows only).
    RelaunchAsAdmin,
    /// A single cleaner (`category_index`, `item_index`) finished running.
    /// `Ok(result)` with structured per-item detail on success, `Err(message)` on failure.
    OperationFinished(usize, usize, Result<cleansys_core::CleaningResult, String>),
    /// Clear the operation log and reset counters for a fresh run.
    ClearLog,
    /// The search box changed (filters cleaners across every category).
    SearchChanged(String),
    /// Clear the search box.
    ClearSearch,
    /// Measure how much every cleaner could free (read-only), in the background.
    ScanAll,
    /// Stop the running scan (keeps the sizes found so far).
    StopScan,
    /// One cleaner's background scan finished.
    /// `(scan generation, category, item, result)`; results of a replaced scan are ignored.
    ScanItemFinished(u64, usize, usize, cleansys_core::ScanInfo),
    /// A stopped scan's pending result channel closed (nothing to do).
    ScanStopped,
    /// Opt a cleaner in / out of scanning.
    ToggleScan(usize, usize),
    /// Opt a whole category in / out of scanning.
    ToggleCategoryScan(usize),
    /// Toggle hiding cleaners that have nothing to clean.
    ToggleHideEmpty,
    ToggleDetectApps,
    /// The user grabbed the activity panel's top edge.
    LogDragStart,
    /// The cursor moved (window y) during a panel drag.
    LogDragMoved(f32),
    /// The mouse button was released.
    LogDragEnd,
    /// One animation step (spinner / progress-bar highlight).
    AnimationTick,
    /// Resize the window to a preset (⌘1–4).
    WindowPreset(crate::window::WindowPreset),
    /// Grow / shrink the window by a factor (⌘+ / ⌘−).
    WindowScale(f32),
    /// Back to the default size (⌘0).
    WindowReset,
    /// Toggle full screen (F11 / ⌃⌘F).
    ToggleFullscreen,
    /// Toggle maximised (⌘⇧M).
    ToggleMaximize,
    /// The window was resized (by the user, a shortcut or the window manager).
    WindowResized(f32, f32),
    /// Persist the window size (debounced).
    SaveWindowSize,
    /// Open the Settings / About dialog on a tab.
    OpenSettings(crate::state::SettingsTab),
    /// Close the Settings / About dialog.
    CloseSettings,
    /// Switch tab inside the dialog.
    SettingsTabSelected(crate::state::SettingsTab),
    /// Scan depth chosen in the settings.
    SetMaxDepth(usize),
    /// Toggle "ask before cleaning".
    ToggleConfirm,
    NewRootChanged(String),
    AddRoot,
    RemoveRoot(usize),
    NewDeepRootChanged(String),
    AddDeepRoot,
    RemoveDeepRoot(usize),
    NewExcludeChanged(String),
    AddExclude,
    RemoveExclude(usize),
    /// Open a link from the About tab in the browser.
    OpenUrl(String),
    /// Expand/collapse one cleaner's per-path details.
    ToggleExpand(usize, usize),
    /// Tick/untick one path in a cleaner's details (by absolute path).
    ToggleEntry(String),
    /// Tick/untick every path of one cleaner.
    SetEntries(usize, usize, bool),
    /// Day selector: only offer project build output idle at least this many days.
    SetMinAge(u64),
    /// Show/hide the activity log drawer.
    ToggleLog,
    /// Tick exactly the recommended cleaners (safe, user-land unless root).
    SelectRecommended,
    /// Open the automatic-cleaning (schedule) dialog.
    OpenSchedule,
    /// Close the schedule dialog.
    CloseSchedule,
    ScheduleFrequency(cleansys_core::engine::schedule::Frequency),
    ScheduleHour(u8),
    ScheduleMinute(u8),
    /// Interval (1–59 min) for minute-based schedules.
    ScheduleInterval(u8),
    /// Weekday (0 = Sunday) for weekly schedules.
    ScheduleWeekday(u8),
    /// Day of month (1–28) for monthly schedules.
    ScheduleDayOfMonth(u8),
    ScheduleScope(cleansys_core::engine::schedule::Scope),
    ScheduleBackend(cleansys_core::engine::schedule::Backend),
    /// Install / update the OS job from the dialog's values.
    ScheduleApply,
    /// Start a new schedule in the editor.
    ScheduleNew,
    /// Edit the schedule with this id.
    ScheduleEdit(String),
    /// Leave the editor, back to the list.
    ScheduleBack,
    /// Pause the schedule with this id, or resume it when paused.
    ScheduleToggle(String),
    /// Delete the schedule with this id (asks for a second press).
    ScheduleDelete(String),
    /// `Esc`: close the top dialog, else stop the scan, else clear the search.
    Escape,
    /// Put the cursor in the search box.
    FocusSearch,
    /// A key for the disk usage browser (ignored when it is closed).
    UsageKey(crate::keys::UsageKey),
    /// Open the Machines screen (the fleet, live).
    OpenMachines,
    /// Close it.
    CloseMachines,
    /// Ask every machine to describe itself again.
    MachinesRefresh,
    /// Scan every machine (a dry run).
    MachinesScan,
    /// Ask to clean (opens the confirmation).
    MachinesClean,
    /// Yes: clean the machines named in the confirmation.
    MachinesConfirm,
    /// No.
    MachinesCancel,
    /// Highlight machine `n`.
    MachinesSelect(usize),
    /// Open the dashboard (what the last scan found, summed up).
    OpenOverview,
    /// Close the dashboard.
    CloseOverview,
    /// Open the disk usage browser on the home folder.
    OpenUsage,
    /// Close the disk usage browser.
    CloseUsage,
    /// Open entry `n` of the shown folder.
    UsageOpen(usize),
    /// Back to the folder above.
    UsageUp,
    /// Measure again from the home folder.
    UsageRestart,
    /// Ask to delete entry `n` (opens the confirmation).
    UsageDelete(usize),
    /// Switch the pending delete between the trash and permanent.
    UsageTogglePermanent,
    /// Drop the pending delete.
    UsageCancel,
    /// Carry out the pending delete (on a worker thread).
    UsageConfirm,
    /// A delete finished.
    UsageDeleted(
        cleansys_core::engine::usage::PendingDelete,
        Result<(), String>,
    ),
}
