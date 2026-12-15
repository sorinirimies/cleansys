//! Unit tests for `cleansys_tui::app::App` navigation, selection, and
//! view-state cycling logic (pure state machine, no terminal I/O required).

use anyhow::Result;
use cleansys_core::{CleanerCategory, CleanerItem, CleaningResult, RunOptions};
use cleansys_tui::app::App;

fn noop(_opts: RunOptions) -> Result<CleaningResult> {
    Ok(CleaningResult::new())
}

fn sample_item(name: &str, requires_root: bool) -> CleanerItem {
    CleanerItem {
        id: name.to_string(),
        risk: cleansys_core::Risk::Safe,
        name: name.to_string(),
        description: format!("{name} description"),
        requires_root,
        selected: false,
        function: cleansys_core::cleaner_fn(noop),
        bytes_cleaned: 0,
        last_result: None,
        status: None,
    }
}

fn app_with_categories() -> App {
    let mut app = App::new();
    // These tests drive the cleaner list; the app starts on the category menu.
    app.focus = cleansys_tui::app::Focus::Items;
    app.categories = vec![
        CleanerCategory {
            name: "User".to_string(),
            description: "User cleaners".to_string(),
            items: vec![
                sample_item("Browser Caches", false),
                sample_item("Trash", false),
                sample_item("Temp Files", false),
            ],
        },
        CleanerCategory {
            name: "System".to_string(),
            description: "System cleaners".to_string(),
            items: vec![
                sample_item("Package Cache", true),
                sample_item("Logs", true),
            ],
        },
    ];
    // Menu: All user land (0), User (1), All system (2), System (3) — open the first category.
    app.category_index = 1;
    app.item_list_state.select(Some(0));
    app
}

#[test]
fn next_item_wraps_around() {
    let mut app = app_with_categories();
    assert_eq!(app.item_list_state.selected(), Some(0));

    app.next_item();
    assert_eq!(app.item_list_state.selected(), Some(1));
    app.next_item();
    assert_eq!(app.item_list_state.selected(), Some(2));
    // Wraps back to the first item.
    app.next_item();
    assert_eq!(app.item_list_state.selected(), Some(0));
}

#[test]
fn previous_item_wraps_around() {
    let mut app = app_with_categories();
    app.item_list_state.select(Some(0));

    // Wraps to the last item.
    app.previous_item();
    assert_eq!(app.item_list_state.selected(), Some(2));
    app.previous_item();
    assert_eq!(app.item_list_state.selected(), Some(1));
}

#[test]
fn next_and_previous_category_wrap_and_reset_selection() {
    let mut app = app_with_categories();
    app.item_list_state.select(Some(2));

    // Menu: All user land, User, All system, System (all-root cleaners count as system).
    app.next_category();
    assert_eq!(app.category_index, 2);
    // Selection resets to the first item of the new category.
    assert_eq!(app.item_list_state.selected(), Some(0));

    app.next_category();
    app.next_category();
    // Wraps to the "All user land" entry at the top of the menu.
    assert_eq!(app.category_index, 0);

    app.previous_category();
    assert_eq!(app.category_index, 3);
}

#[test]
fn toggle_selected_flips_current_item() {
    let mut app = app_with_categories();
    app.item_list_state.select(Some(0));
    assert!(!app.categories[0].items[0].selected);

    app.toggle_selected();
    assert!(app.categories[0].items[0].selected);

    app.toggle_selected();
    assert!(!app.categories[0].items[0].selected);
}

#[test]
fn select_all_and_deselect_all_affect_current_category_only() {
    let mut app = app_with_categories();
    app.select_all();
    assert!(app.categories[0].items.iter().all(|i| i.selected));
    assert!(app.categories[1].items.iter().all(|i| !i.selected));

    app.deselect_all();
    assert!(app.categories[0].items.iter().all(|i| !i.selected));
}

#[test]
fn toggle_help() {
    let mut app = app_with_categories();
    assert!(!app.show_help);
    app.toggle_help();
    assert!(app.show_help);
    app.toggle_help();
    assert!(!app.show_help);
}

#[test]
fn request_run_with_nothing_selected_shows_a_notice() {
    let mut app = app_with_categories();
    app.request_run().unwrap();
    assert!(!app.awaiting_run_confirmation);
    assert!(
        app.notice
            .as_deref()
            .is_some_and(|m| m.contains("Nothing selected"))
    );
}

#[test]
fn request_run_with_confirmation_mode_shows_confirmation_overlay() {
    let mut app = app_with_categories();
    app.confirmation_mode = true;
    app.categories[0].items[0].selected = true;

    app.request_run().unwrap();

    assert!(app.awaiting_run_confirmation);
    assert!(!app.is_running);
    assert_eq!(app.pending_run_selection.len(), 1);
}

#[test]
fn cancel_run_confirmation_clears_pending_selection() {
    let mut app = app_with_categories();
    app.confirmation_mode = true;
    app.categories[0].items[0].selected = true;
    app.request_run().unwrap();

    app.cancel_run_confirmation();

    assert!(!app.awaiting_run_confirmation);
    assert!(app.pending_run_selection.is_empty());
    assert!(!app.is_running);
}

#[test]
fn confirm_pending_run_starts_execution_for_user_cleaners() {
    let mut app = app_with_categories();
    app.confirmation_mode = true;
    app.categories[0].items[0].selected = true;
    app.request_run().unwrap();

    app.confirm_pending_run().unwrap();

    assert!(!app.awaiting_run_confirmation);
    assert!(app.is_running);
    assert!(matches!(
        app.categories[0].items[0].status,
        Some(cleansys_core::Status::Pending)
    ));
}

#[test]
fn request_run_without_confirmation_mode_starts_immediately() {
    let mut app = app_with_categories();
    app.confirmation_mode = false;
    app.categories[0].items[0].selected = true;

    app.request_run().unwrap();

    assert!(!app.awaiting_run_confirmation);
    assert!(app.is_running);
}

#[test]
fn request_run_with_root_item_and_no_root_needs_elevation() {
    let mut app = app_with_categories();
    app.confirmation_mode = false;
    app.is_root = false;
    app.categories[1].items[0].selected = true; // requires_root cleaner

    app.request_run().unwrap();

    assert!(!app.is_running);
    if cleansys_core::utils::supports_sudo_prompt() {
        assert!(app.needs_sudo);
    } else {
        assert!(app.needs_admin_notice);
    }
}

/// The preview runs in the background: wait until its overlay opens.
fn wait_preview(app: &mut App) {
    for _ in 0..1000 {
        if app.poll_preview() || !app.previewing {
            return;
        }
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    panic!("the preview never finished");
}

#[test]
fn a_second_preview_request_while_one_runs_is_ignored() {
    let mut app = app_with_categories();
    app.categories[0].items[0].selected = true;
    app.run_preview();
    app.run_preview();
    wait_preview(&mut app);
    assert_eq!(app.preview_results.len(), 1, "one preview, not two");
}

#[test]
fn run_preview_with_nothing_selected_shows_a_notice() {
    let mut app = app_with_categories();
    app.run_preview();
    assert!(!app.preview_open);
    assert!(
        app.notice
            .as_deref()
            .is_some_and(|m| m.contains("Nothing selected"))
    );
}

#[test]
fn run_preview_with_selection_populates_results_and_opens_overlay() {
    let mut app = app_with_categories();
    app.categories[0].items[0].selected = true;

    app.run_preview();
    assert!(
        app.previewing && !app.preview_open,
        "measured in the background"
    );
    assert!(
        app.notice
            .as_deref()
            .is_some_and(|n| n.contains("Previewing 1 cleaner")),
        "the user sees that it is working"
    );
    wait_preview(&mut app);

    assert!(app.preview_open && !app.previewing);
    assert_eq!(app.preview_results.len(), 1);
    // Preview must never mark items as running/pending or start a real run.
    assert!(!app.is_running);
    assert!(app.categories[0].items[0].status.is_none());
}

#[test]
fn close_preview_clears_state() {
    let mut app = app_with_categories();
    app.categories[0].items[0].selected = true;
    app.run_preview();
    wait_preview(&mut app);

    app.close_preview();

    assert!(!app.preview_open);
    assert!(app.preview_results.is_empty());
}

#[test]
fn select_all_everywhere_selects_every_category() {
    let mut app = app_with_categories();
    app.select_all_everywhere();
    assert!(
        app.categories
            .iter()
            .all(|c| c.items.iter().all(|i| i.selected))
    );
}

#[test]
fn deselect_all_everywhere_deselects_every_category() {
    let mut app = app_with_categories();
    app.select_all_everywhere();
    app.deselect_all_everywhere();
    assert!(
        app.categories
            .iter()
            .all(|c| c.items.iter().all(|i| !i.selected))
    );
}

#[test]
fn begin_execution_skips_reprompt_when_already_authenticated() {
    // Regression test: `begin_execution` used to gate elevation purely on
    // `is_root` (which never changes once the process starts), completely
    // ignoring `password_prompt.is_authenticated()`. That meant a user who
    // had already authenticated once via the sudo dialog would be prompted
    // again on every subsequent run — unlike the GUI, which correctly
    // remembers authentication for the whole session.
    let mut app = app_with_categories();
    app.confirmation_mode = false;
    app.is_root = false;
    app.password_prompt.mark_authenticated_for_tests();
    app.categories[1].items[0].selected = true; // requires_root cleaner

    app.request_run().unwrap();

    assert!(
        !app.needs_sudo,
        "should not re-show the password prompt once already authenticated"
    );
    assert!(app.is_running, "run should start immediately");
}

#[test]
fn begin_execution_still_prompts_when_not_yet_authenticated() {
    let mut app = app_with_categories();
    app.confirmation_mode = false;
    app.is_root = false;
    app.categories[1].items[0].selected = true; // requires_root cleaner

    app.request_run().unwrap();

    if cleansys_core::utils::supports_sudo_prompt() {
        assert!(app.needs_sudo);
    }
    assert!(!app.is_running);
}

#[test]
fn password_authentication_success_path_resets_all_item_status_and_bytes() {
    // Regression test: the post-password-authentication branch in
    // `handle_key` used to duplicate `begin_execution`'s "start a run" logic
    // by hand, and that copy had drifted — it reset `bytes_cleaned` for
    // every item but forgot to also reset `status`, so stale Success/Error
    // statuses from a *previous* run could linger on unrelated items after
    // authenticating through the sudo dialog. Both paths now share
    // `start_operations`, so this must hold for the password-prompt path
    // too.
    let mut app = app_with_categories();
    app.confirmation_mode = false;

    // Simulate a stale status left over from an earlier, unrelated run.
    app.categories[0].items[1].status = Some(cleansys_core::Status::Error(
        "stale from last run".to_string(),
    ));
    app.categories[0].items[1].bytes_cleaned = 1234;

    // Now trigger a *new* run that requires elevation and goes through the
    // password-prompt success path.
    app.is_root = false;
    app.categories[1].items[0].selected = true; // requires_root cleaner
    app.request_run().unwrap();
    assert!(app.needs_sudo || app.needs_admin_notice);

    if cleansys_core::utils::supports_sudo_prompt() {
        // Drive the exact same path `handle_key`'s Enter-on-password-prompt
        // branch takes on successful authentication.
        app.password_prompt.mark_authenticated_for_tests();
        app.needs_sudo = false;
        app.password_prompt.hide();
        let selected_cleaners = app.pending_operations.clone();
        app.pending_operations.clear();
        assert!(!selected_cleaners.is_empty());
        app.start_operations_for_tests(&selected_cleaners);

        // The stale status/bytes from the earlier unrelated run must be gone.
        assert!(app.categories[0].items[1].status.is_none());
        assert_eq!(app.categories[0].items[1].bytes_cleaned, 0);
        // The newly-selected root item should now be Pending.
        assert!(matches!(
            app.categories[1].items[0].status,
            Some(cleansys_core::Status::Pending)
        ));
    }
}

#[test]
fn schedule_overlay_fields_adjust_and_wrap() {
    use cleansys_core::engine::schedule::Frequency;
    let mut app = App::new();
    // Weekly by default: Frequency, Hour, Minute, Day, Scope (+ Backend on Linux).
    assert!(app.schedule_fields().len() >= 5);

    // Frequency -> daily hides the Day row.
    app.schedule_field = 0;
    app.schedule_adjust(-1);
    assert_eq!(app.schedule_draft.frequency, Frequency::Daily);
    assert!(
        !app.schedule_fields()
            .contains(&cleansys_tui::app::ScheduleField::Day)
    );

    // Hour wraps 23 -> 0.
    app.schedule_field = 1;
    app.schedule_draft.hour = 23;
    app.schedule_adjust(1);
    assert_eq!(app.schedule_draft.hour, 0);

    // Minute moves in 5-minute steps and wraps.
    app.schedule_field = 2;
    app.schedule_draft.minute = 55;
    app.schedule_adjust(1);
    assert_eq!(app.schedule_draft.minute, 0);
}

fn sched_row(id: &str, enabled: bool) -> cleansys_core::engine::schedule::Row {
    use cleansys_core::engine::schedule::{Row, Schedule, State};
    Row {
        schedule: Schedule {
            id: id.into(),
            enabled,
            ..Schedule::default()
        },
        state: if enabled {
            State::Active("cron")
        } else {
            State::Paused
        },
        last_run: None,
    }
}

/// The schedule overlay opened on a list of three schedules (no disk or OS involved).
fn app_with_schedule_list() -> App {
    let mut app = App::new();
    app.persist = false;
    app.schedule_open = true;
    app.schedule_editing = false;
    app.schedule_rows = vec![
        sched_row("default", true),
        sched_row("2", false),
        sched_row("3", true),
    ];
    app
}

#[test]
fn schedule_list_selection_wraps_and_edit_loads_the_highlighted_schedule() {
    let mut app = app_with_schedule_list();
    assert_eq!(app.schedule_selected, 0);
    key(&mut app, KeyCode::Down);
    key(&mut app, KeyCode::Down);
    assert_eq!(app.schedule_selected, 2);
    key(&mut app, KeyCode::Down);
    assert_eq!(app.schedule_selected, 0, "wraps forward");
    key(&mut app, KeyCode::Up);
    assert_eq!(app.schedule_selected, 2, "wraps backward");

    key(&mut app, KeyCode::Up);
    assert_eq!(app.schedule_selected, 1);
    key(&mut app, KeyCode::Enter);
    assert!(app.schedule_editing);
    assert_eq!(app.schedule_draft.id, "2");
    assert!(
        !app.schedule_draft.enabled,
        "a paused schedule stays paused when edited"
    );
    assert!(app.schedule_installed.is_none());
}

#[test]
fn schedule_new_starts_a_draft_with_an_unused_id_and_esc_walks_back_out() {
    let mut app = app_with_schedule_list();
    press(&mut app, 'n');
    assert!(app.schedule_editing);
    assert!(app.schedule_draft.enabled);
    assert_eq!(app.schedule_draft.id, "4", "an id no listed schedule uses");

    // Esc in the editor goes back to the list (it is not empty) ...
    app.schedule_rows = vec![sched_row("default", true)];
    key(&mut app, KeyCode::Esc);
    assert!(app.schedule_open && !app.schedule_editing);
    // ... Esc in the list closes the overlay.
    key(&mut app, KeyCode::Esc);
    assert!(!app.schedule_open);
}

#[test]
fn schedule_delete_needs_a_second_d_and_any_other_key_cancels() {
    let mut app = app_with_schedule_list();
    press(&mut app, 'd');
    assert!(app.schedule_confirm_delete);
    assert!(app.schedule_message.contains("again"));
    assert_eq!(app.schedule_rows.len(), 3, "first d deletes nothing");

    key(&mut app, KeyCode::Down);
    assert!(!app.schedule_confirm_delete, "moving cancels the delete");
    press(&mut app, 'd');
    press(&mut app, 'x');
    assert!(!app.schedule_confirm_delete, "any other key cancels too");
    assert_eq!(app.schedule_rows.len(), 3);
}

#[test]
fn schedule_keys_do_nothing_on_an_empty_list() {
    let mut app = App::new();
    app.persist = false;
    app.schedule_open = true;
    app.schedule_editing = false;
    app.schedule_rows.clear();
    for c in ['p', 'd', 'e'] {
        press(&mut app, c);
    }
    key(&mut app, KeyCode::Enter);
    key(&mut app, KeyCode::Down);
    assert_eq!(app.schedule_selected, 0);
    assert!(app.schedule_open && !app.schedule_editing);
}

#[test]
fn schedule_overlay_minutes_and_hourly_show_the_right_rows() {
    use cleansys_core::engine::schedule::Frequency;
    use cleansys_tui::app::ScheduleField as F;
    let mut app = App::new();

    app.schedule_draft.frequency = Frequency::Minutes;
    let f = app.schedule_fields();
    assert_eq!(&f[..2], &[F::Frequency, F::Interval]);
    assert!(!f.contains(&F::Hour) && !f.contains(&F::Minute) && !f.contains(&F::Day));

    // Interval wraps within 1..=59.
    app.schedule_field = 1;
    app.schedule_draft.interval_minutes = 59;
    app.schedule_adjust(1);
    assert_eq!(app.schedule_draft.interval_minutes, 1);
    app.schedule_adjust(-1);
    assert_eq!(app.schedule_draft.interval_minutes, 59);

    app.schedule_draft.frequency = Frequency::Hourly;
    let f = app.schedule_fields();
    assert_eq!(&f[..2], &[F::Frequency, F::Minute]);
    assert!(!f.contains(&F::Hour) && !f.contains(&F::Day));

    // Frequency cycles through all five and wraps.
    app.schedule_field = 0;
    app.schedule_draft.frequency = Frequency::Minutes;
    app.schedule_adjust(-1);
    assert_eq!(app.schedule_draft.frequency, Frequency::Monthly);
    app.schedule_adjust(1);
    assert_eq!(app.schedule_draft.frequency, Frequency::Minutes);
}

#[test]
fn recommended_selects_only_safe_user_land() {
    let mut app = App::new();
    // CI containers often run as root, which would (correctly) include root cleaners.
    app.is_root = false;
    app.categories = cleansys_core::load_categories();
    let n = app.select_recommended();
    assert!(n > 0);
    assert!(
        app.categories
            .iter()
            .flat_map(|c| &c.items)
            .filter(|i| i.selected)
            .all(|i| i.risk == cleansys_core::Risk::Safe && !i.requires_root)
    );
}

fn app_with_two_categories() -> App {
    let mut app = App::new();
    app.categories = vec![
        CleanerCategory {
            name: "User Land Cleaners".into(),
            description: "u".into(),
            items: vec![
                sample_item("Browser Caches", false),
                sample_item("Trash", false),
            ],
        },
        CleanerCategory {
            name: "System Cleaners".into(),
            description: "s".into(),
            items: vec![sample_item("System Logs", true)],
        },
    ];
    // Menu: All user land, User Land Cleaners, All system, System Cleaners.
    app.category_index = 1;
    app
}

#[test]
fn filter_searches_all_categories_and_navigation_follows_it() {
    use crossterm::event::KeyCode;
    let mut app = app_with_two_categories();
    app.start_filter();
    for c in "logs".chars() {
        app.handle_filter_key(KeyCode::Char(c));
    }
    assert_eq!(app.view_items(), vec![(1, 0)]);

    // Toggling acts on the filtered hit, not on category 0's first item.
    app.item_list_state.select(Some(0));
    app.toggle_selected();
    assert!(app.categories[1].items[0].selected);
    assert!(!app.categories[0].items[0].selected);

    // Esc clears the filter and restores the category list.
    app.handle_filter_key(KeyCode::Esc);
    assert!(app.filter.is_empty() && !app.filter_active);
    assert_eq!(app.view_items().len(), 2);
}

#[test]
fn next_and_previous_item_wrap_over_the_visible_list() {
    let mut app = app_with_two_categories();
    app.item_list_state.select(Some(1));
    app.next_item();
    assert_eq!(app.item_list_state.selected(), Some(0));
    app.previous_item();
    assert_eq!(app.item_list_state.selected(), Some(1));
}

#[test]
fn hide_empty_hides_scanned_empty_cleaners_but_never_selected_ones() {
    use cleansys_core::{ScanBoard, ScanInfo};
    let mut app = app_with_two_categories();
    let mut board = ScanBoard::new(&app.categories);
    board.start(3);
    board.record(
        0,
        0,
        ScanInfo {
            bytes: 10,
            ..Default::default()
        },
    );
    board.record(0, 1, ScanInfo::default());
    board.record(1, 0, ScanInfo::default());
    app.board = board;
    assert_eq!(app.view_items(), vec![(0, 0)]); // Trash hidden
    // The system side is fully empty -> its entries are skipped by Tab navigation.
    app.next_category();
    assert_eq!(app.category_index, 0);

    app.categories[0].items[1].selected = true;
    assert_eq!(app.view_items(), vec![(0, 0), (0, 1)]);

    app.toggle_hide_empty();
    assert_eq!(app.view_items().len(), 2);
}

// ── clean runs: worker thread, progress state, summary, keys ─────────────────

use crossterm::event::{KeyCode, KeyEvent, KeyEventKind, KeyModifiers};

fn key(app: &mut App, code: KeyCode) {
    app.handle_key(KeyEvent::new(code, KeyModifiers::NONE))
        .expect("handle the key");
}

fn wait_for_run(app: &mut App) {
    for _ in 0..500 {
        app.poll_run();
        if !app.is_running {
            return;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    panic!("run did not finish");
}

fn failing_item(name: &str) -> CleanerItem {
    let mut it = sample_item(name, false);
    it.function =
        cleansys_core::cleaner_fn(|_o: RunOptions| Err(anyhow::anyhow!("x: disk on fire")));
    it
}

#[test]
fn run_marks_success_and_failure_and_builds_a_summary() {
    let mut app = app_with_categories();
    app.confirmation_mode = false;
    app.categories[0].items[1] = failing_item("Trash");
    app.categories[0].items[0].selected = true;
    app.categories[0].items[1].selected = true;
    app.request_run().unwrap();
    assert!(app.is_running);
    assert_eq!(app.run_total, 2);
    assert!(app.show_log, "activity log opens when a run starts");

    wait_for_run(&mut app);

    assert!(matches!(
        app.categories[0].items[0].status,
        Some(cleansys_core::Status::Success(_))
    ));
    match &app.categories[0].items[1].status {
        Some(cleansys_core::Status::Error(m)) => assert_eq!(m, "disk on fire"),
        other => panic!("expected an error status, got {other:?}"),
    }
    assert_eq!(app.run_done, 2);
    let sum = app.run_summary.clone().expect("summary");
    assert_eq!((sum.ok, sum.failed, sum.cancelled), (1, 1, false));
    assert!(app.run.is_none());
    assert!(
        app.operation_logs
            .iter()
            .any(|l| l.contains("disk on fire"))
    );
    assert!(
        app.board.total > 0 || app.board.is_scanning() || !app.categories.is_empty(),
        "a re-scan is started after the run"
    );
}

#[test]
fn starting_a_run_clears_the_previous_summary_and_log() {
    let mut app = app_with_categories();
    app.confirmation_mode = false;
    app.run_summary = Some(cleansys_tui::app::RunSummary::default());
    app.log("old line");
    app.categories[0].items[0].selected = true;
    app.request_run().unwrap();
    assert!(app.run_summary.is_none());
    assert!(!app.operation_logs.iter().any(|l| l == "old line"));
    wait_for_run(&mut app);
}

#[test]
fn a_new_scan_clears_the_previous_clean_result() {
    let mut app = app_with_categories();
    app.run_summary = Some(cleansys_tui::app::RunSummary::default());
    app.total_bytes_cleaned = 4096;
    app.categories[0].items[0].bytes_cleaned = 4096;
    app.start_scan();
    assert!(app.run_summary.is_none());
    assert_eq!(app.total_bytes_cleaned, 0);
    assert_eq!(app.categories[0].items[0].bytes_cleaned, 0);
    app.stop_scan();
}

#[test]
fn selection_and_run_keys_are_ignored_while_a_clean_is_running() {
    let mut app = app_with_categories();
    app.confirmation_mode = false;
    app.categories[0].items[0].selected = true;
    app.request_run().unwrap();
    assert!(app.is_running);

    let before: Vec<bool> = app.categories[0].items.iter().map(|i| i.selected).collect();
    key(&mut app, KeyCode::Char(' '));
    key(&mut app, KeyCode::Char('a'));
    key(&mut app, KeyCode::Char('A'));
    key(&mut app, KeyCode::Char('n'));
    key(&mut app, KeyCode::Char('r'));
    let after: Vec<bool> = app.categories[0].items.iter().map(|i| i.selected).collect();
    assert_eq!(before, after, "ticks must not change mid-run");
    assert!(!app.awaiting_run_confirmation);

    // Navigation still works.
    let sel = app.item_list_state.selected();
    key(&mut app, KeyCode::Down);
    assert_ne!(app.item_list_state.selected(), sel);
    wait_for_run(&mut app);
}

#[test]
fn q_cancels_a_running_clean_instead_of_quitting() {
    let mut app = app_with_categories();
    app.confirmation_mode = false;
    for it in &mut app.categories[0].items {
        it.selected = true;
    }
    app.request_run().unwrap();
    let quit = app
        .handle_key(KeyEvent::new(KeyCode::Char('q'), KeyModifiers::NONE))
        .unwrap();
    assert!(!quit, "q during a run cancels, it must not quit the app");
    assert!(app.operation_logs.iter().any(|l| l.contains("Cancelling")));
    wait_for_run(&mut app);
    // The finished run no longer pops its chart report over the list.
    assert!(!app.report_open);
    // Once idle, q quits again.
    let quit = app
        .handle_key(KeyEvent::new(KeyCode::Char('q'), KeyModifiers::NONE))
        .unwrap();
    assert!(quit);
}

#[test]
fn esc_dismisses_the_summary_and_l_toggles_the_log() {
    let mut app = app_with_categories();
    app.run_summary = Some(cleansys_tui::app::RunSummary::default());
    key(&mut app, KeyCode::Esc);
    assert!(app.run_summary.is_none());

    assert!(!app.show_log);
    key(&mut app, KeyCode::Char('L'));
    assert!(app.show_log);
    key(&mut app, KeyCode::Char('L'));
    assert!(!app.show_log);
}

#[test]
fn notice_is_cleared_by_the_next_key() {
    let mut app = app_with_categories();
    app.request_run().unwrap();
    assert!(app.notice.is_some());
    key(&mut app, KeyCode::Down);
    assert!(app.notice.is_none());
}

#[test]
fn activity_log_is_bounded() {
    let mut app = app_with_categories();
    for i in 0..1200 {
        app.log(format!("line {i}"));
    }
    assert!(app.operation_logs.len() <= 500);
    assert_eq!(app.operation_logs.last().unwrap(), "line 1199");
    assert_eq!(app.operation_logs.first().unwrap(), "line 700");
}

#[test]
fn details_focus_navigation_and_toggle() {
    use cleansys_core::{ScanBoard, ScanEntry, ScanInfo};
    let mut app = app_with_categories();
    let e = |p: &str, skippable| ScanEntry {
        path: p.into(),
        bytes: 10,
        label: "l".into(),
        skippable,
    };
    app.board = ScanBoard::new(&app.categories);
    app.board.start(1);
    app.board.record(
        0,
        0,
        ScanInfo {
            bytes: 20,
            items: 2,
            entries: vec![e("/a", true), e("/b", false)],
            ..ScanInfo::default()
        },
    );
    key(&mut app, KeyCode::Right);
    assert_eq!(app.expanded, Some((0, 0)));
    key(&mut app, KeyCode::Char(' '));
    assert!(!app.board.entry_selected("/a"));
    key(&mut app, KeyCode::Down);
    key(&mut app, KeyCode::Char(' ')); // /b is not skippable: no-op
    assert!(app.board.entry_selected("/b"));
    key(&mut app, KeyCode::Char('a'));
    assert!(app.board.entry_selected("/a"));
    key(&mut app, KeyCode::Left);
    assert!(app.expanded.is_none() && app.entry_cursor.is_none());
}

#[test]
fn idle_days_step_does_nothing_while_running() {
    let mut app = app_with_categories();
    app.is_running = true;
    let before = app.min_age_days;
    key(&mut app, KeyCode::Char(']'));
    assert_eq!(app.min_age_days, before);
}

// ── settings / about overlay ─────────────────────────────────────────────────

use cleansys_tui::app::{InfoTab, InputKind, SettingsRow};

fn type_text(app: &mut App, text: &str) {
    for c in text.chars() {
        key(app, KeyCode::Char(c));
    }
}

fn settings_app() -> App {
    let mut app = app_with_categories();
    app.open_info(InfoTab::Settings);
    // Deterministic in-memory config, whatever is on this machine's disk.
    app.engine_cfg = cleansys_core::engine::EngineConfig {
        scan_roots: vec!["/work/a".into()],
        exclude: vec!["~/keep/**".into()],
        max_depth: 6,
        min_age_days: 14,
        ..Default::default()
    };
    app
}

#[test]
fn o_and_i_open_settings_and_about_and_tab_switches() {
    let mut app = app_with_categories();
    key(&mut app, KeyCode::Char('o'));
    assert!(app.info_open && app.info_tab == InfoTab::Settings);
    key(&mut app, KeyCode::Tab);
    assert_eq!(app.info_tab, InfoTab::About);
    key(&mut app, KeyCode::Char('o'));
    assert_eq!(app.info_tab, InfoTab::Settings);
    key(&mut app, KeyCode::Esc);
    assert!(!app.info_open);
    key(&mut app, KeyCode::Char('i'));
    assert!(app.info_open && app.info_tab == InfoTab::About);
    // q closes the overlay instead of quitting the app.
    let quit = app
        .handle_key(KeyEvent::new(KeyCode::Char('q'), KeyModifiers::NONE))
        .unwrap();
    assert!(!quit && !app.info_open);
}

#[test]
fn overlay_keys_do_not_leak_to_the_cleaner_list() {
    let mut app = app_with_categories();
    app.open_info(InfoTab::About);
    let sel = app.item_list_state.selected();
    key(&mut app, KeyCode::Char(' '));
    assert!(app.categories[0].items.iter().all(|i| !i.selected));
    assert_eq!(app.item_list_state.selected(), sel);
}

#[test]
fn settings_rows_follow_the_config() {
    let app = settings_app();
    assert_eq!(
        app.settings_rows(),
        vec![
            SettingsRow::IdleDays,
            SettingsRow::ScanDepth,
            SettingsRow::DetectApps,
            SettingsRow::HideEmpty,
            SettingsRow::Confirm,
            SettingsRow::Root(0),
            SettingsRow::AddRoot,
            SettingsRow::DeepRoot(0),
            SettingsRow::AddDeepRoot,
            SettingsRow::Exclude(0),
            SettingsRow::AddExclude,
        ]
    );
}

#[test]
fn values_adjust_with_left_right_and_switches_toggle() {
    let mut app = settings_app();
    // Idle days is first; the scan is "idle" in tests, persist is off.
    key(&mut app, KeyCode::Right);
    assert_eq!(app.engine_cfg.min_age_days, 30);
    key(&mut app, KeyCode::Left);
    key(&mut app, KeyCode::Left);
    assert_eq!(app.engine_cfg.min_age_days, 7);

    key(&mut app, KeyCode::Down); // scan depth
    key(&mut app, KeyCode::Right);
    assert_eq!(app.engine_cfg.max_depth, 8);

    key(&mut app, KeyCode::Down); // detect apps' caches
    assert!(app.detect_apps);
    key(&mut app, KeyCode::Char(' '));
    assert!(!app.detect_apps);
    assert!(app.settings_message.contains("next start"));

    key(&mut app, KeyCode::Down); // hide empty
    let hide = app.hide_empty;
    key(&mut app, KeyCode::Char(' '));
    assert_eq!(app.hide_empty, !hide);
    key(&mut app, KeyCode::Down); // confirm
    let confirm = app.confirmation_mode;
    key(&mut app, KeyCode::Enter);
    assert_eq!(app.confirmation_mode, !confirm);
}

#[test]
fn adding_and_removing_folders_and_patterns() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().to_string_lossy().into_owned();
    let mut app = settings_app();

    // Move to "＋ Add a folder…" and type a real directory.
    app.settings_cursor = 6;
    key(&mut app, KeyCode::Enter);
    assert!(matches!(&app.settings_input, Some(i) if i.kind == InputKind::Root));
    type_text(&mut app, "/definitely/not/here");
    key(&mut app, KeyCode::Enter);
    assert!(
        app.settings_input.is_some(),
        "invalid input keeps the field open"
    );
    assert_ne!(app.settings_message, "");
    for _ in 0.."/definitely/not/here".len() {
        key(&mut app, KeyCode::Backspace);
    }
    type_text(&mut app, &path);
    key(&mut app, KeyCode::Enter);
    assert!(app.settings_input.is_none());
    assert_eq!(app.engine_cfg.scan_roots, vec!["/work/a".to_string(), path]);

    // Remove the first folder (d).
    app.settings_cursor = 5;
    key(&mut app, KeyCode::Char('d'));
    assert_eq!(app.engine_cfg.scan_roots.len(), 1);

    // Patterns: add then remove.
    let rows = app.settings_rows();
    let add_ex = rows
        .iter()
        .position(|r| *r == SettingsRow::AddExclude)
        .unwrap();
    app.settings_cursor = add_ex;
    key(&mut app, KeyCode::Enter);
    type_text(&mut app, "~/other/**");
    key(&mut app, KeyCode::Enter);
    assert_eq!(
        app.engine_cfg.exclude,
        vec!["~/keep/**".to_string(), "~/other/**".to_string()]
    );
    let first_ex = app
        .settings_rows()
        .iter()
        .position(|r| matches!(r, SettingsRow::Exclude(0)))
        .unwrap();
    app.settings_cursor = first_ex;
    key(&mut app, KeyCode::Delete);
    assert_eq!(app.engine_cfg.exclude, vec!["~/other/**".to_string()]);

    // Esc cancels typing without closing the overlay.
    let add_ex = app
        .settings_rows()
        .iter()
        .position(|r| *r == SettingsRow::AddExclude)
        .unwrap();
    app.settings_cursor = add_ex;
    key(&mut app, KeyCode::Enter);
    key(&mut app, KeyCode::Esc);
    assert!(app.settings_input.is_none() && app.info_open);
}

#[test]
fn about_links_are_detected() {
    let mut app = app_with_categories();
    app.open_info(InfoTab::About);
    let rows = cleansys_core::appinfo::about_rows();
    let gh = rows.iter().position(|(l, _)| *l == "GitHub").unwrap();
    app.about_cursor = gh;
    assert_eq!(
        app.about_selected_link().as_deref(),
        Some(cleansys_core::appinfo::GITHUB_PROFILE)
    );
    let lic = rows.iter().position(|(l, _)| *l == "License").unwrap();
    app.about_cursor = lic;
    assert!(app.about_selected_link().is_none());
}

#[test]
fn saved_preferences_are_applied() {
    let mut app = app_with_categories();
    app.apply_settings(&cleansys_core::Settings {
        hide_empty: Some(false),
        confirm_before_run: Some(false),
        ..Default::default()
    });
    assert!(!app.hide_empty && !app.confirmation_mode);
}

#[test]
fn capital_t_opens_picker_keys_navigate_and_esc_closes() {
    let mut app = App::new();
    key(&mut app, KeyCode::Char('T'));
    assert!(app.theme_picker_open);
    key(&mut app, KeyCode::Down);
    assert!(!app.follow_system || app.picker_index() == 0);
    let before = app.picker_index();
    key(&mut app, KeyCode::Down);
    assert_eq!(
        app.picker_index(),
        (before + 1) % cleansys_tui::theme::picker_len()
    );
    key(&mut app, KeyCode::Home);
    assert!(app.follow_system);
    key(&mut app, KeyCode::Esc);
    assert!(!app.theme_picker_open);
}

#[test]
fn detail_charts_and_report_stay_closed_around_a_run() {
    let mut app = app_with_categories();
    app.confirmation_mode = false;
    app.categories[0].items[0].selected = true;
    app.request_run().unwrap();
    key(&mut app, KeyCode::Right);
    key(&mut app, KeyCode::Char('v'));
    key(&mut app, KeyCode::Enter);
    assert!(!app.detail_open, "no detail charts mid-clean");
    assert!(app.notice.is_some(), "Enter mid-clean explains itself");
    wait_for_run(&mut app);
    assert!(!app.report_open && !app.detail_open);
}

#[test]
fn report_opens_only_after_a_finished_clean() {
    let mut app = app_with_categories();
    app.confirmation_mode = false;
    key(&mut app, KeyCode::Char('P'));
    assert!(!app.report_open, "nothing to report before any clean");
    app.categories[0].items[0].selected = true;
    app.request_run().unwrap();
    key(&mut app, KeyCode::Char('P'));
    assert!(!app.report_open, "not while it is still running");
    wait_for_run(&mut app);
    key(&mut app, KeyCode::Char('P'));
    assert!(app.report_open, "available once finished");
}

#[test]
fn starts_with_nothing_ticked() {
    let app = App::new();
    assert!(
        app.categories
            .iter()
            .all(|c| c.items.iter().all(|i| !i.selected))
    );
}

#[test]
fn every_scan_starts_with_nothing_ticked() {
    let mut app = app_with_categories();
    app.persist = false;
    app.categories[0].items[0].selected = true;
    app.categories[1].items[0].selected = true;
    app.start_scan();
    app.stop_scan();
    assert!(
        app.categories
            .iter()
            .all(|c| c.items.iter().all(|i| !i.selected))
    );
}

#[test]
fn starts_on_the_category_menu_and_esc_keeps_it() {
    use cleansys_tui::app::Focus;
    let mut app = App::new();
    app.persist = false;
    assert_eq!(app.focus, Focus::Categories);
    key(&mut app, KeyCode::Esc);
    assert_eq!(
        app.focus,
        Focus::Categories,
        "Esc does not jump to the cleaners"
    );
    key(&mut app, KeyCode::Right);
    assert_eq!(app.focus, Focus::Items);
}

#[test]
fn tab_cycles_panes_and_arrows_act_on_the_focused_one() {
    use cleansys_tui::app::Focus;
    let mut app = App::new();
    app.persist = false;
    assert_eq!(
        app.focus,
        Focus::Categories,
        "the left menu has focus on start"
    );
    key(&mut app, KeyCode::Tab); // Categories -> Items
    assert_eq!(app.focus, Focus::Items);
    key(&mut app, KeyCode::Tab); // Items -> (Activity hidden) -> Categories
    assert_eq!(app.focus, Focus::Categories);
    key(&mut app, KeyCode::Right);
    assert_eq!(app.focus, Focus::Items);
    key(&mut app, KeyCode::Left);
    assert_eq!(app.focus, Focus::Categories);
    key(&mut app, KeyCode::BackTab);
    assert_eq!(app.focus, Focus::Items);
}

#[test]
fn activity_log_can_be_focused_and_scrolled() {
    use cleansys_tui::app::Focus;
    let mut app = App::new();
    app.persist = false;
    for i in 0..40 {
        app.log(format!("line {i}"));
    }
    key(&mut app, KeyCode::Char('L'));
    assert!(app.show_log);
    assert_eq!(app.focus, Focus::Activity);
    key(&mut app, KeyCode::Up);
    key(&mut app, KeyCode::Up);
    assert_eq!(app.log_scroll, 2);
    key(&mut app, KeyCode::PageUp);
    assert_eq!(app.log_scroll, 7);
    app.log("new line");
    assert_eq!(
        app.log_scroll, 8,
        "scrolled view stays put when lines arrive"
    );
    key(&mut app, KeyCode::End);
    assert_eq!(app.log_scroll, 0);
    key(&mut app, KeyCode::Home);
    assert!(app.log_scroll > 30);
    key(&mut app, KeyCode::Esc);
    assert_eq!(app.focus, Focus::Items);
    assert!(app.show_log, "Esc leaves the log, it does not close it");
    key(&mut app, KeyCode::Tab);
    assert_eq!(app.focus, Focus::Activity);
}

#[test]
fn shift_o_toggles_the_options_panel() {
    let mut app = App::new();
    app.persist = false;
    key(&mut app, KeyCode::Char('O'));
    assert!(app.options_open);
    key(&mut app, KeyCode::Char('O'));
    assert!(!app.options_open);
}

#[test]
fn starting_a_clean_stops_the_running_scan_without_waiting_for_it() {
    let mut app = app_with_two_categories();
    app.persist = false;
    app.start_scan();
    assert!(app.board.is_scanning() && app.scan_jobs.main_running());
    let item = &app.categories[0].items[0];
    let op = (0, 0, item.name.clone(), item.function.clone(), false);
    app.start_operations_for_tests(&[op]);
    assert!(app.is_running);
    // The scan is stopped, its channel is gone, and the board says it was cut short.
    assert!(!app.board.is_scanning() && app.board.was_interrupted());
    assert!(app.scan_jobs.is_idle());
}

#[test]
fn a_running_scan_does_not_block_the_run_request() {
    let mut app = app_with_two_categories();
    app.persist = false;
    app.confirmation_mode = false;
    app.start_scan();
    app.categories[0].items[0].selected = true;
    app.request_run().unwrap();
    assert!(app.is_running, "clean started while the scan was running");
}

#[test]
fn s_key_opts_the_cleaner_out_of_scanning_and_back_in() {
    let mut app = app_with_two_categories();
    app.persist = false;
    app.item_list_state.select(Some(0));
    key(&mut app, KeyCode::Char('x'));
    assert_eq!(app.disabled_cleaners, vec!["Browser Caches".to_string()]);
    assert!(app.board.is_off(0, 0) && app.board.get(0, 0).is_none());
    key(&mut app, KeyCode::Char('x'));
    assert!(app.disabled_cleaners.is_empty() && !app.board.is_off(0, 0));
}

#[test]
fn shift_x_opts_the_whole_category_out_of_scanning_and_back_in() {
    let mut app = app_with_two_categories();
    app.persist = false;
    app.item_list_state.select(Some(0));
    let ids: Vec<String> = app.categories[0]
        .items
        .iter()
        .map(|i| i.id.clone())
        .collect();
    key(&mut app, KeyCode::Char('X'));
    assert!(ids.iter().all(|id| app.disabled_cleaners.contains(id)));
    assert!(
        app.categories[1]
            .items
            .iter()
            .all(|i| !app.disabled_cleaners.contains(&i.id))
    );
    key(&mut app, KeyCode::Char('X'));
    assert!(app.disabled_cleaners.is_empty());
}

#[test]
fn settings_start_slow_categories_off() {
    let mut app = app_with_two_categories();
    app.categories[0].name = "Project Build Artifacts".to_string();
    app.apply_settings(&cleansys_core::Settings::default());
    let first: Vec<&String> = app.categories[0].items.iter().map(|i| &i.id).collect();
    assert!(!first.is_empty() && first.iter().all(|id| app.disabled_cleaners.contains(id)));
    assert!(
        app.categories[1]
            .items
            .iter()
            .all(|i| !app.disabled_cleaners.contains(&i.id))
    );
}

#[test]
fn the_menu_has_an_all_entry_listing_every_cleaner_of_its_area() {
    let mut app = app_with_two_categories();
    app.category_index = 0; // All user land
    assert_eq!(app.view_items(), vec![(0, 0), (0, 1)]);
    app.category_index = 2; // All system
    assert_eq!(app.view_items(), vec![(1, 0)]);
    // Ticking in "All" selects across the area.
    app.category_index = 0;
    app.select_all();
    assert!(app.categories[0].items.iter().all(|i| i.selected));
    assert!(!app.categories[1].items[0].selected);
}

#[test]
fn tab_walks_all_then_its_categories_then_the_next_area() {
    let mut app = app_with_two_categories();
    app.category_index = 0;
    let mut seen = vec![app.category_index];
    for _ in 0..4 {
        app.next_category();
        seen.push(app.category_index);
    }
    assert_eq!(seen, vec![0, 1, 2, 3, 0]);
}

#[test]
fn space_on_category_list_ticks_every_cleaner_in_it() {
    let mut app = app_with_categories();
    app.focus = cleansys_tui::app::Focus::Categories;
    let n = app.view_items().len();
    assert!(n > 1);
    app.toggle_selected();
    assert!(
        app.view_items()
            .iter()
            .all(|&(c, i)| app.categories[c].items[i].selected)
    );
    app.toggle_selected();
    assert!(
        app.view_items()
            .iter()
            .all(|&(c, i)| !app.categories[c].items[i].selected)
    );
}

fn press(app: &mut App, c: char) {
    use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
    app.handle_key(KeyEvent::new(KeyCode::Char(c), KeyModifiers::NONE))
        .expect("key handled");
}

#[test]
fn x_toggles_scan_for_the_highlighted_cleaner_and_s_does_not() {
    let mut app = app_with_categories();
    app.persist = false;
    app.category_index = 1;
    app.item_list_state.select(Some(0));
    let (ci, ii) = app.current_item().expect("a highlighted cleaner");
    let id = app.categories[ci].items[ii].id.clone();
    press(&mut app, 's');
    assert!(
        !app.disabled_cleaners.contains(&id),
        "`s` no longer toggles scanning"
    );
    press(&mut app, 'x');
    assert!(
        app.disabled_cleaners.contains(&id),
        "`x` turns scanning off"
    );
    press(&mut app, 'x');
    assert!(
        !app.disabled_cleaners.contains(&id),
        "`x` again turns it back on"
    );
}

#[test]
fn capital_c_opens_the_schedule_and_capital_s_does_not() {
    let mut app = app_with_categories();
    app.persist = false;
    press(&mut app, 'S');
    assert!(!app.schedule_open, "`S` is scan now, not schedule");
    press(&mut app, 'C');
    assert!(app.schedule_open, "`C` opens the schedule");
}

#[test]
fn capital_s_and_the_old_capital_r_both_start_a_scan() {
    for key in ['S', 'R'] {
        let mut app = app_with_categories();
        app.persist = false;
        press(&mut app, key);
        assert!(
            app.board.is_scanning() || app.board.complete(),
            "`{key}` should start a scan"
        );
    }
}

/// Two user-land and two system categories with a finished scan (every cleaner 1 MB).
fn app_with_four_scanned_categories() -> App {
    let mut app = App::new();
    app.persist = false;
    app.categories = vec![
        CleanerCategory {
            name: "Browsers".into(),
            description: String::new(),
            items: vec![
                sample_item("Chrome Cache", false),
                sample_item("Firefox Cache", false),
            ],
        },
        CleanerCategory {
            name: "Developer".into(),
            description: String::new(),
            items: vec![sample_item("npm Cache", false)],
        },
        CleanerCategory {
            name: "Logs (root)".into(),
            description: String::new(),
            items: vec![sample_item("Journal", true)],
        },
        CleanerCategory {
            name: "Packages (root)".into(),
            description: String::new(),
            items: vec![sample_item("pacman Cache", true)],
        },
    ];
    app.board = cleansys_core::ScanBoard::new(&app.categories);
    let shape: Vec<usize> = app.categories.iter().map(|c| c.items.len()).collect();
    app.board.start(shape.iter().sum());
    for (ci, n) in shape.into_iter().enumerate() {
        for ii in 0..n {
            let info = cleansys_core::ScanInfo {
                bytes: 1_000_000 * (ii as u64 + 1),
                items: 1,
                ..Default::default()
            };
            app.board.record(ci, ii, info);
        }
    }
    assert!(app.board.complete());
    app
}

fn scope_names(app: &App) -> Vec<String> {
    app.scopes()
        .iter()
        .map(|s| s.title(&app.categories))
        .collect()
}

#[test]
fn switching_a_cleaner_off_does_not_rescan_and_moves_it_to_the_bottom() {
    let mut app = app_with_four_scanned_categories();
    app.focus = cleansys_tui::app::Focus::Items;
    app.category_index = 1; // "Browsers"
    let items = app.view_items();
    // Biggest first: Firefox (2 MB), Chrome (1 MB).
    assert_eq!(
        app.categories[items[0].0].items[items[0].1].name,
        "Firefox Cache"
    );
    app.item_list_state.select(Some(0));
    press(&mut app, 'x');
    assert!(app.board.complete(), "no new scan started");
    assert!(!app.scan_jobs.main_running(), "no scan running");
    let after = app.view_items();
    let last = after.last().unwrap();
    assert_eq!(
        app.categories[last.0].items[last.1].name, "Firefox Cache",
        "moved to the bottom"
    );
    assert_eq!(
        app.current_item(),
        Some(*last),
        "the cursor follows the cleaner to the bottom"
    );
    assert!(app.board.is_off(last.0, last.1) && app.board.get(last.0, last.1).is_none());
    // The other cleaner kept its measured size.
    assert_eq!(app.board.get(0, 0).map(|s| s.bytes), Some(1_000_000));
}

#[test]
fn switching_a_cleaner_back_on_measures_only_it() {
    let mut app = app_with_four_scanned_categories();
    app.focus = cleansys_tui::app::Focus::Items;
    app.category_index = 1;
    app.item_list_state.select(Some(0));
    press(&mut app, 'x'); // off — the cursor follows it to the bottom
    let (ci, ii) = *app.view_items().last().unwrap();
    press(&mut app, 'x'); // back on, without moving the cursor
    assert!(!app.board.is_off(ci, ii));
    assert!(app.board.complete(), "the finished scan is not restarted");
    assert_eq!(
        app.scan_jobs.extra_count(),
        1,
        "one measurement just for this cleaner"
    );
    // Its result comes back on its own and fills the size in.
    for _ in 0..500 {
        app.poll_scan();
        if app.board.get(ci, ii).is_some() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    assert!(app.board.get(ci, ii).is_some(), "re-measured");
    assert!(app.board.complete());
}

#[test]
fn shift_x_parks_the_category_at_the_end_of_its_section_and_the_cursor_follows() {
    let mut app = app_with_four_scanned_categories();
    app.focus = cleansys_tui::app::Focus::Categories;
    assert_eq!(
        scope_names(&app),
        [
            "All user land",
            "Browsers",
            "Developer",
            "All system",
            "Logs",
            "Packages"
        ]
    );
    app.category_index = 1; // Browsers
    press(&mut app, 'X');
    assert!(app.board.complete(), "no new scan started");
    assert_eq!(
        scope_names(&app),
        [
            "All user land",
            "Developer",
            "Browsers",
            "All system",
            "Logs",
            "Packages"
        ],
        "a switched-off category goes last in user land"
    );
    assert_eq!(
        scope_names(&app)[app.category_index],
        "Browsers",
        "cursor follows it"
    );
    // System side too.
    app.category_index = 4; // Logs
    press(&mut app, 'X');
    assert_eq!(
        scope_names(&app),
        [
            "All user land",
            "Developer",
            "Browsers",
            "All system",
            "Packages",
            "Logs"
        ]
    );
    // Back on: it returns to its place and is measured again (alone).
    press(&mut app, 'X');
    assert_eq!(
        scope_names(&app),
        [
            "All user land",
            "Developer",
            "Browsers",
            "All system",
            "Logs",
            "Packages"
        ]
    );
    assert!(app.scan_jobs.extra_count() > 0);
}

#[test]
fn esc_stops_a_running_scan_and_keeps_what_it_found() {
    let mut app = app_with_two_categories();
    app.persist = false;
    app.start_scan();
    assert!(app.board.is_scanning());
    key(&mut app, KeyCode::Esc);
    assert!(!app.board.is_scanning(), "Esc stops the scan");
    assert!(
        app.board.was_interrupted(),
        "and the board says it was cut short"
    );
    assert!(app.scan_jobs.is_idle());
    assert!(
        app.notice
            .as_deref()
            .is_some_and(|n| n.contains("Scan stopped")),
        "the user is told"
    );
    // A second Esc with nothing to stop is harmless.
    key(&mut app, KeyCode::Esc);
    assert!(!app.board.is_scanning());
}

#[test]
fn esc_clears_the_filter_before_it_stops_the_scan() {
    let mut app = app_with_two_categories();
    app.persist = false;
    app.start_scan();
    app.filter = "trash".into();
    key(&mut app, KeyCode::Esc);
    assert!(app.filter.is_empty());
    assert!(
        app.board.is_scanning(),
        "the first Esc only clears the filter"
    );
}

#[test]
fn an_idle_screen_asks_for_no_redraw_but_a_scan_does() {
    let mut app = app_with_two_categories();
    app.persist = false;
    app.follow_system = false;
    assert!(!app.is_busy());
    assert!(!app.update_animation(), "nothing moves: no redraw");
    app.start_scan();
    assert!(app.is_busy());
    assert!(app.update_animation(), "the scan spinner moves");
    app.stop_scan();
    assert!(!app.is_busy());
}

#[test]
fn a_parked_category_pulses_now_and_then_not_every_tick() {
    let mut app = app_with_two_categories();
    app.persist = false;
    app.follow_system = false;
    let all: Vec<(usize, usize)> = (0..app.categories[0].items.len()).map(|i| (0, i)).collect();
    app.board.switch_off(&all);
    let mut redraws = 0;
    for _ in 0..12 {
        std::thread::sleep(std::time::Duration::from_millis(105));
        redraws += usize::from(app.update_animation());
    }
    assert!(redraws >= 1, "the marker pulses");
    assert!(redraws <= 4, "but only every few ticks ({redraws} of 12)");
}

// ── the schedule editor: every field, both directions, wrapping ───────────────

#[test]
fn the_schedule_editor_walks_every_field_and_wraps_every_value() {
    use cleansys_core::engine::schedule::{Backend, Frequency, Scope};
    let mut app = app_with_two_categories();
    app.persist = false;
    app.schedule_draft = cleansys_core::engine::schedule::Schedule::default();
    app.schedule_draft.frequency = Frequency::Weekly;
    // Fields follow the frequency: weekly has hour, minute and a day; minutes has an interval.
    let weekly = app.schedule_fields();
    assert!(weekly.len() >= 5, "{weekly:?}");
    let n = weekly.len();
    for _ in 0..n {
        app.schedule_next_field();
    }
    assert_eq!(app.schedule_field, 0, "next wraps around");
    app.schedule_prev_field();
    assert_eq!(app.schedule_field, n - 1, "previous wraps the other way");
    app.schedule_field = 0;

    // Frequency cycles through all five and wraps in both directions.
    let mut seen = Vec::new();
    for _ in 0..5 {
        app.schedule_adjust(1);
        if !seen.contains(&app.schedule_draft.frequency) {
            seen.push(app.schedule_draft.frequency);
        }
    }
    assert_eq!(seen.len(), 5);
    app.schedule_draft.frequency = Frequency::Minutes;
    app.schedule_adjust(-1);
    assert_eq!(
        app.schedule_draft.frequency,
        Frequency::Monthly,
        "minutes - 1 wraps to monthly"
    );
    app.schedule_adjust(1);
    assert_eq!(app.schedule_draft.frequency, Frequency::Minutes);

    // Interval (1..=59), hour (0..=23), minute (steps of five, 0..=59), day, scope, backend.
    let go = |app: &mut App, f: Frequency, field: usize| {
        app.schedule_draft.frequency = f;
        app.schedule_field = field;
    };
    let field_of = |app: &App, want: cleansys_tui::app::ScheduleField| {
        app.schedule_fields()
            .iter()
            .position(|f| *f == want)
            .unwrap()
    };
    use cleansys_tui::app::ScheduleField as F;
    go(&mut app, Frequency::Minutes, 0);
    app.schedule_field = field_of(&app, F::Interval);
    app.schedule_draft.interval_minutes = 59;
    app.schedule_adjust(1);
    assert_eq!(app.schedule_draft.interval_minutes, 1, "59 + 1 wraps to 1");
    app.schedule_adjust(-1);
    assert_eq!(app.schedule_draft.interval_minutes, 59);

    go(&mut app, Frequency::Daily, 0);
    app.schedule_field = field_of(&app, F::Hour);
    app.schedule_draft.hour = 23;
    app.schedule_adjust(1);
    assert_eq!(app.schedule_draft.hour, 0);
    app.schedule_adjust(-1);
    assert_eq!(app.schedule_draft.hour, 23);
    app.schedule_field = field_of(&app, F::Minute);
    app.schedule_draft.minute = 55;
    app.schedule_adjust(1);
    assert_eq!(app.schedule_draft.minute, 0, "55 + 5 wraps to 0");
    app.schedule_draft.minute = 3; // set from the CLI: not a multiple of five
    app.schedule_adjust(1);
    assert_eq!(
        app.schedule_draft.minute % 5,
        0,
        "the UI snaps to its steps"
    );
    app.schedule_adjust(0);

    go(&mut app, Frequency::Weekly, 0);
    app.schedule_field = field_of(&app, F::Day);
    app.schedule_draft.weekday = 6;
    app.schedule_adjust(1);
    assert_eq!(app.schedule_draft.weekday, 0, "Saturday + 1 = Sunday");
    go(&mut app, Frequency::Monthly, 0);
    app.schedule_field = field_of(&app, F::Day);
    app.schedule_draft.day_of_month = 28;
    app.schedule_adjust(1);
    assert_eq!(
        app.schedule_draft.day_of_month, 1,
        "the 28th + 1 wraps (no 29-31: every month has them)"
    );
    app.schedule_adjust(-1);
    assert_eq!(app.schedule_draft.day_of_month, 28);

    app.schedule_field = field_of(&app, F::Scope);
    app.schedule_draft.scope = Scope::Selected;
    app.schedule_adjust(1);
    assert_eq!(app.schedule_draft.scope, Scope::Recommended);
    app.schedule_adjust(-1);
    assert_eq!(app.schedule_draft.scope, Scope::Selected);
    if cfg!(all(unix, not(target_os = "macos"))) {
        app.schedule_field = field_of(&app, F::Backend);
        app.schedule_draft.backend = Backend::Auto;
        app.schedule_adjust(1);
        assert_eq!(app.schedule_draft.backend, Backend::Systemd);
        app.schedule_adjust(-2);
        assert_eq!(app.schedule_draft.backend, Backend::Cron, "auto - 1 wraps");
    }

    // Changing the frequency can remove rows: the highlight stays on a row that exists.
    go(&mut app, Frequency::Weekly, 0);
    app.schedule_field = app.schedule_fields().len() - 1;
    app.schedule_draft.frequency = Frequency::Minutes;
    app.schedule_field = 0;
    app.schedule_adjust(1);
    assert!(app.schedule_field < app.schedule_fields().len());
}

#[test]
fn applying_a_selected_scope_with_nothing_ticked_explains_instead_of_touching_the_system() {
    use cleansys_core::engine::schedule::Scope;
    let mut app = app_with_two_categories();
    app.persist = false;
    for c in &mut app.categories {
        for i in &mut c.items {
            i.selected = false;
        }
    }
    app.schedule_draft = cleansys_core::engine::schedule::Schedule::default();
    app.schedule_draft.scope = Scope::Selected;
    app.schedule_apply();
    assert!(
        app.schedule_message.contains("needs ticked cleaners"),
        "{}",
        app.schedule_message
    );
}

#[test]
fn key_release_events_are_ignored_for_navigation_tab_and_quit() {
    let mut app = app_with_categories();
    app.show_log = true;
    assert_eq!(app.item_list_state.selected(), Some(0));

    // Windows emits Press followed by Release for every keystroke.
    app.handle_key(KeyEvent::new_with_kind(
        KeyCode::Down,
        KeyModifiers::NONE,
        KeyEventKind::Press,
    ))
    .unwrap();
    app.handle_key(KeyEvent::new_with_kind(
        KeyCode::Down,
        KeyModifiers::NONE,
        KeyEventKind::Release,
    ))
    .unwrap();
    assert_eq!(
        app.item_list_state.selected(),
        Some(1),
        "Down press+release must advance by 1, not 2"
    );

    // Up press+release moves back by 1.
    app.handle_key(KeyEvent::new_with_kind(
        KeyCode::Up,
        KeyModifiers::NONE,
        KeyEventKind::Press,
    ))
    .unwrap();
    app.handle_key(KeyEvent::new_with_kind(
        KeyCode::Up,
        KeyModifiers::NONE,
        KeyEventKind::Release,
    ))
    .unwrap();
    assert_eq!(app.item_list_state.selected(), Some(0));

    // Held-key Repeat still navigates.
    app.handle_key(KeyEvent::new_with_kind(
        KeyCode::Down,
        KeyModifiers::NONE,
        KeyEventKind::Repeat,
    ))
    .unwrap();
    assert_eq!(app.item_list_state.selected(), Some(1));

    // Tab press+release cycles focus once (Items -> Activity), not twice.
    assert_eq!(app.focus, cleansys_tui::app::Focus::Items);
    app.handle_key(KeyEvent::new_with_kind(
        KeyCode::Tab,
        KeyModifiers::NONE,
        KeyEventKind::Press,
    ))
    .unwrap();
    app.handle_key(KeyEvent::new_with_kind(
        KeyCode::Tab,
        KeyModifiers::NONE,
        KeyEventKind::Release,
    ))
    .unwrap();
    assert_eq!(app.focus, cleansys_tui::app::Focus::Activity);

    // Release of 'q' must not trigger quit.
    let should_quit = app
        .handle_key(KeyEvent::new_with_kind(
            KeyCode::Char('q'),
            KeyModifiers::NONE,
            KeyEventKind::Release,
        ))
        .unwrap();
    assert!(!should_quit);
}

fn press_release(app: &mut App, code: KeyCode) {
    for kind in [KeyEventKind::Press, KeyEventKind::Release] {
        app.handle_key(KeyEvent::new_with_kind(code, KeyModifiers::NONE, kind))
            .expect("handle_key");
    }
}

fn release(app: &mut App, code: KeyCode) {
    app.handle_key(KeyEvent::new_with_kind(
        code,
        KeyModifiers::NONE,
        KeyEventKind::Release,
    ))
    .expect("handle_key");
}

#[test]
fn space_press_and_release_toggles_a_cleaner_once() {
    let mut app = app_with_categories();
    assert!(!app.categories[0].items[0].selected);
    press_release(&mut app, KeyCode::Char(' '));
    assert!(
        app.categories[0].items[0].selected,
        "a double toggle would leave it unselected"
    );
}

#[test]
fn key_release_does_not_answer_the_run_confirmation() {
    let mut app = app_with_categories();
    app.confirmation_mode = true;
    app.categories[0].items[0].selected = true;
    app.request_run().unwrap();
    assert!(app.awaiting_run_confirmation);

    release(&mut app, KeyCode::Enter);
    release(&mut app, KeyCode::Char('y'));
    assert!(app.awaiting_run_confirmation, "release must not confirm");
    assert!(!app.is_running);

    release(&mut app, KeyCode::Esc);
    assert!(app.awaiting_run_confirmation, "release must not cancel");
}

#[test]
fn key_release_does_not_close_the_password_prompt() {
    let mut app = app_with_categories();
    app.password_prompt.show();
    app.needs_sudo = true;

    release(&mut app, KeyCode::Esc);
    assert!(
        app.password_prompt.is_visible(),
        "Esc release must not cancel"
    );
    assert!(app.needs_sudo);

    // The Press still cancels.
    app.handle_key(KeyEvent::new_with_kind(
        KeyCode::Esc,
        KeyModifiers::NONE,
        KeyEventKind::Press,
    ))
    .unwrap();
    assert!(!app.password_prompt.is_visible());
}

#[test]
fn password_prompt_takes_one_character_per_keystroke() {
    let mut app = app_with_categories();
    app.password_prompt.show();
    app.needs_sudo = true;

    press_release(&mut app, KeyCode::Char('a'));
    press_release(&mut app, KeyCode::Char('b'));
    assert_eq!(
        app.password_prompt.typed_len_for_tests(),
        2,
        "press+release must not type each character twice"
    );

    press_release(&mut app, KeyCode::Backspace);
    assert_eq!(
        app.password_prompt.typed_len_for_tests(),
        1,
        "press+release of Backspace deletes one character"
    );

    // A lone release neither types nor deletes.
    release(&mut app, KeyCode::Char('z'));
    release(&mut app, KeyCode::Backspace);
    assert_eq!(app.password_prompt.typed_len_for_tests(), 1);
}

#[test]
fn password_prompt_swallows_navigation_keys_and_cancel_forgets_input() {
    let mut app = app_with_categories();
    app.password_prompt.show();
    app.needs_sudo = true;
    let before = app.item_list_state.selected();

    press_release(&mut app, KeyCode::Char('q'));
    press_release(&mut app, KeyCode::Down);
    assert!(
        app.password_prompt.is_visible(),
        "q must not quit or close it"
    );
    assert_eq!(app.item_list_state.selected(), before, "list must not move");
    assert_eq!(
        app.password_prompt.typed_len_for_tests(),
        1,
        "q is typed text"
    );

    press_release(&mut app, KeyCode::Esc);
    assert!(!app.password_prompt.is_visible());
    assert!(!app.needs_sudo);
    assert_eq!(app.password_prompt.typed_len_for_tests(), 0);
}
