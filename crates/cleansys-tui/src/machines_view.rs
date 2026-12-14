//! The "Machines" screen (`M`): every machine of the fleet, live, with scan and clean for all
//! of them. It draws the shared [`Panel`](cleansys_fleet::panel::Panel); the GUI and the web UI draw the same one.

use cleansys_fleet::client::MachineView;
use cleansys_fleet::panel::Panel;
use ratatui::{
    Frame,
    layout::{Constraint, Layout, Rect},
    style::{Modifier, Style},
    text::{Line, Span},
    widgets::{Block, BorderType, Borders, Paragraph, Wrap},
};

use crate::theme::{popup_bg, popup_fg, th};

/// What a key does on this screen. `true`: close the screen.
pub fn handle_key(panel: &mut Panel, key: crossterm::event::KeyCode) -> bool {
    use crossterm::event::KeyCode;
    if panel.pending.is_some() {
        match key {
            KeyCode::Char('y' | 'Y') | KeyCode::Enter => panel.confirm_clean(),
            _ => panel.cancel(),
        }
        return false;
    }
    match key {
        KeyCode::Esc | KeyCode::Char('q' | 'M') => return true,
        KeyCode::Down | KeyCode::Char('j') => panel.move_cursor(1),
        KeyCode::Up | KeyCode::Char('k') => panel.move_cursor(-1),
        KeyCode::Home => panel.move_cursor(i32::MIN / 2),
        KeyCode::End => panel.move_cursor(i32::MAX / 2),
        KeyCode::Char('r') => panel.refresh(),
        KeyCode::Char('S') => panel.scan_all(),
        KeyCode::Char('c' | 'C') => panel.request_clean(),
        _ => {}
    }
    false
}

/// One machine as a line: highlight, state dot, name, what it is, what happened.
fn row(m: &MachineView, me: &str, selected: bool, width: usize) -> Line<'static> {
    let t = th();
    let (dot, color) = match m.state_word() {
        "up" => ("●", t.success),
        "DOWN" => ("○", t.error),
        _ => ("◌", t.muted),
    };
    let about = m.about(me);
    let status = m.status_line();
    let mut spans = vec![
        Span::styled(
            if selected { "▸ " } else { "  " },
            Style::default().fg(t.accent),
        ),
        Span::styled(format!("{dot} "), Style::default().fg(color)),
        Span::styled(
            format!("{:<16}", m.name),
            Style::default().add_modifier(if selected {
                Modifier::BOLD
            } else {
                Modifier::empty()
            }),
        ),
        Span::styled(format!("{:<5}", m.state_word()), Style::default().fg(color)),
    ];
    if !about.is_empty() {
        spans.push(Span::styled(
            format!(" {about}"),
            Style::default().fg(t.muted),
        ));
    }
    if !status.is_empty() {
        spans.push(Span::styled(
            format!("  {status}"),
            Style::default().fg(t.accent),
        ));
    }
    let _ = width;
    Line::from(spans)
}

/// Draw the screen over `area`.
pub fn render(f: &mut Frame, panel: &Panel, area: Rect) {
    let t = th();
    let block = Block::default()
        .title(format!(
            " Machines · {} · as {} ",
            panel.broker(),
            panel.me()
        ))
        .borders(Borders::ALL)
        .border_type(BorderType::Rounded)
        .border_style(Style::default().fg(t.accent))
        .style(Style::default().bg(popup_bg(&t)).fg(popup_fg(&t)));
    crate::render::clear_popup(f, area);
    let inner = block.inner(area);
    f.render_widget(block, area);
    let [body, foot] = Layout::vertical([Constraint::Min(1), Constraint::Length(2)]).areas(inner);

    let snap = panel.snapshot();
    let mut lines: Vec<Line> = Vec::new();
    if let Some(p) = &panel.problem {
        lines.push(Line::styled(
            "No fleet yet",
            Style::default().fg(t.warning).add_modifier(Modifier::BOLD),
        ));
        lines.push(Line::from(""));
        lines.push(Line::from(p.clone()));
        lines.push(Line::from(""));
        lines.push(Line::styled(
            "Set it up once: cleansys-fleet identity · trust · setup --broker <host> --machines a,b",
            Style::default().fg(t.muted),
        ));
    } else {
        for (i, m) in snap.machines.iter().enumerate() {
            lines.push(row(m, &panel.me(), i == panel.cursor, body.width as usize));
        }
        lines.push(Line::from(""));
        let (found, freed) = panel.totals();
        lines.push(Line::styled(
            format!(
                "{} of {} up · {} reclaimable found · {} freed",
                snap.up(),
                snap.machines.len(),
                cleansys_core::format_size(found),
                cleansys_core::format_size(freed)
            ),
            Style::default().fg(t.muted),
        ));
    }
    if let Some(m) = &panel.message {
        lines.push(Line::from(""));
        lines.push(Line::styled(m.clone(), Style::default().fg(t.warning)));
    }
    if let Some(p) = &panel.pending {
        lines.push(Line::from(""));
        lines.push(Line::styled(
            format!(
                "Clean the recommended cleaners on {}?  y: yes   any other key: no",
                p.machines.join(", ")
            ),
            Style::default().fg(t.error).add_modifier(Modifier::BOLD),
        ));
    }
    f.render_widget(Paragraph::new(lines).wrap(Wrap { trim: false }), body);
    f.render_widget(
        Paragraph::new("↑/↓ move · r refresh · S scan all · c clean (asks first) · Esc close")
            .style(Style::default().fg(t.muted)),
        foot,
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use cleansys_fleet::client::{Kind, Outcome};
    use cleansys_fleet::panel::PendingClean;
    use cleansys_fleet::protocol::Machine;
    use crossterm::event::KeyCode;

    fn text(line: &Line<'_>) -> String {
        line.spans.iter().map(|s| s.content.as_ref()).collect()
    }

    fn view() -> MachineView {
        MachineView {
            name: "nas".into(),
            state: cleansys_fleet::client::PeerState::Up,
            info: Some(Machine {
                name: "nas".into(),
                os: "linux".into(),
                version: "1.0.0".into(),
                disk_total: 4_000_000_000,
                disk_free: 1_000_000_000,
                allow_clean: true,
                cleaners: vec!["desk".into()],
                max_risk: "safe".into(),
            }),
            busy: None,
            last: Some((Kind::Clean, Outcome::Denied)),
        }
    }

    #[test]
    fn a_row_shows_the_pointer_state_description_and_last_result() {
        let m = view();
        let on = text(&row(&m, "desk", true, 100));
        assert!(on.starts_with("▸ ● nas"), "{on}");
        assert!(
            on.contains("up") && on.contains("you may clean") && on.contains("does not allow you"),
            "{on}"
        );
        let off = text(&row(&m, "desk", false, 100));
        assert!(off.starts_with("  ● nas"), "{off}");
    }

    #[test]
    fn keys_move_ask_and_confirm_and_only_escape_closes() {
        let mut p = Panel::with_problem("x".into());
        for k in [
            KeyCode::Down,
            KeyCode::Char('j'),
            KeyCode::Up,
            KeyCode::Char('k'),
            KeyCode::Home,
            KeyCode::End,
            KeyCode::Char('r'),
            KeyCode::Char('S'),
            KeyCode::Char('c'),
            KeyCode::Char('z'),
        ] {
            assert!(!handle_key(&mut p, k), "{k:?}");
        }
        for k in [KeyCode::Esc, KeyCode::Char('q'), KeyCode::Char('M')] {
            assert!(handle_key(&mut p, k), "{k:?} closes");
        }
        // While a clean waits for its answer, only y / Enter go ahead; anything else is a no.
        for (key, closes) in [
            (KeyCode::Char('n'), false),
            (KeyCode::Esc, false),
            (KeyCode::Char('y'), false),
            (KeyCode::Enter, false),
        ] {
            p.pending = Some(PendingClean {
                machines: vec!["nas".into()],
            });
            assert_eq!(handle_key(&mut p, key), closes);
            assert!(p.pending.is_none(), "{key:?} settles the question");
        }
    }
}
