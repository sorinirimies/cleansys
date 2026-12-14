//! "Where did my disk go?" browser (`U`): a drill-down size view with proportional bars.
//!
//! Measuring runs on a background thread (read-only, one drive, bounded — see
//! [`cleansys_core::engine::usage`]); ↑/↓ move, Enter/→ open a folder, ←/Backspace go up.

use cleansys_core::engine::config::EngineConfig;
use cleansys_core::engine::trash::{Mode, TRASH_SUPPORTED};
pub use cleansys_core::engine::usage::{Browser as UsageView, PendingDelete};
use cleansys_core::format_size;
use ratatui::{
    Frame,
    layout::Rect,
    style::{Modifier, Style},
    text::{Line, Span},
    widgets::Paragraph,
};

/// Key while the delete confirmation is open: `y`/Enter confirms, `p` toggles permanent,
/// anything else cancels.
pub fn confirm_key(view: &mut UsageView, key: crossterm::event::KeyCode, cfg: &EngineConfig) {
    use crossterm::event::KeyCode;
    if view.pending.is_none() {
        return;
    }
    match key {
        KeyCode::Char('p' | 'P') => view.toggle_permanent(),
        KeyCode::Char('y' | 'Y') | KeyCode::Enter => {
            view.confirm_delete(cfg);
        }
        _ => view.cancel_delete(),
    }
}

pub fn render(f: &mut Frame, view: &UsageView, area: Rect) {
    let inner = crate::charts::popup(
        f,
        area,
        90,
        90,
        " Disk usage ",
        " ↑/↓ move · Enter/→ open · ←/Bksp up · d delete · Esc close ",
    );
    let t = crate::theme::th();
    let w = inner.width as usize;
    let mut lines: Vec<Line> = Vec::new();
    let head = format!(
        "{}  {}{}",
        view.node
            .as_ref()
            .map_or_else(|| "measuring…".to_string(), |n| format_size(n.bytes)),
        view.path.display(),
        // Shown from the parent's numbers while a finer measurement runs.
        if view.measuring() && !view.loading() {
            "  · refining…"
        } else {
            ""
        }
    );
    lines.push(Line::from(Span::styled(
        clip(&head, w),
        Style::default().fg(t.accent).add_modifier(Modifier::BOLD),
    )));
    let Some(node) = &view.node else {
        lines.push(Line::from(Span::styled(
            "Measuring this folder (it can take a moment on big drives)…",
            Style::default().fg(t.muted),
        )));
        f.render_widget(Paragraph::new(lines), inner);
        return;
    };
    if node.children.is_empty() && node.hidden == 0 {
        lines.push(Line::from(Span::styled(
            "Empty (or unreadable).",
            Style::default().fg(t.muted),
        )));
    }
    // Columns: size(10) bar(bar_w) pct(5) name
    let bar_w = (w / 4).clamp(6, 24);
    let name_w = w.saturating_sub(10 + bar_w + 5 + 5);
    let total = node.bytes.max(1);
    let visible = inner.height.saturating_sub(2) as usize;
    let start = view.cursor.saturating_sub(visible.saturating_sub(1));
    for (i, c) in node.children.iter().enumerate().skip(start).take(visible) {
        let frac = c.bytes as f64 / total as f64;
        let filled = ((frac * bar_w as f64).round() as usize).min(bar_w);
        let name = c
            .path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        let name = if c.is_dir { format!("{name}/") } else { name };
        let selected = i == view.cursor;
        let style = if selected {
            Style::default().fg(t.accent).add_modifier(Modifier::BOLD)
        } else {
            Style::default().fg(t.foreground)
        };
        lines.push(Line::from(vec![
            Span::styled(if selected { "▶" } else { " " }, style),
            Span::styled(format!("{:>9} ", format_size(c.bytes)), style),
            Span::styled("█".repeat(filled), Style::default().fg(t.accent)),
            Span::styled("░".repeat(bar_w - filled), Style::default().fg(t.muted)),
            Span::styled(
                format!(" {:>3.0}% ", frac * 100.0),
                Style::default().fg(t.muted),
            ),
            Span::styled(clip(&name, name_w), style),
        ]));
    }
    if node.hidden > 0 {
        lines.push(Line::from(Span::styled(
            format!("  … {} in smaller entries", format_size(node.hidden)),
            Style::default().fg(t.muted),
        )));
    }
    if let Some(m) = &view.message {
        lines.push(Line::from(Span::styled(
            clip(m, w),
            Style::default().fg(t.warning),
        )));
    }
    f.render_widget(Paragraph::new(lines), inner);
    if let Some(p) = &view.pending {
        render_confirm(f, p, area);
    }
}

fn render_confirm(f: &mut Frame, p: &PendingDelete, area: Rect) {
    use ratatui::widgets::BorderType;
    use tui_dialogs::{Dialog, Tone};
    let t = crate::theme::th();
    let permanent = p.mode == Mode::Permanent;
    let mut lines = vec![Line::from(format!(
        "{} · {}",
        format_size(p.bytes),
        if p.is_dir {
            "folder and everything in it"
        } else {
            "file"
        }
    ))];
    if let Some(w) = p.warning {
        lines.push(Line::from(Span::styled(w, Style::default().fg(t.warning))));
    }
    lines.push(Line::raw(""));
    lines.push(Line::from(Span::styled(
        if permanent {
            "Gone for good — this cannot be undone."
        } else {
            "You can restore it from the trash."
        },
        Style::default().fg(if permanent { t.error } else { t.muted }),
    )));
    let mut keys = String::from("y/Enter confirm · any other key cancels");
    if TRASH_SUPPORTED {
        keys.push_str(if permanent {
            " · p: use trash"
        } else {
            " · p: delete permanently"
        });
    }
    let dialog = Dialog::new(if permanent {
        "Delete permanently?"
    } else {
        "Move to trash?"
    })
    .theme(crate::theme::dialog_theme(&t))
    .tone(if permanent {
        Tone::Error
    } else {
        Tone::Warning
    })
    .border_type(BorderType::Rounded)
    .width(tui_dialogs::Size::Fixed(70))
    .message(p.path.display().to_string())
    .message_style(Style::default().add_modifier(Modifier::BOLD))
    .lines(lines)
    .hint(keys)
    .hint_style(Style::default().fg(t.accent))
    .hint_alignment(ratatui::layout::Alignment::Left);
    f.render_widget(&dialog, area);
}

fn clip(s: &str, max: usize) -> String {
    if unicode_width::UnicodeWidthStr::width(s) <= max {
        return s.to_string();
    }
    let mut out = String::new();
    let mut w = 0;
    for c in s.chars() {
        let cw = unicode_width::UnicodeWidthChar::width(c).unwrap_or(0);
        if w + cw + 1 > max {
            break;
        }
        out.push(c);
        w += cw;
    }
    out.push('…');
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn settle(v: &mut UsageView) {
        for _ in 0..1000 {
            v.poll();
            if !v.measuring() {
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        panic!("measuring never finished");
    }

    #[test]
    fn descend_then_ascend_restores_the_parent_and_cursor() {
        let d = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(d.path().join("big")).unwrap();
        std::fs::create_dir_all(d.path().join("small")).unwrap();
        std::fs::write(d.path().join("big/f"), vec![0u8; 2_000_000]).unwrap();
        std::fs::write(d.path().join("small/f"), vec![0u8; 10_000]).unwrap();
        let mut v = UsageView::open(d.path().to_path_buf());
        settle(&mut v);
        assert!(v.node.as_ref().unwrap().children[0].path.ends_with("big"));
        v.move_cursor(1);
        v.descend();
        settle(&mut v);
        assert!(v.path.ends_with("small"));
        v.ascend();
        assert_eq!(v.path, d.path());
        assert_eq!(v.cursor, 1);
        assert!(!v.loading());
    }

    #[test]
    fn delete_needs_confirmation_and_updates_the_numbers() {
        use crossterm::event::KeyCode;
        let d = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(d.path().join("big")).unwrap();
        std::fs::write(d.path().join("big/f"), vec![0u8; 2_000_000]).unwrap();
        std::fs::write(d.path().join("small"), vec![0u8; 50_000]).unwrap();
        let cfg = EngineConfig::default();
        let mut v = UsageView::open(d.path().to_path_buf());
        settle(&mut v);
        let before = v.node.as_ref().unwrap().bytes;
        // cancel: nothing happens
        v.request_delete();
        assert!(v.pending.is_some());
        confirm_key(&mut v, KeyCode::Char('n'), &cfg);
        assert!(v.pending.is_none() && d.path().join("big").exists());
        // permanent (never touch the real trash in a test)
        v.request_delete();
        if TRASH_SUPPORTED {
            confirm_key(&mut v, KeyCode::Char('p'), &cfg);
        }
        assert_eq!(v.pending.as_ref().unwrap().mode, Mode::Permanent);
        confirm_key(&mut v, KeyCode::Char('y'), &cfg);
        assert!(!d.path().join("big").exists());
        let n = v.node.as_ref().unwrap();
        assert_eq!(n.children.len(), 1);
        assert!(n.bytes < before);
        assert!(v.message.as_deref().unwrap().starts_with("Deleted"));
    }

    #[test]
    fn excluded_entries_are_refused() {
        use crossterm::event::KeyCode;
        let d = tempfile::tempdir().unwrap();
        std::fs::write(d.path().join("keep"), vec![0u8; 50_000]).unwrap();
        let cfg = EngineConfig {
            exclude: vec![d.path().join("keep").to_string_lossy().into_owned()],
            ..EngineConfig::default()
        };
        let mut v = UsageView::open(d.path().to_path_buf());
        settle(&mut v);
        v.request_delete();
        if TRASH_SUPPORTED {
            confirm_key(&mut v, KeyCode::Char('p'), &cfg);
        }
        confirm_key(&mut v, KeyCode::Char('y'), &cfg);
        assert!(v.message.as_deref().unwrap().starts_with("Not deleted"));
        assert!(d.path().join("keep").exists());
    }

    /// What `render` puts on a 100x30 screen, as text.
    fn screen(v: &UsageView) -> String {
        use ratatui::{Terminal, backend::TestBackend};
        let mut t = Terminal::new(TestBackend::new(100, 30)).unwrap();
        t.draw(|f| render(f, v, f.area())).unwrap();
        let b = t.backend().buffer();
        (0..30)
            .map(|y| {
                (0..100)
                    .map(|x| b[(x, y)].symbol().to_string())
                    .collect::<String>()
                    + "\n"
            })
            .collect()
    }

    #[test]
    fn every_state_of_the_browser_draws_what_it_says() {
        let d = tempfile::tempdir().unwrap();
        // Measuring: nothing to list yet.
        let mut v = UsageView::open(d.path().to_path_buf());
        let first = screen(&v);
        assert!(
            first.contains("measuring…") || first.contains("Measuring"),
            "{first}"
        );
        settle(&mut v);
        // An empty folder says so.
        assert!(screen(&v).contains("Empty"), "{}", screen(&v));

        // Files, folders and the share of the biggest.
        std::fs::create_dir_all(d.path().join("sub")).unwrap();
        std::fs::write(d.path().join("sub/f"), vec![0u8; 400_000]).unwrap();
        std::fs::write(d.path().join("loose.bin"), vec![0u8; 50_000]).unwrap();
        let mut v = UsageView::open(d.path().to_path_buf());
        settle(&mut v);
        let list = screen(&v);
        assert!(list.contains("sub") && list.contains("loose.bin"), "{list}");

        // Asking to delete: the dialog names the size and how to get it back.
        v.request_delete();
        let ask = screen(&v);
        assert!(ask.contains("trash") || ask.contains("Delete"), "{ask}");
        assert!(ask.contains("any other key cancels"), "{ask}");
        v.toggle_permanent();
        if TRASH_SUPPORTED {
            let perm = screen(&v);
            assert!(
                perm.contains("Delete permanently?") && perm.contains("cannot be undone"),
                "{perm}"
            );
        }
        v.cancel_delete();

        // After a delete the message is on screen (permanent, so the test never uses the real trash).
        v.request_delete();
        v.toggle_permanent();
        if TRASH_SUPPORTED {
            confirm_key(
                &mut v,
                crossterm::event::KeyCode::Char('y'),
                &EngineConfig::default(),
            );
            assert!(screen(&v).contains("Deleted"), "{}", screen(&v));
        }
    }
}
