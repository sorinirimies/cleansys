//! Overlays drawn over the main screen: help, run confirmation, schedule, preview,
//! the Administrator notice, Settings / About and the theme picker.

use ratatui::{
    Frame,
    layout::{Constraint, Direction, Layout, Rect},
    style::{Color, Modifier, Style},
    text::{Line, Span},
    widgets::{Block, Borders, List, ListItem, Paragraph, Wrap},
};

use crate::app::{App, InfoTab, InputKind, SettingsRow};
use cleansys_core::format_size;

use super::{clip_spans, clip_str, row_line, shorten_left};

/// Draws the help; returns the scroll offset actually used (clamped to the content).
pub(super) fn render_help(f: &mut Frame, area: Rect, scroll: u16) -> u16 {
    let h = |t: &'static str| {
        Line::from(vec![Span::styled(
            t,
            Style::default().add_modifier(Modifier::BOLD),
        )])
    };
    let l = |t: &'static str| Line::from(vec![Span::raw(t)]);
    let help_text = vec![
        Line::from(vec![Span::styled(
            "Cleansys Help",
            Style::default()
                .fg(crate::theme::th().accent)
                .add_modifier(Modifier::BOLD),
        )]),
        l(""),
        h("Navigation:"),
        l("  ↑/↓ (j/k): Navigate cleaners      Home/End: first / last"),
        l("  Tab/Shift+Tab: Switch pane (categories · cleaners · activity)"),
        l("  ←/→: Back out / go in (categories → cleaners → details)"),
        l("  O: Options panel     L: Activity log (↑/↓ PgUp/PgDn scroll)"),
        l("  /: Filter cleaners across all categories (Esc clears)"),
        l("  e: Hide/show cleaners with nothing to clean"),
        l(""),
        h("Settings & info:"),
        l("  o: Settings (idle days, scan depth, folders, exclusions, confirm, hide empty)"),
        l("  i: About — version, developer, GitHub (Enter opens a link)    Tab: switch tab"),
        l(""),
        h("Selecting:"),
        l("  Space: Toggle the highlighted cleaner"),
        l("  →: Expand a cleaner's paths (↑/↓ move, Space tick, a/n all/none, ← back)"),
        l("  a / n: Select / deselect all in this category    A / N: everywhere"),
        l("  r: Select the recommended set (safe, user-land cleaners)"),
        l("  [ / ]: Idle days for project build output (fewer / more), then re-scans"),
        l(""),
        h("Cleaning:"),
        l("  d: Preview (dry-run) — exact paths and sizes, deletes nothing"),
        l("  Enter: Run the selected cleaners (asks for confirmation; y toggles that)"),
        l("  Progress, the outcome and the activity log appear under the list;"),
        l("  q / Esc cancels a running clean, Esc dismisses the summary, L toggles the log"),
        l("  S: Scan sizes (R too); Esc stops a running scan   C: Schedule automatic cleaning"),
        l("  x: Scan on/off for the highlighted cleaner   X: for its whole category (saved;"),
        l("     slow categories start off, a clean never waits for the scan)"),
        l("  D: Dashboard (disk, space by category/risk)   v: Charts for the highlighted cleaner"),
        l("  U: Disk usage — where did my disk go? (↑/↓, Enter opens a folder, ← goes up)"),
        l("  P: Report of the last clean (opens automatically when a clean finishes)"),
        l("  T: Theme picker (System follows your OS light/dark; ↑/↓ previews, Esc closes)"),
        l(""),
        h("System Operations:"),
        l("  System cleaners need sudo/root: run 'sudo cleansys' or enter your"),
        l("  password when prompted. Items marked (root) ask for elevation."),
        l(""),
        h("Other:"),
        l("  ?: Show/hide help"),
        l("  q: Quit"),
    ];

    // Rows after wrapping (a line wraps at word boundaries; this is a close estimate).
    let inner_w = area.width.saturating_sub(2).max(1) as usize;
    let rows: usize = help_text
        .iter()
        .map(|l| l.width().div_ceil(inner_w).max(1))
        .sum();
    let max_scroll = (rows as u16).saturating_sub(area.height.saturating_sub(2));
    let scroll = scroll.min(max_scroll);
    let mut block = Block::default().title("Help").borders(Borders::ALL);
    if max_scroll > 0 {
        block = block.title_bottom(
            Line::from(format!(" ↑/↓ PgUp/PgDn scroll · {scroll}/{max_scroll} ")).right_aligned(),
        );
    }
    let help = Paragraph::new(help_text)
        .block(block)
        .scroll((scroll, 0))
        .wrap(Wrap { trim: true });

    f.render_widget(help, area);
    scroll
}

/// Wipe `rect` and paint the theme background, so a dialog is opaque even on terminals
/// where the reset colour is transparent.
pub(crate) fn clear_popup(f: &mut Frame, rect: Rect) {
    crate::dialog::paint_background(&crate::theme::th(), rect, f.buffer_mut());
}

/// Widest a dialog gets, however large the terminal.
pub(super) const MAX_POPUP_WIDTH: u16 = 100;

/// Compute a centered popup `Rect` covering roughly `width_pct`/`height_pct` of `area`,
/// clamped to a sensible minimum/maximum size.
pub(super) fn centered_popup(area: Rect, width_pct: u16, height_pct: u16) -> Rect {
    crate::dialog::centered(area, width_pct, height_pct, MAX_POPUP_WIDTH)
}

/// Overlay shown before actually cleaning: lists exactly what's selected and
/// requires an explicit Enter/y (confirm) or Esc/n (cancel).
pub(super) fn render_confirm_run(f: &mut Frame, app: &App, area: Rect) {
    let selected_count = app.pending_run_selection.len();
    let mut lines = vec![
        Line::from(vec![Span::styled(
            "! Confirm Cleaning",
            Style::default()
                .fg(crate::theme::th().warning)
                .add_modifier(Modifier::BOLD),
        )]),
        Line::from(vec![Span::raw("")]),
        Line::from(vec![Span::raw(format!(
            "This will permanently delete files for {selected_count} selected cleaner(s):"
        ))]),
        Line::from(vec![Span::raw("")]),
    ];

    for (_, _, name, _, requires_root) in app.pending_run_selection.iter().take(15) {
        let suffix = if *requires_root { " (root)" } else { "" };
        lines.push(Line::from(vec![Span::raw(format!("  • {name}{suffix}"))]));
    }
    if app.pending_run_selection.len() > 15 {
        lines.push(Line::from(vec![Span::styled(
            format!("  … and {} more", app.pending_run_selection.len() - 15),
            Style::default().fg(crate::theme::th().muted),
        )]));
    }

    lines.push(Line::from(vec![Span::raw("")]));
    lines.push(Line::from(vec![Span::styled(
        "Enter/y: Run now    Esc/n: Cancel",
        Style::default()
            .fg(crate::theme::th().success)
            .add_modifier(Modifier::BOLD),
    )]));

    // The key hint is the last body line; the dialog draws it itself.
    lines.truncate(lines.len() - 2);
    crate::dialog::Dialog::new(&crate::theme::th(), "Confirm")
        .tone(crate::dialog::DialogTone::Warning)
        .lines(lines)
        .hint("Enter/y: Run now    Esc/n: Cancel")
        .render_centered(area, f.buffer_mut());
}

/// Overlay shown for a preview (dry-run): lists what *would* be cleaned and
/// its real measured size, without anything having been deleted.
/// Overlay for automatic (scheduled) cleaning: the list of schedules, or the editor of one.
pub(super) fn render_schedule(f: &mut Frame, app: &App, area: Rect) {
    if app.schedule_editing {
        render_schedule_editor(f, app, area);
    } else {
        render_schedule_list(f, app, area);
    }
}

/// One line per schedule: id, when, what it cleans, state, last run.
pub(super) fn render_schedule_list(f: &mut Frame, app: &App, area: Rect) {
    use cleansys_core::engine::schedule::State;
    let th = crate::theme::th();
    let popup = centered_popup(area, 80, 70);
    let mut lines = vec![
        Line::from(Span::styled(
            format!(
                "⏰ Automatic cleaning — {} schedule(s)",
                app.schedule_rows.len()
            ),
            Style::default().fg(th.accent).add_modifier(Modifier::BOLD),
        )),
        Line::from(""),
    ];
    for (i, row) in app.schedule_rows.iter().enumerate() {
        let sel = i == app.schedule_selected;
        let (dot, color) = match row.state {
            State::Active(_) => ("●", th.success),
            State::Paused => ("⏸", th.muted),
            State::Missing => ("!", th.warning),
        };
        let style = if sel {
            Style::default()
                .fg(crate::theme::bg(&th))
                .bg(th.accent)
                .add_modifier(Modifier::BOLD)
        } else {
            Style::default()
        };
        lines.push(Line::from(vec![
            Span::raw(if sel { "▶ " } else { "  " }),
            Span::styled(dot, Style::default().fg(color)),
            Span::styled(
                format!(" [{}] {} ", row.schedule.id, row.schedule.describe()),
                style,
            ),
            Span::styled(
                format!(" {}", row.schedule.scope_label()),
                Style::default().fg(th.muted),
            ),
        ]));
        let last = row.last_run.as_ref().map_or("never run".to_string(), |l| {
            format!(
                "last run {} — freed {}",
                l.ago(),
                format_size(l.bytes_freed)
            )
        });
        lines.push(Line::from(Span::styled(
            format!("      {} · {last}", row.state.label()),
            Style::default().fg(th.muted),
        )));
    }
    lines.push(Line::from(""));
    if !app.schedule_message.is_empty() {
        lines.push(Line::from(Span::styled(
            app.schedule_message.clone(),
            Style::default().fg(th.warning),
        )));
        lines.push(Line::from(""));
    }
    lines.push(Line::from(Span::styled(
        "↑/↓ select   Enter edit   n new   p pause/resume   d delete   Esc close",
        Style::default().fg(th.success).add_modifier(Modifier::BOLD),
    )));
    let widget = Paragraph::new(lines)
        .block(
            Block::default()
                .title("Schedules")
                .borders(Borders::ALL)
                .border_style(Style::default().fg(th.accent)),
        )
        .wrap(Wrap { trim: false });
    clear_popup(f, popup);
    f.render_widget(widget, popup);
}

/// Editor for one schedule.
pub(super) fn render_schedule_editor(f: &mut Frame, app: &App, area: Rect) {
    use crate::app::ScheduleField;
    use cleansys_core::engine::schedule::{Backend, Frequency, Scope, WEEKDAYS};

    let popup = centered_popup(area, 70, 80);
    let d = &app.schedule_draft;

    let mut lines = vec![
        Line::from(vec![Span::styled(
            format!(
                "⏰ Schedule [{}]{}",
                d.id,
                if d.enabled { "" } else { " (paused)" }
            ),
            Style::default()
                .fg(crate::theme::th().accent)
                .add_modifier(Modifier::BOLD),
        )]),
        Line::from(""),
        Line::from(match &app.schedule_installed {
            Some(b) => Span::styled(
                format!("Status: ACTIVE via {b} — {}", d.describe()),
                Style::default().fg(crate::theme::th().success),
            ),
            None => Span::styled(
                "Status: not scheduled",
                Style::default().fg(crate::theme::th().muted),
            ),
        }),
    ];
    if let Some(l) = &app.schedule_last_run {
        lines.push(Line::from(Span::styled(
            format!(
                "Last run: {} — freed {} ({} cleaners{})",
                l.ago(),
                format_size(l.bytes_freed),
                l.cleaners_run,
                if l.scheduled { ", scheduled" } else { "" }
            ),
            Style::default().fg(crate::theme::th().muted),
        )));
    }
    lines.push(Line::from(""));

    for (i, field) in app.schedule_fields().iter().enumerate() {
        let (label, value) = match field {
            ScheduleField::Frequency => (
                "Repeat",
                match d.frequency {
                    Frequency::Minutes => "Every N minutes",
                    Frequency::Hourly => "Hourly",
                    Frequency::Daily => "Daily",
                    Frequency::Weekly => "Weekly",
                    Frequency::Monthly => "Monthly",
                }
                .to_string(),
            ),
            ScheduleField::Interval => ("Every (min)", d.interval_minutes.to_string()),
            ScheduleField::Hour => ("Hour", format!("{:02}", d.hour)),
            ScheduleField::Minute => ("Minute", format!("{:02}", d.minute)),
            ScheduleField::Day => match d.frequency {
                Frequency::Monthly => ("Day of month", d.day_of_month.to_string()),
                _ => (
                    "Weekday",
                    WEEKDAYS[usize::from(d.weekday.min(6))].to_string(),
                ),
            },
            ScheduleField::Scope => (
                "Cleans",
                match d.scope {
                    Scope::Recommended => "Recommended — safe caches only".to_string(),
                    Scope::Extended => "Extended — safe + moderate".to_string(),
                    Scope::Selected => {
                        "Selected — the cleaners ticked in the main list".to_string()
                    }
                },
            ),
            ScheduleField::Backend => (
                "Backend",
                match d.backend {
                    Backend::Auto => "Auto (systemd timer, else cron)",
                    Backend::Systemd => "systemd user timer",
                    Backend::Cron => "cron (crontab)",
                }
                .to_string(),
            ),
        };
        let selected = i == app.schedule_field;
        let style = if selected {
            Style::default()
                .fg(crate::theme::bg(&crate::theme::th()))
                .bg(crate::theme::th().accent)
                .add_modifier(Modifier::BOLD)
        } else {
            Style::default()
        };
        lines.push(Line::from(vec![
            Span::raw(if selected { "▶ " } else { "  " }),
            Span::styled(
                format!("{label:<14}"),
                Style::default().add_modifier(Modifier::BOLD),
            ),
            Span::styled(format!(" ◀ {value} ▶ "), style),
        ]));
    }

    lines.push(Line::from(""));
    lines.push(Line::from(format!("Will run: {}", d.describe())));
    lines.push(Line::from(Span::styled(
        "Unattended runs only touch user-land cleaners, skip apps that are open,",
        Style::default().fg(crate::theme::th().muted),
    )));
    lines.push(Line::from(Span::styled(
        "and never include caution-risk cleaners unless you ticked them (Selected).",
        Style::default().fg(crate::theme::th().muted),
    )));
    lines.push(Line::from(""));
    lines.push(Line::from(Span::styled(
        app.schedule_message.clone(),
        Style::default().fg(crate::theme::th().warning),
    )));
    lines.push(Line::from(""));
    lines.push(Line::from(Span::styled(
        "↑/↓ field   ←/→ change   Enter save   Esc back",
        Style::default()
            .fg(crate::theme::th().success)
            .add_modifier(Modifier::BOLD),
    )));

    let widget = Paragraph::new(lines)
        .block(
            Block::default()
                .title("Schedule")
                .borders(Borders::ALL)
                .border_style(Style::default().fg(crate::theme::th().accent)),
        )
        .wrap(Wrap { trim: false });
    clear_popup(f, popup);
    f.render_widget(widget, popup);
}

pub(super) fn render_preview(f: &mut Frame, app: &App, area: Rect) {
    let popup = centered_popup(area, 80, 75);

    let total_bytes: u64 = app.preview_results.iter().map(|(_, r)| r.total_bytes).sum();
    let total_items: usize = app
        .preview_results
        .iter()
        .map(|(_, r)| r.item_count())
        .sum();

    let mut lines = vec![
        Line::from(vec![Span::styled(
            "Preview (dry-run)",
            Style::default()
                .fg(crate::theme::th().accent)
                .add_modifier(Modifier::BOLD),
        )]),
        Line::from(vec![Span::raw("")]),
        Line::from(vec![Span::raw(format!(
            "Would free {} across {total_items} item(s). Nothing has been deleted.",
            format_size(total_bytes)
        ))]),
        Line::from(vec![Span::raw("")]),
    ];

    if app.preview_results.is_empty() {
        lines.push(Line::from(vec![Span::styled(
            "Nothing to clean — all selected cleaners are already empty.",
            Style::default().fg(crate::theme::th().muted),
        )]));
    }

    for (name, result) in app
        .preview_results
        .iter()
        .filter(|(_, r)| r.total_bytes > 0)
    {
        lines.push(Line::from(vec![Span::styled(
            format!(
                "{name} — {} across {} item(s)",
                format_size(result.total_bytes),
                result.item_count()
            ),
            Style::default().add_modifier(Modifier::BOLD),
        )]));
        for item in result.items.iter().take(3) {
            lines.push(Line::from(vec![Span::raw(format!(
                "    • {} ({})",
                item.path_str(),
                format_size(item.size)
            ))]));
        }
        if result.items.len() > 3 {
            lines.push(Line::from(vec![Span::styled(
                format!("    … and {} more", result.items.len() - 3),
                Style::default().fg(crate::theme::th().muted),
            )]));
        }
        lines.push(Line::from(vec![Span::raw("")]));
    }

    lines.push(Line::from(vec![Span::styled(
        "Enter/Esc/q: Close",
        Style::default()
            .fg(crate::theme::th().success)
            .add_modifier(Modifier::BOLD),
    )]));

    let popup_widget = Paragraph::new(lines)
        .block(
            Block::default()
                .title("Preview")
                .borders(Borders::ALL)
                .border_style(Style::default().fg(crate::theme::th().accent)),
        )
        .wrap(Wrap { trim: true });

    clear_popup(f, popup);
    f.render_widget(popup_widget, popup);
}

/// Overlay shown when a selected cleaner needs Administrator privileges on
/// Windows, where there is no interactive sudo-password prompt to fall back
/// to — the user must restart the process elevated themselves.
pub(super) fn render_admin_notice(f: &mut Frame, area: Rect) {
    let popup = centered_popup(area, 60, 30);

    let lines = vec![
        Line::from(vec![Span::styled(
            "! Administrator privileges required",
            Style::default()
                .fg(crate::theme::th().warning)
                .add_modifier(Modifier::BOLD),
        )]),
        Line::from(vec![Span::raw("")]),
        Line::from(vec![Span::raw(
            "One or more selected cleaners need Administrator privileges.",
        )]),
        Line::from(vec![Span::raw(
            "Restart CleanSys as Administrator to use them.",
        )]),
        Line::from(vec![Span::raw("")]),
        Line::from(vec![Span::styled(
            "Enter/Esc/q: Close",
            Style::default()
                .fg(crate::theme::th().success)
                .add_modifier(Modifier::BOLD),
        )]),
    ];

    let popup_widget = Paragraph::new(lines)
        .block(
            Block::default()
                .title("Administrator required")
                .borders(Borders::ALL)
                .border_style(Style::default().fg(crate::theme::th().warning)),
        )
        .wrap(Wrap { trim: true });

    clear_popup(f, popup);
    f.render_widget(popup_widget, popup);
}

// ── Settings / About overlay ──────────────────────────────────────────────

pub(super) fn tab_line(app: &App, width: usize) -> Line<'static> {
    let tab = |label: &'static str, active: bool| {
        if active {
            Span::styled(
                format!(" {label} "),
                Style::default()
                    .fg(crate::theme::bg(&crate::theme::th()))
                    .bg(crate::theme::th().accent)
                    .add_modifier(Modifier::BOLD),
            )
        } else {
            Span::styled(
                format!(" {label} "),
                Style::default().fg(crate::theme::th().secondary),
            )
        }
    };
    Line::from(clip_spans(
        vec![
            tab("Settings (o)", app.info_tab == InfoTab::Settings),
            Span::raw(" "),
            tab("About (i)", app.info_tab == InfoTab::About),
            Span::styled(
                "   Tab: switch",
                Style::default().fg(crate::theme::th().muted),
            ),
        ],
        width,
    ))
}

pub(super) fn render_info(f: &mut Frame, app: &mut App, area: Rect) {
    let popup = centered_popup(area, 82, 88);
    clear_popup(f, popup);
    let block = Block::default()
        .title(format!(" {} ", cleansys_core::appinfo::title()))
        .borders(Borders::ALL)
        .border_style(Style::default().fg(crate::theme::th().accent));
    let inner = block.inner(popup);
    f.render_widget(block, popup);

    let chunks = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Length(2), // tabs
            Constraint::Min(3),    // body
            Constraint::Length(2), // message + hint
        ])
        .split(inner);
    f.render_widget(
        Paragraph::new(vec![tab_line(app, chunks[0].width as usize), Line::raw("")]),
        chunks[0],
    );

    match app.info_tab {
        InfoTab::Settings => render_settings_tab(f, app, chunks[1]),
        InfoTab::About => render_about_tab(f, app, chunks[1]),
    }

    let wide = chunks[2].width >= 74;
    let hint = match (app.info_tab, app.settings_input.is_some(), wide) {
        (_, true, _) => "Enter: add · Esc: cancel",
        (InfoTab::Settings, false, true) => {
            "↑/↓ move · ←/→ change · Space toggle/add · d remove · Tab About · Esc close"
        }
        (InfoTab::Settings, false, false) => "↑/↓ ←/→ Space d · Tab · Esc",
        (InfoTab::About, false, true) => {
            "↑/↓ move · Enter: open link in your browser · Tab Settings · Esc close"
        }
        (InfoTab::About, false, false) => "↑/↓ · Enter open · Tab · Esc",
    };
    let hint = clip_str(hint, chunks[2].width as usize);
    let message = clip_str(&app.settings_message, chunks[2].width as usize);
    let msg_style = Style::default().fg(crate::theme::th().warning);
    let lines = vec![
        Line::from(Span::styled(message, msg_style)),
        Line::from(Span::styled(
            hint,
            Style::default().fg(crate::theme::th().muted),
        )),
    ];
    f.render_widget(Paragraph::new(lines), chunks[2]);
}

pub(super) fn value_span(text: String, focused: bool) -> Span<'static> {
    if focused {
        Span::styled(
            format!("◂ {text} ▸"),
            Style::default()
                .fg(crate::theme::th().accent)
                .add_modifier(Modifier::BOLD),
        )
    } else {
        Span::styled(text, Style::default().fg(crate::theme::th().accent))
    }
}

pub(super) fn switch_span(on: bool) -> Span<'static> {
    if on {
        Span::styled("[x] on ", Style::default().fg(crate::theme::th().success))
    } else {
        Span::styled("[ ] off", Style::default().fg(crate::theme::th().muted))
    }
}

pub(super) fn render_settings_tab(f: &mut Frame, app: &mut App, area: Rect) {
    // minus the two columns of the "> " highlight symbol
    let width = (area.width as usize).saturating_sub(2);
    let rows = app.settings_rows();
    let mut items: Vec<ListItem> = Vec::new();
    let mut display_of: Vec<usize> = Vec::new(); // selectable index -> list index
    let header = |t: &'static str| {
        ListItem::new(Line::from(Span::styled(
            t,
            Style::default()
                .fg(crate::theme::th().warning)
                .add_modifier(Modifier::BOLD),
        )))
    };
    let roots = app.engine_cfg.roots_for_editing();
    let deep_roots = app.engine_cfg.deep_roots_for_editing();
    let mut last_group = "";
    for (idx, row) in rows.iter().enumerate() {
        let group = match row {
            SettingsRow::IdleDays | SettingsRow::ScanDepth | SettingsRow::DetectApps => "Scanning",
            SettingsRow::HideEmpty | SettingsRow::Confirm => "Behaviour",
            SettingsRow::Root(_) | SettingsRow::AddRoot => {
                "Project folders scanned for build output"
            }
            SettingsRow::DeepRoot(_) | SettingsRow::AddDeepRoot => {
                "Deep clean searches (large / old files)"
            }
            SettingsRow::Exclude(_) | SettingsRow::AddExclude => "Never delete (glob patterns)",
        };
        if group != last_group {
            if !items.is_empty() {
                items.push(ListItem::new(Line::raw("")));
            }
            items.push(header(group));
            last_group = group;
        }
        let focused = idx == app.settings_cursor;
        let label = |t: &str| format!("  {t}");
        let line = match row {
            SettingsRow::IdleDays => row_line(
                vec![Span::raw(label("Project idle for at least"))],
                value_span(
                    cleansys_core::engine::config::min_age_label(app.engine_cfg.min_age_days),
                    focused,
                ),
                width,
            ),
            SettingsRow::ScanDepth => row_line(
                vec![Span::raw(label("Scan depth (folders below each root)"))],
                value_span(app.engine_cfg.max_depth.to_string(), focused),
                width,
            ),
            SettingsRow::HideEmpty => row_line(
                vec![Span::raw(label("Hide cleaners with nothing to clean"))],
                switch_span(app.hide_empty),
                width,
            ),
            SettingsRow::DetectApps => row_line(
                vec![Span::raw(label(
                    "Detect installed apps' caches (next start)",
                ))],
                switch_span(app.detect_apps),
                width,
            ),
            SettingsRow::Confirm => row_line(
                vec![Span::raw(label("Ask before cleaning"))],
                switch_span(app.confirmation_mode),
                width,
            ),
            SettingsRow::Root(i) => Line::from(vec![
                Span::raw("  "),
                Span::styled(
                    shorten_left(
                        &roots.get(*i).cloned().unwrap_or_default(),
                        width.saturating_sub(2),
                    ),
                    Style::default().fg(crate::theme::th().foreground),
                ),
            ]),
            SettingsRow::DeepRoot(i) => Line::from(vec![
                Span::raw("  "),
                Span::styled(
                    shorten_left(
                        &deep_roots.get(*i).cloned().unwrap_or_default(),
                        width.saturating_sub(2),
                    ),
                    Style::default().fg(crate::theme::th().foreground),
                ),
            ]),
            SettingsRow::Exclude(i) => Line::from(vec![
                Span::raw("  "),
                Span::styled(
                    shorten_left(
                        &app.engine_cfg.exclude.get(*i).cloned().unwrap_or_default(),
                        width.saturating_sub(2),
                    ),
                    Style::default().fg(crate::theme::th().foreground),
                ),
            ]),
            SettingsRow::AddRoot | SettingsRow::AddDeepRoot | SettingsRow::AddExclude => {
                let kind = if *row == SettingsRow::AddRoot {
                    InputKind::Root
                } else if *row == SettingsRow::AddDeepRoot {
                    InputKind::DeepRoot
                } else {
                    InputKind::Exclude
                };
                match &app.settings_input {
                    Some(inp) if inp.kind == kind => Line::from(vec![
                        Span::styled("  ＋ ", Style::default().fg(crate::theme::th().success)),
                        Span::styled(
                            format!("{}▏", shorten_left(&inp.text, width.saturating_sub(6))),
                            Style::default().fg(crate::theme::th().foreground),
                        ),
                    ]),
                    _ => Line::from(Span::styled(
                        if kind == InputKind::Exclude {
                            "  ＋ Add a pattern…"
                        } else {
                            "  ＋ Add a folder…"
                        },
                        Style::default().fg(crate::theme::th().success),
                    )),
                }
            }
        };
        display_of.push(items.len());
        items.push(ListItem::new(line));
    }
    app.list_info_state
        .select(display_of.get(app.settings_cursor).copied());
    let list = List::new(items)
        .highlight_style(
            Style::default()
                .add_modifier(Modifier::BOLD)
                .bg(crate::theme::th().muted),
        )
        .highlight_symbol("> ");
    f.render_stateful_widget(list, area, &mut app.list_info_state);
}

pub(super) fn render_about_tab(f: &mut Frame, app: &mut App, area: Rect) {
    let width = (area.width as usize).saturating_sub(2);
    let rows = cleansys_core::appinfo::about_rows();
    let mut items: Vec<ListItem> = Vec::new();
    items.push(ListItem::new(Line::from(vec![Span::styled(
        format!("  {}", cleansys_core::appinfo::title()),
        Style::default()
            .fg(crate::theme::th().accent)
            .add_modifier(Modifier::BOLD),
    )])));
    items.push(ListItem::new(Line::from(Span::styled(
        format!("  {}", cleansys_core::appinfo::TAGLINE),
        Style::default().fg(crate::theme::th().secondary),
    ))));
    items.push(ListItem::new(Line::raw("")));
    let first_row = items.len();
    for (label, value) in &rows {
        let is_link = cleansys_core::appinfo::is_link(value);
        let style = if is_link {
            Style::default()
                .fg(crate::theme::th().accent)
                .add_modifier(Modifier::UNDERLINED)
        } else {
            Style::default().fg(crate::theme::th().foreground)
        };
        let room = width.saturating_sub(18);
        let shown = shorten_left(value, room);
        items.push(ListItem::new(Line::from(vec![
            Span::styled(
                format!("  {label:<14}"),
                Style::default().fg(crate::theme::th().muted),
            ),
            Span::styled(shown, style),
        ])));
    }
    app.list_info_state.select(Some(
        first_row + app.about_cursor.min(rows.len().saturating_sub(1)),
    ));
    let list = List::new(items)
        .highlight_style(
            Style::default()
                .add_modifier(Modifier::BOLD)
                .bg(crate::theme::th().muted),
        )
        .highlight_symbol("> ");
    f.render_stateful_widget(list, area, &mut app.list_info_state);
}

/// The theme picker popup: "System" plus every preset, with a colour swatch each.
pub(super) fn render_theme_picker(f: &mut Frame, app: &App, area: Rect) {
    use ratatui::widgets::ListState;
    let t = std::sync::Arc::clone(&app.theme);
    let h = area.height.saturating_sub(4).clamp(8, 24);
    let w = 44.min(area.width);
    let popup = Rect::new(
        area.x + area.width.saturating_sub(w) / 2,
        area.y + area.height.saturating_sub(h) / 2,
        w,
        h.min(area.height),
    );
    clear_popup(f, popup);

    let items: Vec<ListItem> = (0..crate::theme::picker_len())
        .map(|i| {
            let swatch = |c: Color| Span::styled("■", Style::default().fg(c));
            // "System" previews the theme it currently resolves to.
            let preview = if i == 0 {
                crate::theme::by_index(crate::theme::index_of_core(
                    cleansys_core::current_system_theme_index(),
                ))
            } else {
                crate::theme::by_index(i - 1)
            };
            let active = i == app.picker_index();
            ListItem::new(Line::from(vec![
                swatch(preview.accent),
                swatch(preview.success),
                swatch(preview.warning),
                Span::raw(" "),
                Span::styled(
                    crate::theme::picker_name(i),
                    if active {
                        Style::default().fg(t.accent).add_modifier(Modifier::BOLD)
                    } else {
                        Style::default().fg(t.foreground)
                    },
                ),
            ]))
        })
        .collect();

    let block = Block::default()
        .title(Span::styled(
            format!(
                " Theme · {}/{} ",
                app.picker_index() + 1,
                crate::theme::picker_len()
            ),
            Style::default().fg(t.accent).add_modifier(Modifier::BOLD),
        ))
        .title_bottom(Span::styled(
            " ↑/↓ preview · Esc/Enter close ",
            Style::default().fg(t.muted),
        ))
        .borders(Borders::ALL)
        .border_style(Style::default().fg(t.accent))
        .style(
            Style::default()
                .bg(crate::theme::popup_bg(&t))
                .fg(crate::theme::popup_fg(&t)),
        );
    let list = List::new(items)
        .block(block)
        .highlight_style(
            Style::default()
                .bg(t.selection_bg)
                .add_modifier(Modifier::BOLD),
        )
        .highlight_symbol("▶ ");
    let mut state = ListState::default().with_selected(Some(app.picker_index()));
    f.render_stateful_widget(list, popup, &mut state);
}

#[cfg(test)]
mod popup_tests {
    use super::*;

    #[test]
    fn dialogs_stay_narrow_on_wide_terminals() {
        let wide = Rect::new(0, 0, 300, 60);
        assert!(centered_popup(wide, 82, 88).width <= MAX_POPUP_WIDTH);
        let small = Rect::new(0, 0, 60, 20);
        assert!(centered_popup(small, 82, 88).width <= 60);
    }

    #[test]
    fn dialogs_paint_an_opaque_background() {
        use ratatui::{Terminal, backend::TestBackend};
        let mut t = Terminal::new(TestBackend::new(20, 6)).unwrap();
        t.draw(|f| clear_popup(f, Rect::new(2, 1, 10, 3))).unwrap();
        let bg = crate::theme::popup_bg(&crate::theme::th());
        assert_eq!(t.backend().buffer()[(3, 2)].bg, bg);
        assert_ne!(bg, Color::Reset, "a dialog is never see-through");
    }

    #[test]
    fn popup_colours_are_solid_even_for_themes_that_keep_the_terminal_background() {
        let mut t = tui_nuances::Theme {
            background: None,
            surface: None,
            foreground: Color::Reset,
            ..tui_nuances::Theme::default()
        };
        assert_ne!(crate::theme::popup_bg(&t), Color::Reset);
        assert_ne!(
            crate::theme::popup_fg(&t),
            Color::Reset,
            "readable on the solid background"
        );
        t.background = Some(Color::Rgb(1, 2, 3));
        assert_eq!(
            crate::theme::popup_bg(&t),
            Color::Rgb(1, 2, 3),
            "the theme's own wins"
        );
    }
}
