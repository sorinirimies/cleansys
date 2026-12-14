//! Modal dialogs: sudo password, run confirmation, Administrator notice, preview,
//! the Overview (dashboard), the disk usage browser and the fleet's machines.

use cleansys_core::format_size;
use iced::widget::{Space, button, column, container, row, rule, scrollable, text, text_input};
use iced::{Alignment, Color, Element, Length};

use super::widgets::{
    action_button_style, clean_button_style, icon, modal_backdrop, surface_style,
};
use crate::icons;
use crate::message::Message;
use crate::state::CleanSysGui;
use crate::theme::ThemeColors;

pub(super) fn password_dialog<'a>(state: &'a CleanSysGui, c: &ThemeColors) -> Element<'a, Message> {
    let c = *c;
    let mut content = column![
        row![
            icon(icons::EXCLAMATION_TRIANGLE, c.accent),
            text("Authentication required")
                .size(22)
                .color(c.text_primary),
        ]
        .spacing(10)
        .align_y(Alignment::Center),
        text("System cleaners require root privileges. Enter your password to continue:")
            .size(14)
            .color(c.text_secondary),
        text_input("Password", &state.password_input)
            .secure(true)
            .on_input(Message::PasswordChanged)
            .on_submit(Message::PasswordSubmit)
            .padding(10),
    ]
    .spacing(14)
    .padding(28)
    .width(Length::Fill);

    if let Some(err) = &state.password_error {
        content = content.push(text(format!("❌ {err}")).size(13).color(c.red));
    }

    content = content.push(
        row![
            button(text("Authenticate"))
                .padding([8, 16])
                .style(clean_button_style(c))
                .on_press(Message::PasswordSubmit),
            button(text("Cancel"))
                .padding([8, 16])
                .style(action_button_style(c))
                .on_press(Message::PasswordCancel),
        ]
        .spacing(12),
    );

    let card = container(content).padding(8).style(surface_style(c));

    container(card)
        .width(Length::Fill)
        .height(Length::Fill)
        .center_x(Length::Fill)
        .center_y(Length::Fill)
        .style(move |_theme: &iced::Theme| container::Style {
            background: Some(c.bg.into()),
            text_color: Some(c.text_primary),
            ..Default::default()
        })
        .into()
}

pub(super) fn confirm_run_dialog<'a>(
    state: &'a CleanSysGui,
    c: &ThemeColors,
) -> Element<'a, Message> {
    let c = *c;
    let selected = state.selected_indices();
    let total_selected = selected.len();
    let needs_root = state.selection_needs_root();

    let mut names: Vec<Element<'a, Message>> = selected
        .iter()
        .filter_map(|(ci, ii)| {
            state
                .categories
                .get(*ci)
                .and_then(|c| c.items.get(*ii))
                .map(|item| {
                    let suffix = if item.requires_root { " (root)" } else { "" };
                    text(format!("  \u{2022} {}{}", item.name, suffix))
                        .size(13)
                        .color(c_text(&c, item.requires_root))
                        .into()
                })
        })
        .collect();
    if names.len() > 10 {
        let remaining = names.len() - 9;
        names.truncate(9);
        names.push(
            text(format!("  \u{2026} and {remaining} more"))
                .size(13)
                .color(c.muted)
                .into(),
        );
    }

    let mut content = column![
        row![
            icon(icons::EXCLAMATION_TRIANGLE, c.accent),
            text("Confirm cleaning").size(22).color(c.text_primary),
        ]
        .spacing(10)
        .align_y(Alignment::Center),
        text(format!(
            "This will permanently delete files for {total_selected} selected cleaner(s):"
        ))
        .size(14)
        .color(c.text_secondary),
        column(names).spacing(2),
    ]
    .spacing(12)
    .padding(28)
    .width(Length::Fill);

    if needs_root {
        content = content.push(
            text("Some of these require root/Administrator privileges.")
                .size(12)
                .color(c.accent),
        );
    }

    content = content.push(
        row![
            button(text("Run now"))
                .padding([8, 16])
                .style(clean_button_style(c))
                .on_press(Message::ConfirmRun),
            button(text("Cancel"))
                .padding([8, 16])
                .style(action_button_style(c))
                .on_press(Message::CancelRunRequest),
        ]
        .spacing(12),
    );

    let card = container(content).padding(8).style(surface_style(c));
    modal_backdrop(card.into(), c)
}

/// Pick a text colour: accent for root-requiring items, primary otherwise.
pub(super) fn c_text(c: &ThemeColors, requires_root: bool) -> Color {
    if requires_root {
        c.accent
    } else {
        c.text_primary
    }
}

pub(super) fn admin_notice_dialog<'a>(
    state: &'a CleanSysGui,
    c: &ThemeColors,
) -> Element<'a, Message> {
    let c = *c;
    let _ = state;

    let mut content = column![
        row![
            icon(icons::EXCLAMATION_TRIANGLE, c.accent),
            text("Administrator privileges required")
                .size(20)
                .color(c.text_primary),
        ]
        .spacing(10)
        .align_y(Alignment::Center),
        text(
            "One or more selected cleaners need Administrator privileges. \
             Windows doesn't support entering a password inline the way \
             sudo does \u{2014} relaunch CleanSys as Administrator to continue."
        )
        .size(14)
        .color(c.text_secondary),
    ]
    .spacing(14)
    .padding(28)
    .width(Length::Fill);

    content = content.push(
        row![
            button(text("Relaunch as Administrator"))
                .padding([8, 16])
                .style(clean_button_style(c))
                .on_press(Message::RelaunchAsAdmin),
            button(text("Cancel"))
                .padding([8, 16])
                .style(action_button_style(c))
                .on_press(Message::AdminNoticeAcknowledged),
        ]
        .spacing(12),
    );

    let card = container(content).padding(8).style(surface_style(c));
    modal_backdrop(card.into(), c)
}

pub(super) fn preview_dialog<'a>(state: &'a CleanSysGui, c: &ThemeColors) -> Element<'a, Message> {
    let c = *c;

    let total: u64 = state
        .preview_results
        .iter()
        .map(|(_, r)| r.total_bytes)
        .sum();
    let total_items: usize = state
        .preview_results
        .iter()
        .map(|(_, r)| r.item_count())
        .sum();

    let mut rows: Vec<Element<'a, Message>> = Vec::new();
    for (name, result) in &state.preview_results {
        rows.push(
            text(format!(
                "{name} \u{2014} {} across {} item(s)",
                format_size(result.total_bytes),
                result.item_count()
            ))
            .size(13)
            .color(c.text_primary)
            .into(),
        );
        for item in result.items.iter().take(3) {
            rows.push(
                text(format!(
                    "    \u{2022} {} ({})",
                    item.path_str(),
                    format_size(item.size)
                ))
                .size(11)
                .color(c.text_secondary)
                .into(),
            );
        }
        if result.items.len() > 3 {
            rows.push(
                text(format!("    \u{2026} and {} more", result.items.len() - 3))
                    .size(11)
                    .color(c.muted)
                    .into(),
            );
        }
    }

    if rows.is_empty() {
        rows.push(
            text("Nothing to clean \u{2014} all selected cleaners are already empty.")
                .size(13)
                .color(c.muted)
                .into(),
        );
    }

    let content = column![
        row![
            icon(icons::CHECK_CIRCLE_FILL, c.green),
            text("Preview").size(22).color(c.text_primary),
        ]
        .spacing(10)
        .align_y(Alignment::Center),
        text(format!(
            "Would free {} across {total_items} item(s). Nothing has been deleted.",
            format_size(total)
        ))
        .size(14)
        .color(c.text_secondary),
        rule::horizontal(1),
        scrollable(column(rows).spacing(4)).height(Length::Fixed(280.0)),
        row![
            button(text("Close"))
                .padding([8, 16])
                .style(action_button_style(c))
                .on_press(Message::ClosePreview),
        ],
    ]
    .spacing(12)
    .padding(28)
    .width(Length::Fill);

    let card = container(content).padding(8).style(surface_style(c));
    modal_backdrop(card.into(), c)
}

/// The dashboard: disk use and the shared core [`cleansys_core::Overview`] of the last scan
/// (per category, per risk, the biggest cleaners) — the TUI's `D`, the web's `/dashboard`.
pub(super) fn overview_dialog<'a>(state: &'a CleanSysGui, c: &ThemeColors) -> Element<'a, Message> {
    let c = *c;
    let o = cleansys_core::Overview::new(&state.categories, &state.board);
    let bar = |label: String, bytes: u64, of: u64, color: Color| -> Element<'a, Message> {
        let frac = if of == 0 {
            0.0
        } else {
            (bytes as f64 / of as f64) as f32
        };
        row![
            text(label).size(13).color(color).width(Length::Fill),
            iced::widget::progress_bar(0.0..=1.0, frac.clamp(0.0, 1.0))
                .length(Length::Fixed(160.0))
                .girth(Length::Fixed(8.0)),
            text(format_size(bytes))
                .size(12)
                .color(c.text_secondary)
                .width(Length::Fixed(90.0)),
        ]
        .spacing(10)
        .align_y(Alignment::Center)
        .into()
    };
    let mut body: Vec<Element<'a, Message>> = Vec::new();
    if let Some(d) = cleansys_core::utils::disk_usage() {
        body.push(text("Disk").size(16).color(c.text_primary).into());
        body.push(bar(
            format!(
                "{} of {} used · {} free",
                format_size(d.used()),
                format_size(d.total),
                format_size(d.free)
            ),
            d.used(),
            d.total,
            c.text_primary,
        ));
        body.push(bar(
            "Reclaimable (of used)".to_string(),
            o.total,
            d.used(),
            c.accent,
        ));
    }
    if o.is_empty() {
        body.push(
            text(if state.board.is_scanning() {
                "Measuring what every cleaner can free…"
            } else {
                "Nothing to clean right now — the system is tidy."
            })
            .size(13)
            .color(c.muted)
            .into(),
        );
    } else {
        let max_cat = o.by_category.first().map_or(1, |(_, b)| *b);
        body.push(
            text("Reclaimable by category")
                .size(16)
                .color(c.text_primary)
                .into(),
        );
        for (name, b) in &o.by_category {
            body.push(bar(name.clone(), *b, max_cat, c.text_primary));
        }
        body.push(text("By risk").size(16).color(c.text_primary).into());
        let colors = [c.green, c.accent, c.red];
        for (i, b) in o.by_risk.iter().enumerate() {
            body.push(bar(
                cleansys_core::RISK_NAMES[i].to_string(),
                *b,
                o.total,
                colors[i],
            ));
        }
        let max_top = o.top.first().map_or(1, |(_, b)| *b);
        body.push(
            text("Biggest cleaners")
                .size(16)
                .color(c.text_primary)
                .into(),
        );
        for (name, b) in &o.top {
            body.push(bar(name.clone(), *b, max_top, c.text_primary));
        }
    }
    let content = column![
        row![
            text("📊 Overview").size(22).color(c.text_primary),
            Space::new().width(Length::Fill),
            text(format!("{} reclaimable", format_size(o.total)))
                .size(14)
                .color(c.accent),
        ]
        .align_y(Alignment::Center),
        rule::horizontal(1),
        scrollable(column(body).spacing(8)).height(Length::Fixed(380.0)),
        row![
            button(text("Close"))
                .padding([8, 16])
                .style(action_button_style(c))
                .on_press(Message::CloseOverview),
        ],
    ]
    .spacing(12)
    .padding(28)
    .width(Length::Fill);
    let card = container(content).padding(8).style(surface_style(c));
    modal_backdrop(card.into(), c)
}

/// "Where did my disk go?": the shared core disk usage browser as a dialog — the same
/// view as the TUI's `U` and the web UI's `/usage`.
pub(super) fn usage_dialog<'a>(state: &'a CleanSysGui, c: &ThemeColors) -> Element<'a, Message> {
    use cleansys_core::engine::trash::{Mode, TRASH_SUPPORTED};
    let c = *c;
    let Some(b) = state.usage.as_ref() else {
        return Space::new().into();
    };
    let total = b.node.as_ref().map_or(0, |n| n.bytes).max(1);
    let head = format!(
        "{}  {}",
        b.node
            .as_ref()
            .map_or_else(|| "measuring…".to_string(), |n| format_size(n.bytes)),
        b.path.display()
    );

    let mut rows: Vec<Element<'a, Message>> = Vec::new();
    if b.loading() {
        rows.push(
            text("Measuring this folder (it can take a moment on big drives)…")
                .size(13)
                .color(c.muted)
                .into(),
        );
    } else if b.children().is_empty() {
        rows.push(
            text("Empty (or unreadable).")
                .size(13)
                .color(c.muted)
                .into(),
        );
    }
    for (i, n) in b.children().iter().enumerate() {
        let name = n.path.file_name().map_or_else(
            || n.path.display().to_string(),
            |f| f.to_string_lossy().into_owned(),
        );
        let pct = (n.bytes as f64 / total as f64) as f32;
        let label = text(if n.is_dir {
            format!("📁 {name}/")
        } else {
            format!("📄 {name}")
        })
        .size(13)
        .color(if n.is_dir { c.accent } else { c.text_primary });
        let name_el: Element<'a, Message> = if n.is_dir {
            button(label)
                .padding(0)
                .style(button::text)
                .on_press(Message::UsageOpen(i))
                .into()
        } else {
            label.into()
        };
        let line = row![
            text(format_size(n.bytes))
                .size(12)
                .color(c.text_secondary)
                .width(Length::Fixed(80.0)),
            iced::widget::progress_bar(0.0..=1.0, pct)
                .length(Length::Fixed(110.0))
                .girth(Length::Fixed(8.0)),
            text(format!("{:>3.0}%", pct * 100.0))
                .size(11)
                .color(c.muted)
                .width(Length::Fixed(40.0)),
            container(name_el).width(Length::Fill),
            button(text("🗑").size(12))
                .padding([2, 8])
                .style(action_button_style(c))
                .on_press_maybe((!state.usage_deleting).then_some(Message::UsageDelete(i))),
        ]
        .spacing(8)
        .align_y(Alignment::Center);
        // The keyboard cursor (↑/↓, ↩ opens, ⌦ deletes).
        let here = i == b.cursor;
        rows.push(
            container(line)
                .padding([2, 6])
                .style(move |_t: &iced::Theme| container::Style {
                    background: here.then(|| c.surface_highlight.into()),
                    border: iced::Border {
                        color: if here { c.accent } else { Color::TRANSPARENT },
                        width: 1.0,
                        radius: 4.0.into(),
                    },
                    ..Default::default()
                })
                .into(),
        );
    }
    if let Some(n) = b.node.as_ref().filter(|n| n.hidden > 0) {
        rows.push(
            text(format!("… {} in smaller entries", format_size(n.hidden)))
                .size(12)
                .color(c.muted)
                .into(),
        );
    }

    let mut content = column![
        row![
            text("💽 Disk usage").size(22).color(c.text_primary),
            Space::new().width(Length::Fill),
            button(text("↑ Up"))
                .padding([6, 12])
                .style(action_button_style(c))
                .on_press_maybe(b.path.parent().is_some().then_some(Message::UsageUp)),
            button(text("⟳ Home"))
                .padding([6, 12])
                .style(action_button_style(c))
                .on_press(Message::UsageRestart),
        ]
        .spacing(8)
        .align_y(Alignment::Center),
        text(if b.measuring() && !b.loading() {
            format!("{head}  · refining…")
        } else {
            head
        })
        .size(13)
        .color(c.text_secondary),
    ]
    .spacing(12)
    .padding(28)
    .width(Length::Fill);

    if let Some(p) = &b.pending {
        let permanent = p.mode == Mode::Permanent;
        let mut confirm = column![
            text(if permanent {
                "Delete permanently?"
            } else {
                "Move to trash?"
            })
            .size(16)
            .color(if permanent { c.red } else { c.accent }),
            text(p.path.display().to_string())
                .size(13)
                .color(c.text_primary),
            text(format!(
                "{} · {}",
                format_size(p.bytes),
                if p.is_dir {
                    "folder and everything in it"
                } else {
                    "file"
                }
            ))
            .size(12)
            .color(c.text_secondary),
        ]
        .spacing(6);
        if let Some(w) = p.warning {
            confirm = confirm.push(text(w).size(12).color(c.accent));
        }
        let mut buttons = row![
            button(text(if permanent { "Delete" } else { "Move to trash" }))
                .padding([6, 14])
                .style(clean_button_style(c))
                .on_press(Message::UsageConfirm),
        ]
        .spacing(10);
        if TRASH_SUPPORTED {
            buttons = buttons.push(
                button(text(if permanent {
                    "Use the trash"
                } else {
                    "Delete permanently"
                }))
                .padding([6, 14])
                .style(action_button_style(c))
                .on_press(Message::UsageTogglePermanent),
            );
        }
        buttons = buttons.push(
            button(text("Cancel"))
                .padding([6, 14])
                .style(action_button_style(c))
                .on_press(Message::UsageCancel),
        );
        content = content.push(
            container(confirm.push(buttons))
                .padding(12)
                .style(surface_style(c)),
        );
    }
    if state.usage_deleting {
        content = content.push(text("Deleting…").size(13).color(c.muted));
    } else if let Some(m) = &b.message {
        content = content.push(text(m.clone()).size(13).color(c.accent));
    }
    content = content.push(rule::horizontal(1));
    content = content.push(
        scrollable(column(rows).spacing(2))
            .id(super::USAGE_LIST_ID)
            .height(Length::Fixed(340.0)),
    );
    content = content.push(
        text("↑/↓ move · ↩ open · ← up · ⌦ delete · Esc close")
            .size(11)
            .color(c.muted),
    );
    content = content.push(row![
        button(text("Close"))
            .padding([8, 16])
            .style(action_button_style(c))
            .on_press_maybe((!state.usage_deleting).then_some(Message::CloseUsage)),
    ]);

    let card = container(content).padding(8).style(surface_style(c));
    modal_backdrop(card.into(), c)
}

/// Your other machines, live: the shared fleet [`cleansys_fleet::panel::Panel`] as a dialog —
/// the same screen as the TUI's `M` and the web UI's `/machines`.
pub(super) fn machines_dialog<'a>(state: &'a CleanSysGui, c: &ThemeColors) -> Element<'a, Message> {
    let c = *c;
    let Some(p) = state.machines.as_ref() else {
        return Space::new().into();
    };
    let snap = p.snapshot();
    let me = p.me();
    let mut body: Vec<Element<'a, Message>> = Vec::new();
    if let Some(problem) = &p.problem {
        body.push(text("No fleet yet").size(16).color(c.accent).into());
        body.push(text(problem.clone()).size(13).color(c.text_primary).into());
        body.push(
            text("Set it up once: cleansys-fleet identity · trust · setup --broker <host> --machines a,b")
                .size(12)
                .color(c.muted)
                .into(),
        );
    }
    for (i, m) in snap.machines.iter().enumerate() {
        let (dot, color) = match m.state_word() {
            "up" => ("●", c.green),
            "DOWN" => ("○", c.red),
            _ => ("◌", c.muted),
        };
        let here = i == p.cursor;
        let line = row![
            text(dot).size(14).color(color),
            text(m.name.clone())
                .size(14)
                .color(c.text_primary)
                .width(Length::Fixed(130.0)),
            text(m.state_word())
                .size(12)
                .color(color)
                .width(Length::Fixed(46.0)),
            text(m.about(&me))
                .size(12)
                .color(c.muted)
                .width(Length::Fill),
            text(m.status_line()).size(12).color(c.accent),
        ]
        .spacing(10)
        .align_y(Alignment::Center);
        body.push(
            button(
                container(line)
                    .padding([4, 8])
                    .style(move |_t: &iced::Theme| container::Style {
                        background: here.then(|| c.surface_highlight.into()),
                        border: iced::Border {
                            color: if here { c.accent } else { Color::TRANSPARENT },
                            width: 1.0,
                            radius: 4.0.into(),
                        },
                        ..Default::default()
                    }),
            )
            .padding(0)
            .style(button::text)
            .on_press(Message::MachinesSelect(i))
            .into(),
        );
    }
    let (found, freed) = p.totals();
    if p.problem.is_none() {
        body.push(
            text(format!(
                "{} of {} up · {} reclaimable found · {} freed",
                snap.up(),
                snap.machines.len(),
                format_size(found),
                format_size(freed)
            ))
            .size(12)
            .color(c.muted)
            .into(),
        );
    }
    let mut content = column![
        row![
            text("🖧 Machines").size(22).color(c.text_primary),
            Space::new().width(Length::Fill),
            text(format!("{} · as {me}", p.broker()))
                .size(12)
                .color(c.muted),
        ]
        .align_y(Alignment::Center),
        rule::horizontal(1),
    ]
    .spacing(12)
    .padding(28)
    .width(Length::Fill);
    if let Some(m) = &p.message {
        content = content.push(text(m.clone()).size(13).color(c.accent));
    }
    if let Some(pending) = &p.pending {
        content = content.push(
            container(
                column![
                    text("Clean the recommended cleaners?")
                        .size(16)
                        .color(c.red),
                    text(format!("On: {}", pending.machines.join(", ")))
                        .size(13)
                        .color(c.text_primary),
                    text("Safe, user-land cleaners only; this runs on those machines, not here.")
                        .size(12)
                        .color(c.text_secondary),
                    row![
                        button(text("Clean"))
                            .padding([6, 14])
                            .style(clean_button_style(c))
                            .on_press(Message::MachinesConfirm),
                        button(text("Cancel"))
                            .padding([6, 14])
                            .style(action_button_style(c))
                            .on_press(Message::MachinesCancel),
                    ]
                    .spacing(10),
                ]
                .spacing(6),
            )
            .padding(12)
            .style(surface_style(c)),
        );
    }
    content = content.push(scrollable(column(body).spacing(4)).height(Length::Fixed(300.0)));
    let enabled = p.problem.is_none();
    content = content.push(
        row![
            button(text("⟳ Refresh"))
                .padding([8, 14])
                .style(action_button_style(c))
                .on_press_maybe(enabled.then_some(Message::MachinesRefresh)),
            button(text("🔍 Scan all"))
                .padding([8, 14])
                .style(action_button_style(c))
                .on_press_maybe(enabled.then_some(Message::MachinesScan)),
            button(text("🧹 Clean…"))
                .padding([8, 14])
                .style(clean_button_style(c))
                .on_press_maybe(enabled.then_some(Message::MachinesClean)),
            Space::new().width(Length::Fill),
            button(text("Close"))
                .padding([8, 16])
                .style(action_button_style(c))
                .on_press(Message::CloseMachines),
        ]
        .spacing(8),
    );
    let card = container(content).padding(8).style(surface_style(c));
    modal_backdrop(card.into(), c)
}
