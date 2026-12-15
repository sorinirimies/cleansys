//! Smoke tests for `cleansys_tui::render::ui` — verifies every overlay/state
//! combination renders without panicking, using ratatui's `TestBackend`
//! (renders into an in-memory buffer, no real terminal needed).
//!
//! Mirrors the equivalent `view_does_not_panic_for_*` suite in
//! `cleansys-gui/src/view.rs`; `render.rs` previously had zero test coverage
//! at all despite being the TUI's entire rendering layer (1600+ lines).

use anyhow::Result;
use cleansys_core::{CleanerCategory, CleanerItem, CleaningResult, RunOptions};
use cleansys_tui::app::App;
use cleansys_tui::render::ui;
use ratatui::Terminal;
use ratatui::backend::TestBackend;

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
    app.categories = vec![
        CleanerCategory {
            name: "User".to_string(),
            description: "User cleaners".to_string(),
            items: vec![
                sample_item("Browser Caches", false),
                sample_item("Trash", false),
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
    app.category_index = 0;
    app.item_list_state.select(Some(0));
    app
}

/// Render one frame with a fixed-size in-memory backend. Panics (which
/// `#[test]` turns into a failure) are the thing we're guarding against;
/// the rendered content itself isn't asserted on.
fn render_once(app: &mut App) {
    let backend = TestBackend::new(120, 40);
    let mut terminal = Terminal::new(backend).expect("TestBackend terminal should construct");
    terminal.draw(|f| ui(f, app)).expect("draw must not error");
}

#[test]
fn renders_default_state_without_panic() {
    let mut app = app_with_categories();
    render_once(&mut app);
}

#[test]
fn renders_with_selection_and_search_active() {
    let mut app = app_with_categories();
    app.categories[0].items[0].selected = true;
    app.filter_active = true;
    app.filter = "cache".to_string();
    render_once(&mut app);
}

#[test]
fn renders_help_overlay() {
    let mut app = app_with_categories();
    app.show_help = true;
    render_once(&mut app);
}

#[test]
fn renders_password_prompt() {
    let mut app = app_with_categories();
    app.password_prompt.show();
    app.password_prompt.add_char('h');
    app.password_prompt.add_char('i');
    render_once(&mut app);
}

#[test]
fn renders_admin_notice_overlay() {
    let mut app = app_with_categories();
    app.needs_admin_notice = true;
    render_once(&mut app);
}

#[test]
fn renders_run_confirmation_overlay() {
    let mut app = app_with_categories();
    app.categories[0].items[0].selected = true;
    app.request_run().unwrap();
    assert!(app.awaiting_run_confirmation);
    render_once(&mut app);
}

#[test]
fn renders_preview_overlay_with_results() {
    let mut app = app_with_categories();
    app.categories[0].items[0].selected = true;
    app.run_preview();
    render_once(&mut app); // the "Previewing…" state draws too
    for _ in 0..1000 {
        if app.poll_preview() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    assert!(app.preview_open);
    render_once(&mut app);
}

#[test]
fn renders_at_small_terminal_size() {
    let mut app = app_with_categories();
    app.handle_resize(60, 18);
    let backend = TestBackend::new(60, 18);
    let mut terminal = Terminal::new(backend).unwrap();
    terminal.draw(|f| ui(f, &mut app)).unwrap();
}

/// Render and return the whole screen as one string.
fn screen_text(app: &mut App, width: u16, height: u16) -> String {
    // App::new() reads the real terminal size, and the layout follows it: size the
    // app to the test screen so a test renders the same everywhere.
    app.handle_resize(width, height);
    let backend = TestBackend::new(width, height);
    let mut terminal = Terminal::new(backend).expect("create terminal");
    terminal.draw(|f| ui(f, app)).expect("draw");
    let buffer = terminal.backend().buffer().clone();
    buffer
        .content()
        .chunks(width as usize)
        .map(|row| {
            row.iter()
                .map(ratatui::buffer::Cell::symbol)
                .collect::<String>()
        })
        .collect::<Vec<_>>()
        .join("\n")
}

#[test]
fn totals_show_a_spinner_instead_of_numbers_while_the_scan_is_running() {
    use cleansys_core::{ScanBoard, ScanInfo};
    let mut app = app_with_categories();
    app.categories[0].items[0].selected = true;
    let mut board = ScanBoard::new(&app.categories);
    board.start(4);
    // one of four measured: a partial total would be misleading
    board.record(
        0,
        0,
        ScanInfo {
            bytes: 5 << 30,
            ..Default::default()
        },
    );
    app.board = board;

    for (w, h) in [(160, 40), (80, 40)] {
        let text = screen_text(&mut app, w, h);
        assert!(
            text.contains("scanning 1/4"),
            "{w}x{h}: scan progress visible"
        );
        if w >= 150 {
            // the compact footer of narrow terminals only has room for key hints
            assert!(text.contains("measuring"), "{w}x{h}: footer says measuring");
        }
        assert!(!text.contains("to free"), "{w}x{h}: no partial total");
        assert!(
            !text.contains("can be freed"),
            "{w}x{h}: no partial grand total"
        );
    }

    // once finished, the numbers appear
    for (c, i) in [(0, 1), (1, 0), (1, 1)] {
        app.board.record(
            c,
            i,
            ScanInfo {
                bytes: 1 << 20,
                ..Default::default()
            },
        );
    }
    let text = screen_text(&mut app, 160, 40);
    assert!(text.contains("to free") && text.contains("can be freed"));
    assert!(!text.contains("measuring"));
}

fn seed_entries(app: &mut App) {
    use cleansys_core::{ScanBoard, ScanEntry, ScanInfo};
    let e = |p: &str, bytes| ScanEntry {
        path: p.into(),
        bytes,
        label: "Rust build: demo".into(),
        skippable: true,
    };
    app.board = ScanBoard::new(&app.categories);
    app.board.start(1);
    app.board.record(
        0,
        0,
        ScanInfo {
            bytes: 300,
            items: 2,
            top_path: Some("/p/a/target".into()),
            entries: vec![e("/p/a/target", 200), e("/p/b/target", 100)],
            ..ScanInfo::default()
        },
    );
}

#[test]
fn expanded_details_render_paths_and_follow_the_cursor() {
    let mut app = app_with_categories();
    seed_entries(&mut app);
    app.expand_current();
    assert_eq!(app.entry_cursor, Some(0));

    let backend = TestBackend::new(120, 40);
    let mut terminal = Terminal::new(backend).unwrap();
    terminal.draw(|f| ui(f, &mut app)).unwrap();
    let text: String = terminal
        .backend()
        .buffer()
        .content()
        .iter()
        .map(ratatui::buffer::Cell::symbol)
        .collect();
    assert!(text.contains("/p/a/target"), "entry path not rendered");
    assert!(text.contains("/p/b/target"));

    // Moving the cursor and unticking an entry updates the board.
    app.entry_next();
    app.entry_next();
    assert_eq!(app.entry_cursor, Some(2));
    app.entry_previous();
    assert_eq!(app.entry_cursor, Some(1));
    app.entry_next();
    app.entry_toggle();
    assert!(!app.board.entry_selected("/p/b/target"));
    assert!(app.board.entry_selected("/p/a/target"));

    // The "All" row (cursor 0) ticks everything when some are off, then clears all.
    app.entry_cursor = Some(0);
    app.entry_toggle();
    assert!(app.board.entry_selected("/p/b/target"));
    app.entry_toggle();
    assert!(!app.board.entry_selected("/p/a/target"));
    assert!(!app.board.entry_selected("/p/b/target"));
    terminal.draw(|f| ui(f, &mut app)).unwrap();

    app.collapse_details();
    assert!(app.expanded.is_none() && app.entry_cursor.is_none());
}

/// Let the background worker finish and apply its messages.
fn finish_run(app: &mut App) {
    for _ in 0..500 {
        app.poll_run();
        if !app.is_running {
            return;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    panic!("run did not finish");
}

#[test]
fn main_view_shows_progress_while_a_clean_is_running() {
    let mut app = app_with_categories();
    app.categories[0].items[0].selected = true;
    // Simulate mid-run state: the list stays on screen, a progress panel appears under it.
    app.is_running = true;
    app.run_total = 3;
    app.run_done = 1;
    app.run_current = Some("Browser Caches".to_string());
    app.categories[0].items[0].status = Some(cleansys_core::Status::Running);
    app.categories[0].items[1].status = Some(cleansys_core::Status::Pending);
    app.show_log = true;
    app.log("🔄 Running: Browser Caches");
    let text = screen_text(&mut app, 120, 40);
    assert!(
        text.contains("Cleaning 1/3"),
        "progress title missing:\n{text}"
    );
    assert!(text.contains("running Browser Caches"));
    assert!(text.contains("Activity"), "activity log missing");
    // The cleaner list is still the main view.
    assert!(text.contains("Trash"));
    assert!(text.contains("queued"));
}

#[test]
fn finished_run_shows_a_summary_under_the_list_and_esc_dismisses_it() {
    use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
    let mut app = app_with_categories();
    app.confirmation_mode = false;
    app.categories[0].items[0].selected = true;
    app.request_run().unwrap();
    assert!(app.is_running);
    finish_run(&mut app);

    let sum = app.run_summary.clone().expect("summary after a run");
    assert_eq!(sum.ok, 1);
    assert_eq!(sum.failed, 0);
    // Regression: the chart report must not open by itself (it duplicated the summary).
    assert!(!app.report_open);
    render_once(&mut app);
    let text = screen_text(&mut app, 120, 40);
    assert!(text.contains("Freed"), "summary missing:\n{text}");
    assert!(text.contains("Trash"), "list must remain visible");

    app.handle_key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE))
        .unwrap();
    assert!(app.run_summary.is_none());
}

#[test]
fn cancelling_marks_remaining_cleaners_cancelled() {
    let mut app = app_with_categories();
    app.confirmation_mode = false;
    for it in &mut app.categories[0].items {
        it.selected = true;
    }
    app.request_run().unwrap();
    app.cancel_run();
    finish_run(&mut app);
    let sum = app.run_summary.clone().unwrap();
    assert!(sum.ok + sum.failed >= 1);
}

#[test]
fn renders_running_state_at_small_terminal_size() {
    let mut app = app_with_categories();
    app.handle_resize(60, 18);
    app.is_running = true;
    app.run_total = 2;
    app.show_log = true;
    let backend = TestBackend::new(60, 18);
    let mut terminal = Terminal::new(backend).unwrap();
    terminal.draw(|f| ui(f, &mut app)).unwrap();
}

#[test]
fn wide_footer_keeps_every_key_hint_visible() {
    let mut app = app_with_categories();
    // Below 30 rows the footer is the single key line.
    let text = screen_text(&mut app, 160, 24);
    for hint in [
        "Space: Select",
        "Enter: Run",
        "L: Log",
        "?: Help",
        "q: Quit",
    ] {
        assert!(text.contains(hint), "footer lost `{hint}`:\n{text}");
    }
}

// A tall terminal swaps the key line for the action bar (Windows CI reported its
// real console size, so the test above rendered this one and failed).
#[test]
fn action_bar_keeps_every_key_hint_visible() {
    let mut app = app_with_categories();
    let text = screen_text(&mut app, 160, 40);
    for hint in ["Space select", "Enter run", "L log", "? help", "q quit"] {
        assert!(text.contains(hint), "action bar lost `{hint}`:\n{text}");
    }
}

#[test]
fn title_always_shows_the_version() {
    let mut app = app_with_categories();
    let ver = cleansys_core::appinfo::version_label();
    for (w, h) in [(160, 40), (70, 24)] {
        let text = screen_text(&mut app, w, h);
        assert!(
            text.contains(&ver),
            "{w}x{h}: version {ver} missing in\n{text}"
        );
    }
}

#[test]
fn settings_overlay_renders_every_section() {
    use cleansys_tui::app::InfoTab;
    let mut app = app_with_categories();
    app.open_info(InfoTab::Settings);
    app.engine_cfg.scan_roots = vec!["/work/projects".into()];
    app.engine_cfg.exclude = vec!["~/keep/**".into()];
    let text = screen_text(&mut app, 120, 44);
    for needle in [
        "Settings (o)",
        "About (i)",
        "Scanning",
        "Project idle for at least",
        "Scan depth",
        "Hide cleaners with nothing to clean",
        "Ask before cleaning",
        "/work/projects",
        "Add a folder",
        "~/keep/**",
        "Add a pattern",
    ] {
        assert!(text.contains(needle), "missing `{needle}`:\n{text}");
    }
}

#[test]
fn about_overlay_shows_developer_github_and_version() {
    use cleansys_tui::app::InfoTab;
    let mut app = app_with_categories();
    app.open_info(InfoTab::About);
    let text = screen_text(&mut app, 120, 44);
    for needle in [
        cleansys_core::appinfo::AUTHOR,
        cleansys_core::appinfo::GITHUB_PROFILE,
        cleansys_core::appinfo::TAGLINE,
        "Report a bug",
        "License",
    ] {
        assert!(text.contains(needle), "missing `{needle}`:\n{text}");
    }
    assert!(text.contains(&cleansys_core::appinfo::title()));
}

#[test]
fn input_field_is_shown_while_adding_a_folder() {
    use cleansys_tui::app::{InfoTab, InputKind, SettingsInput};
    let mut app = app_with_categories();
    app.open_info(InfoTab::Settings);
    app.settings_input = Some(SettingsInput {
        kind: InputKind::Root,
        text: "/my/new/folder".into(),
    });
    let text = screen_text(&mut app, 120, 44);
    assert!(text.contains("/my/new/folder"), "{text}");
    assert!(text.contains("Enter: add"));
}

/// x positions of the cells drawn in the progress bar's highlight colour.
fn highlight_columns(app: &mut App) -> Vec<u16> {
    let backend = TestBackend::new(120, 40);
    let mut terminal = Terminal::new(backend).unwrap();
    terminal.draw(|f| ui(f, app)).unwrap();
    let buf = terminal.backend().buffer().clone();
    let mut xs = Vec::new();
    for y in 0..buf.area.height {
        for x in 0..buf.area.width {
            let cell = &buf[(x, y)];
            if cell.symbol() == "█"
                && cell.fg == tui_nuances::color::lighten(app.theme.success, 0.45)
            {
                xs.push(x);
            }
        }
    }
    xs.sort_unstable();
    xs.dedup();
    xs
}

#[test]
fn progress_bar_shows_percent_and_a_highlight_that_sweeps() {
    let mut app = app_with_categories();
    app.is_running = true;
    app.run_total = 4;
    app.run_done = 2;
    app.run_current = Some("Trash".into());
    app.categories[0].items[1].status = Some(cleansys_core::Status::Running);

    let mut seen = std::collections::HashSet::new();
    for tick in 0..16u32 {
        app.anim_tick = tick;
        let cols = highlight_columns(&mut app);
        assert!(!cols.is_empty(), "tick {tick}: no highlight drawn");
        seen.insert(cols[0]);
    }
    assert!(
        seen.len() > 3,
        "the highlight must move across the bar: {seen:?}"
    );

    app.anim_tick = 0;
    let text = screen_text(&mut app, 120, 40);
    assert!(text.contains("50%"), "percent missing:\n{text}");
    assert!(
        text.contains("█") && text.contains("░"),
        "bar glyphs missing"
    );
    assert!(text.contains("running Trash"));
}

// Drawing a frame never advances the animation (the event loop does, on its
// tick): a slow CI runner, more than 100 ms between frames, saw the next glyph.
#[test]
fn drawing_does_not_advance_the_spinner() {
    let mut app = app_with_categories();
    app.is_running = true;
    app.run_total = 2;
    app.anim_tick = 4;
    app.last_frame_time = std::time::Instant::now()
        .checked_sub(std::time::Duration::from_secs(1))
        .expect("the clock is past one second");
    let text = screen_text(&mut app, 120, 40);
    assert_eq!(app.anim_tick, 4);
    assert!(
        text.contains(cleansys_core::anim::spinner(4)),
        "spinner moved:\n{text}"
    );
}

#[test]
fn spinner_glyph_turns_with_the_tick() {
    let mut app = app_with_categories();
    app.is_running = true;
    app.run_total = 2;
    let mut glyphs = std::collections::HashSet::new();
    for tick in 0..10u32 {
        app.anim_tick = tick;
        let text = screen_text(&mut app, 120, 40);
        let g = cleansys_core::anim::spinner(tick);
        assert!(text.contains(g), "tick {tick}: spinner {g} not on screen");
        glyphs.insert(g);
    }
    assert_eq!(glyphs.len(), 10);
}

#[test]
fn animation_counter_advances_with_frames() {
    let mut app = app_with_categories();
    let start = app.anim_tick;
    for _ in 0..3 {
        std::thread::sleep(std::time::Duration::from_millis(120));
        app.update_animation();
    }
    assert!(app.anim_tick >= start + 3, "{} -> {}", start, app.anim_tick);
}

fn draw(app: &mut App) -> ratatui::buffer::Buffer {
    let mut t = Terminal::new(TestBackend::new(100, 40)).unwrap();
    t.draw(|f| ui(f, app)).unwrap();
    t.backend().buffer().clone()
}

#[test]
fn every_theme_renders_with_its_background() {
    let mut app = app_with_categories();
    for i in 0..cleansys_tui::theme::count() {
        app.set_theme(i);
        let buf = draw(&mut app);
        assert_eq!(
            buf[(0, 0)].bg,
            app.theme.background.unwrap_or_default(),
            "theme {i}"
        );
    }
}

#[test]
fn theme_picker_renders_and_lists_system_first() {
    let mut app = app_with_categories();
    app.theme_picker_open = true;
    let buf = draw(&mut app);
    let text: String = (0..40)
        .flat_map(|y| (0..100).map(move |x| (x, y)))
        .map(|p| buf[p].symbol().to_string())
        .collect();
    assert!(text.contains("Theme") && text.contains("System"));
}

// ── charts: dashboard / detail / report ────────────────────────────────

fn render(app: &mut App, w: u16, h: u16) {
    let mut terminal = Terminal::new(TestBackend::new(w, h)).expect("terminal");
    terminal.draw(|f| ui(f, app)).expect("draw must not error");
}

/// An app whose scan board holds sizes, as after a finished scan.
fn app_with_scan() -> App {
    use cleansys_core::{ScanBoard, ScanEntry, ScanInfo};
    let mut app = app_with_categories();
    let mut board = ScanBoard::new(&app.categories);
    board.start(4);
    for (ci, ii, bytes) in [
        (0, 0, 5_000_000_000u64),
        (0, 1, 120_000_000),
        (1, 0, 2_000_000),
    ] {
        let entries = (0..12)
            .map(|n| ScanEntry {
                path: format!("/x/{ci}/{ii}/dir{n}"),
                bytes: bytes / (n + 1),
                label: format!("dir{n}"),
                skippable: true,
            })
            .collect::<Vec<_>>();
        board.record(
            ci,
            ii,
            ScanInfo {
                bytes,
                items: 12,
                top_path: None,
                error: None,
                entries,
            },
        );
    }
    board.record(1, 1, ScanInfo::default());
    app.board = board;
    app
}

#[test]
fn dashboard_renders_with_and_without_data() {
    let mut app = app_with_categories();
    app.dashboard_open = true;
    render(&mut app, 120, 40);
    let mut app = app_with_scan();
    app.dashboard_open = true;
    render(&mut app, 120, 40);
    render(&mut app, 60, 20);
    let d = cleansys_tui::charts::dashboard_data(&app);
    assert_eq!(d.total, 5_122_000_000);
    assert_eq!(d.by_category.len(), 2);
    assert_eq!(d.by_risk[0], d.total);
}

#[test]
fn detail_view_renders() {
    let mut app = app_with_scan();
    app.detail_open = true;
    render(&mut app, 120, 40);
    app.next_item();
    render(&mut app, 100, 30);
    // A cleaner without a scan result must not panic either.
    let mut app = app_with_categories();
    app.detail_open = true;
    render(&mut app, 100, 30);
}

#[test]
fn report_summarises_a_finished_run() {
    use cleansys_core::Status;
    let mut app = app_with_scan();
    app.categories[0].items[0].status = Some(Status::Success("ok".into()));
    app.categories[0].items[0].bytes_cleaned = 4_000_000_000;
    app.categories[0].items[1].status = Some(Status::Success("ok".into()));
    app.categories[1].items[0].status = Some(Status::Error("Cancelled".into()));
    app.run_planned = 5_000_000_000;
    app.report_open = true;
    render(&mut app, 120, 40);
    render(&mut app, 50, 18);
    let r = cleansys_tui::charts::report_data(&app);
    assert_eq!(r.freed, 4_000_000_000);
    assert_eq!(r.cleaners.len(), 1);
    assert_eq!(r.nothing, 1);
    assert_eq!(r.failed.len(), 1);
    // Every cleaner that ran is listed, biggest first, with what the scan expected.
    assert_eq!(r.rows.len(), 3);
    assert_eq!(r.rows[0].freed, 4_000_000_000);
    assert_eq!(r.rows[0].planned, 5_000_000_000);
    assert!(matches!(
        r.rows[2].outcome,
        cleansys_tui::charts::Outcome::Failed(_)
    ));
}

#[test]
fn chart_keys_open_and_close_overlays() {
    use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
    let key = |c| KeyEvent::new(KeyCode::Char(c), KeyModifiers::NONE);
    let mut app = app_with_scan();
    app.handle_key(key('D')).unwrap();
    assert!(app.dashboard_open);
    app.handle_key(key('D')).unwrap();
    assert!(!app.dashboard_open);
    app.handle_key(key('v')).unwrap();
    assert!(app.detail_open);
    app.handle_key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE))
        .unwrap();
    assert!(!app.detail_open);
    app.handle_key(key('P')).unwrap();
    assert!(!app.report_open, "no run yet, nothing to report");
}

#[test]
fn chart_overlays_survive_every_terminal_size() {
    use cleansys_core::Status;
    for (w, h) in [
        (20, 6),
        (40, 10),
        (60, 18),
        (80, 24),
        (100, 30),
        (120, 40),
        (200, 60),
        (50, 60),
    ] {
        for which in 0..3 {
            let mut app = app_with_scan();
            app.categories[0].items[0].status = Some(Status::Success("ok".into()));
            app.categories[0].items[0].bytes_cleaned = 4_000_000_000;
            app.categories[1].items[0].status = Some(Status::Error("boom".into()));
            app.run_planned = 5_000_000_000;
            match which {
                0 => app.dashboard_open = true,
                1 => app.detail_open = true,
                _ => app.report_open = true,
            }
            render(&mut app, w, h);
        }
    }
}

#[test]
fn gui_style_header_cards_and_action_bar_are_drawn() {
    let mut app = app_with_categories();
    app.categories[0].items[0].selected = true;
    for (w, h) in [(160, 45), (100, 32)] {
        app.handle_resize(w, h);
        let text = screen_text(&mut app, w, h);
        assert!(text.contains("CleanSys"), "{w}x{h}: brand");
        assert!(text.contains("USER"), "{w}x{h}: scope badge");
        assert!(text.contains("1 selected"), "{w}x{h}: action bar summary");
        assert!(text.contains("Clean"), "{w}x{h}: clean button");
        assert!(text.contains('╭'), "{w}x{h}: rounded panels");
    }
}

#[test]
fn options_panel_and_focus_hint_are_drawn() {
    let mut app = app_with_scan();
    app.handle_resize(140, 40);
    app.options_open = true;
    app.show_log = true;
    for i in 0..30 {
        app.log(format!("log line {i}"));
    }
    app.scroll_log(5);
    let text = screen_text(&mut app, 140, 40);
    for needle in [
        "Options",
        "hide empty",
        "confirm run",
        "idle days",
        "Theme",
        "Activity ·",
    ] {
        assert!(text.contains(needle), "missing {needle}");
    }
}

/// Every view must survive any terminal size (down to absurdly small) without panicking,
/// and nothing may be drawn outside the frame.
#[test]
fn renders_every_view_at_every_size_without_panic() {
    type Setup = fn(&mut App);
    let views: &[(&str, Setup)] = &[
        ("main", |_| {}),
        ("help", |a| a.show_help = true),
        ("options", |a| a.options_open = true),
        ("info", |a| a.info_open = true),
        ("schedule-empty-list", |a| a.schedule_open = true),
        ("schedule-list", |a| {
            use cleansys_core::engine::schedule::{LastRun, Row, Schedule, State};
            a.schedule_open = true;
            a.schedule_rows = vec![
                Row {
                    schedule: Schedule::default(),
                    state: State::Active("systemd timer"),
                    last_run: Some(LastRun::default()),
                },
                Row {
                    schedule: Schedule {
                        id: "2".into(),
                        enabled: false,
                        ..Schedule::default()
                    },
                    state: State::Paused,
                    last_run: None,
                },
                Row {
                    schedule: Schedule {
                        id: "3".into(),
                        ..Schedule::default()
                    },
                    state: State::Missing,
                    last_run: None,
                },
            ];
            a.schedule_selected = 1;
            a.schedule_message = "Press d again to delete [2].".into();
        }),
        ("schedule", |a| {
            a.schedule_open = true;
            a.schedule_editing = true;
        }),
        ("schedule-minutes", |a| {
            a.schedule_open = true;
            a.schedule_editing = true;
            a.schedule_draft.frequency = cleansys_core::engine::schedule::Frequency::Minutes;
        }),
        ("schedule-hourly", |a| {
            a.schedule_open = true;
            a.schedule_editing = true;
            a.schedule_draft.frequency = cleansys_core::engine::schedule::Frequency::Hourly;
        }),
        ("themes", |a| a.theme_picker_open = true),
        ("preview", |a| a.preview_open = true),
        ("report", |a| a.report_open = true),
        ("dashboard", |a| a.dashboard_open = true),
        ("detail", |a| a.detail_open = true),
        ("usage", |a| {
            a.usage = Some(cleansys_tui::usage_view::UsageView::open(
                std::env::temp_dir(),
            ));
            std::thread::sleep(std::time::Duration::from_millis(300));
            if let Some(u) = a.usage.as_mut() {
                u.poll();
            }
        }),
        ("confirm", |a| a.awaiting_run_confirmation = true),
        ("admin", |a| a.needs_admin_notice = true),
        ("filter", |a| {
            a.filter_active = true;
            a.filter = "a very long search text that cannot possibly fit".into();
        }),
        ("log", |a| {
            a.show_log = true;
            a.operation_logs = vec![
                "✓ 日本語のとても長いログ行 that is longer than the panel"
                    .into();
                30
            ];
        }),
    ];
    let sizes = [
        (1, 1),
        (5, 3),
        (10, 4),
        (20, 6),
        (30, 10),
        (40, 12),
        (60, 20),
        (80, 24),
        (100, 30),
        (140, 45),
        (220, 60),
    ];
    for (name, setup) in views {
        for (w, h) in sizes {
            let mut app = app_with_categories();
            app.terminal_width = w;
            app.terminal_height = h;
            setup(&mut app);
            let mut terminal = Terminal::new(TestBackend::new(w, h)).expect("terminal");
            let res = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                terminal.draw(|f| ui(f, &mut app)).expect("draw");
            }));
            assert!(res.is_ok(), "view {name} panicked at {w}x{h}");
        }
    }
}

#[test]
fn opted_out_cleaner_shows_scan_off_and_help_lists_the_key() {
    let mut app = app_with_categories();
    app.persist = false;
    app.item_list_state.select(Some(0));
    app.toggle_scan_enabled();
    let text = screen_text(&mut app, 120, 40);
    assert!(
        text.contains("scan off · x to enable"),
        "row says how to enable"
    );
    app.show_help = true;
    let help = screen_text(&mut app, 120, 60);
    assert!(help.contains("Scan on/off"), "help documents the s key");
}

#[test]
fn a_stopped_scan_is_announced() {
    let mut app = app_with_categories();
    app.persist = false;
    app.start_scan();
    app.stop_scan();
    let text = screen_text(&mut app, 120, 40);
    assert!(text.contains("scan stopped"));
}

#[test]
fn action_bar_shows_the_scan_toggle_key() {
    let mut app = app_with_categories();
    let text = screen_text(&mut app, 160, 40);
    assert!(text.contains("scan on/off"));
}

#[test]
fn the_menu_shows_an_all_entry_for_each_area() {
    let mut app = app_with_categories();
    let text = screen_text(&mut app, 120, 40);
    assert!(text.contains("All user land"));
}

fn finish_scan(app: &mut App) {
    use cleansys_core::ScanInfo;
    let shape: Vec<usize> = app.categories.iter().map(|c| c.items.len()).collect();
    app.board.start(shape.iter().sum());
    for (ci, n) in shape.into_iter().enumerate() {
        for ii in 0..n {
            let info = ScanInfo {
                bytes: 1_000_000,
                items: 1,
                ..ScanInfo::default()
            };
            app.board.record(ci, ii, info);
        }
    }
}

#[test]
fn category_panel_counts_cleaners_with_scanning_off_once_the_scan_is_complete() {
    let mut app = app_with_categories();
    app.persist = false;
    // A finished scan: every cleaner recorded.
    finish_scan(&mut app);
    assert!(app.board.complete());
    let before = screen_text(&mut app, 140, 40);
    assert!(!before.contains("scan off (x/X)"), "nothing is off yet");
    app.item_list_state.select(Some(0));
    app.toggle_scan_enabled();
    // Toggling re-measures; finish that scan the same way.
    finish_scan(&mut app);
    let after = screen_text(&mut app, 140, 40);
    assert!(
        after.contains("1 scan off (x/X)"),
        "the category panel title should name the count and the key:\n{after}"
    );
}

/// The selected cleaner row's text must be readable on the selection in every theme
/// (High Contrast once selected white text on white).
#[test]
fn the_selected_row_is_readable_in_every_theme() {
    use tui_nuances::color::contrast_ratio;
    let mut unreadable = Vec::new();
    for i in 0..cleansys_tui::theme::count() {
        let theme = cleansys_tui::theme::by_index(i);
        cleansys_tui::theme::set_current(std::sync::Arc::clone(&theme));
        let mut app = app_with_categories();
        app.theme = std::sync::Arc::clone(&theme);
        app.focus = cleansys_tui::app::Focus::Items;
        app.item_list_state.select(Some(0));
        let backend = TestBackend::new(120, 40);
        let mut terminal = Terminal::new(backend).unwrap();
        terminal.draw(|f| ui(f, &mut app)).unwrap();
        let buf = terminal.backend().buffer().clone();
        // The rows of the highlighted cleaner (its name line and the lines under it that
        // share the selection background), not other selection-coloured widgets.
        let (ci, ii) = app.current_item().expect("a selected cleaner");
        let name = app.categories[ci].items[ii].name.clone();
        let row_text = |y: u16| -> String {
            (0..buf.area.width)
                .map(|x| buf[(x, y)].symbol().to_string())
                .collect()
        };
        let first = (0..buf.area.height)
            .find(|y| row_text(*y).contains(&name))
            .expect("selected cleaner drawn");
        let rows: Vec<u16> = (first..buf.area.height)
            .take_while(|y| (0..buf.area.width).any(|x| buf[(x, *y)].bg == theme.selection_bg))
            .collect();
        let worst = rows
            .iter()
            .flat_map(|y| (0..buf.area.width).map(move |x| (x, *y)))
            .map(|(x, y)| &buf[(x, y)])
            .filter(|c| c.bg == theme.selection_bg && c.symbol().chars().any(char::is_alphanumeric))
            .map(|c| contrast_ratio(c.fg, c.bg))
            .fold(f64::INFINITY, f64::min);
        if worst < 2.0 {
            unreadable.push(format!(
                "{}: {worst:.2}",
                cleansys_tui::theme::entries()[i].label
            ));
        }
    }
    cleansys_tui::theme::set_current(cleansys_tui::theme::by_index(0));
    assert!(
        unreadable.is_empty(),
        "selected-row text unreadable: {unreadable:?}"
    );
}

#[test]
fn a_parked_category_is_drawn_last_with_a_scan_off_marker() {
    let mut app = app_with_categories();
    app.persist = false;
    finish_scan(&mut app);
    app.focus = cleansys_tui::app::Focus::Categories;
    app.category_index = 1; // "User"
    app.toggle_scan_category();
    let text = screen_text(&mut app, 120, 40);
    let line = text
        .lines()
        .find(|l| l.contains("User") && l.contains("scan off"))
        .unwrap_or_else(|| panic!("no parked row:\n{text}"));
    assert!(
        ["◌", "○", "◎"].iter().any(|f| line.contains(f)),
        "animated marker: {line}"
    );
}

#[test]
fn the_password_dialog_hides_what_is_behind_it_and_covers_other_dialogs() {
    let mut app = app_with_categories();
    app.dashboard_open = true;
    app.password_prompt.show();
    let mut t = Terminal::new(TestBackend::new(100, 40)).unwrap();
    t.draw(|f| ui(f, &mut app)).unwrap();
    let buf = t.backend().buffer().clone();
    // Find the prompt's frame and check every cell inside is solid and holds only its text.
    let text: String = (0..40)
        .map(|y| {
            (0..100)
                .map(|x| buf[(x, y)].symbol().to_string())
                .collect::<String>()
                + "\n"
        })
        .collect();
    assert!(text.contains("Authentication Required"), "{text}");
    // Drawn over the dashboard, not under it: its lines are whole.
    assert!(
        text.contains("Please enter your password to continue:"),
        "{text}"
    );
    let row = text.lines().position(|l| l.contains("Password:")).unwrap() as u16;
    let col = text
        .lines()
        .nth(row as usize)
        .unwrap()
        .chars()
        .position(|c| c == 'P')
        .unwrap() as u16;
    for x in col..col + 30 {
        assert_ne!(
            buf[(x, row)].bg,
            ratatui::style::Color::Reset,
            "see-through at {x},{row}"
        );
    }
}

#[test]
fn the_machines_screen_draws_and_closes_and_explains_a_missing_fleet() {
    use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
    // Nothing is set up: the screen says how to (and never connects).
    let mut app = app_with_categories();
    app.persist = false;
    app.machines = Some(cleansys_fleet::panel::Panel::with_problem(
        "no fleet set up: `cleansys-fleet setup --broker <host> --machines a,b`".into(),
    ));
    let buf = draw(&mut app);
    let text: String = (0..40)
        .map(|y| {
            (0..100)
                .map(|x| buf[(x, y)].symbol().to_string())
                .collect::<String>()
                + "\n"
        })
        .collect();
    assert!(text.contains("Machines"), "{text}");
    assert!(
        text.contains("No fleet yet") && text.contains("cleansys-fleet setup"),
        "{text}"
    );
    // Keys are the screen's while it is open; Esc closes it.
    app.handle_key(KeyEvent::new(KeyCode::Char('r'), KeyModifiers::NONE))
        .unwrap();
    app.handle_key(KeyEvent::new(KeyCode::Char('c'), KeyModifiers::NONE))
        .unwrap();
    assert!(app.machines.is_some(), "no key but Esc/q/M closes it");
    assert!(!app.machines_changed() || app.machines.is_some());
    app.handle_key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE))
        .unwrap();
    assert!(app.machines.is_none());
}

#[test]
fn the_machines_screen_shows_a_live_fleet_asks_before_cleaning_and_redraws_on_change() {
    use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
    let key = |app: &mut App, c: KeyCode| {
        app.handle_key(KeyEvent::new(c, KeyModifiers::NONE))
            .unwrap();
    };
    let screen = |app: &mut App| -> String {
        let buf = draw(app);
        (0..40)
            .map(|y| {
                (0..100)
                    .map(|x| buf[(x, y)].symbol().to_string())
                    .collect::<String>()
                    + "\n"
            })
            .collect()
    };
    let mut demo = cleansys_fleet::demo::demo();
    assert!(demo.settle());
    let mut app = app_with_categories();
    app.persist = false;
    app.machines = Some(demo.take_panel());
    assert!(app.machines_changed(), "the first look always draws");
    assert!(
        !app.machines_changed(),
        "and then only when something changed"
    );

    let text = screen(&mut app);
    assert!(
        text.contains("laptop") && text.contains("you may clean"),
        "{text}"
    );
    assert!(text.contains("nas") && text.contains("scan only"), "{text}");
    assert!(text.contains("gone"), "{text}");

    // `S` scans every machine; the screen redraws when the answers arrive.
    key(&mut app, KeyCode::Char('S'));
    assert!(
        app.is_busy(),
        "asking: the spinner-free screen still wants ticks"
    );
    let end = std::time::Instant::now() + std::time::Duration::from_secs(30);
    // Every machine must have answered (not only the first): `c` asks about the scanned ones.
    loop {
        let text = screen(&mut app);
        // `gone` never answers, so its line says `scanning…` for good.
        let pending = text
            .lines()
            .any(|l| (l.contains("laptop") || l.contains("nas")) && l.contains("scanning…"));
        if text.contains("reclaimable") && !pending {
            break;
        }
        assert!(std::time::Instant::now() < end, "no scan result: {text}");
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    assert!(app.machines_changed(), "an answer arrived: draw");
    assert_eq!(
        demo.laptop.cleans.load(std::sync::atomic::Ordering::SeqCst),
        0
    );

    // `c` asks, naming the machines; any other key says no.
    key(&mut app, KeyCode::Char('c'));
    let text = screen(&mut app);
    assert!(
        text.contains("Clean the recommended cleaners on laptop?"),
        "{text}"
    );
    key(&mut app, KeyCode::Char('n'));
    assert!(!screen(&mut app).contains("Clean the recommended"));
    assert_eq!(
        demo.laptop.cleans.load(std::sync::atomic::Ordering::SeqCst),
        0
    );
    key(&mut app, KeyCode::Char('c'));
    key(&mut app, KeyCode::Char('y'));
    let end = std::time::Instant::now() + std::time::Duration::from_secs(30);
    while demo.laptop.cleans.load(std::sync::atomic::Ordering::SeqCst) == 0 {
        assert!(std::time::Instant::now() < end, "the clean never ran");
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    assert_eq!(demo.nas.cleans.load(std::sync::atomic::Ordering::SeqCst), 0);
    key(&mut app, KeyCode::Esc);
    assert!(app.machines.is_none() && !app.machines_changed());
}
