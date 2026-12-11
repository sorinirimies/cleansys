//! The automatic-cleaning (schedule) dialog: the list of schedules and the editor.

use cleansys_core::format_size;
use iced::widget::{Space, button, column, container, pick_list, row, rule, scrollable, text};
use iced::{Alignment, Element, Length};

use super::widgets::{
    Choice, action_button_style, choice, clean_button_style, modal_backdrop, surface_style,
};
use crate::message::Message;
use crate::state::CleanSysGui;
use crate::theme::ThemeColors;

/// Dialog for configuring automatic (scheduled) cleaning.
pub(super) fn schedule_dialog<'a>(state: &'a CleanSysGui, c: &ThemeColors) -> Element<'a, Message> {
    if state.schedule_editing {
        schedule_editor(state, c)
    } else {
        schedule_list(state, c)
    }
}

/// The list of schedules: each with Edit, Pause/Resume and Delete.
pub(super) fn schedule_list<'a>(state: &'a CleanSysGui, c: &ThemeColors) -> Element<'a, Message> {
    use cleansys_core::engine::schedule::State;
    let c = *c;
    let mut rows: Vec<Element<'a, Message>> = Vec::new();
    for r in &state.schedule_rows {
        let s = &r.schedule;
        let (dot, col) = match r.state {
            State::Active(_) => ("\u{25CF}", c.green),
            State::Paused => ("\u{23F8}", c.muted),
            State::Missing => ("!", c.accent),
        };
        let last = r.last_run.as_ref().map_or("never run".to_string(), |l| {
            format!(
                "last run {} \u{2014} freed {}",
                l.ago(),
                format_size(l.bytes_freed)
            )
        });
        let armed = state.schedule_confirm_delete.as_deref() == Some(s.id.as_str());
        rows.push(
            container(
                row![
                    text(dot).size(16).color(col),
                    column![
                        text(format!("[{}] {}", s.id, s.describe()))
                            .size(14)
                            .color(c.text_primary),
                        text(format!(
                            "{} \u{00B7} {} \u{00B7} {last}",
                            s.scope_label(),
                            r.state.label()
                        ))
                        .size(11)
                        .color(c.muted),
                    ]
                    .spacing(2)
                    .width(Length::Fill),
                    button(text("Edit"))
                        .padding([6, 12])
                        .style(action_button_style(c))
                        .on_press(Message::ScheduleEdit(s.id.clone())),
                    button(text(if s.enabled { "Pause" } else { "Resume" }))
                        .padding([6, 12])
                        .style(action_button_style(c))
                        .on_press(Message::ScheduleToggle(s.id.clone())),
                    button(text(if armed { "Confirm delete" } else { "Delete" }))
                        .padding([6, 12])
                        .style(action_button_style(c))
                        .on_press(Message::ScheduleDelete(s.id.clone())),
                ]
                .spacing(10)
                .align_y(Alignment::Center),
            )
            .padding(10)
            .style(surface_style(c))
            .into(),
        );
    }
    if rows.is_empty() {
        rows.push(text("No schedules yet.").size(13).color(c.muted).into());
    }
    let buttons = row![
        button(text("New schedule"))
            .padding([8, 16])
            .style(clean_button_style(c))
            .on_press(Message::ScheduleNew),
        Space::new().width(Length::Fill),
        button(text("Close"))
            .padding([8, 16])
            .style(action_button_style(c))
            .on_press(Message::CloseSchedule),
    ]
    .spacing(10);
    let content = column![
        text(format!(
            "\u{23F0} Automatic cleaning \u{2014} {} schedule(s)",
            state.schedule_rows.len()
        ))
        .size(22)
        .color(c.text_primary),
        rule::horizontal(1),
        scrollable(column(rows).spacing(8)).height(Length::Fill),
        text(state.schedule_message.clone())
            .size(12)
            .color(c.accent),
        buttons,
    ]
    .spacing(12)
    .padding(28)
    .width(Length::Fill);
    modal_backdrop(
        container(content).padding(8).style(surface_style(c)).into(),
        c,
    )
}

/// The editor for one schedule.
pub(super) fn schedule_editor<'a>(state: &'a CleanSysGui, c: &ThemeColors) -> Element<'a, Message> {
    use cleansys_core::engine::schedule::{Backend, Frequency, Scope, WEEKDAYS};

    let c = *c;
    let d = &state.schedule_draft;

    let freq_opts = vec![
        choice(Frequency::Minutes, "Every few minutes"),
        choice(Frequency::Hourly, "Hourly"),
        choice(Frequency::Daily, "Daily"),
        choice(Frequency::Weekly, "Weekly"),
        choice(Frequency::Monthly, "Monthly"),
    ];
    let freq_sel = freq_opts.iter().find(|o| o.value == d.frequency).cloned();

    let hour_opts: Vec<_> = (0u8..24).map(|h| choice(h, format!("{h:02}"))).collect();
    let hour_sel = Some(choice(d.hour, format!("{:02}", d.hour)));

    let minute_opts: Vec<_> = cleansys_core::engine::schedule::minute_options(d.minute)
        .into_iter()
        .map(|m| choice(m, format!("{m:02}")))
        .collect();
    let minute_sel = Some(choice(d.minute, format!("{:02}", d.minute)));

    let scope_opts = vec![
        choice(Scope::Recommended, "Recommended — safe caches only"),
        choice(Scope::Extended, "Extended — safe + moderate"),
        choice(
            Scope::Selected,
            "Selected — the cleaners ticked in the list",
        ),
    ];
    let scope_sel = scope_opts.iter().find(|o| o.value == d.scope).cloned();

    let mut form = column![
        row![
            text("Repeat")
                .size(13)
                .color(c.text_secondary)
                .width(Length::Fixed(110.0)),
            pick_list(freq_opts, freq_sel, |o: Choice<Frequency>| {
                Message::ScheduleFrequency(o.value)
            })
            .text_size(13.0)
            .width(Length::Fixed(160.0)),
        ]
        .spacing(10)
        .align_y(Alignment::Center),
    ]
    .spacing(10);

    match d.frequency {
        Frequency::Weekly => {
            let opts: Vec<_> = WEEKDAYS
                .iter()
                .enumerate()
                .map(|(i, n)| choice(i as u8, *n))
                .collect();
            let sel = opts.iter().find(|o| o.value == d.weekday).cloned();
            form = form.push(
                row![
                    text("Weekday")
                        .size(13)
                        .color(c.text_secondary)
                        .width(Length::Fixed(110.0)),
                    pick_list(opts, sel, |o: Choice<u8>| Message::ScheduleWeekday(o.value))
                        .text_size(13.0)
                        .width(Length::Fixed(160.0)),
                ]
                .spacing(10)
                .align_y(Alignment::Center),
            );
        }
        Frequency::Monthly => {
            let opts: Vec<_> = (1u8..=28).map(|n| choice(n, n.to_string())).collect();
            let sel = Some(choice(d.day_of_month, d.day_of_month.to_string()));
            form = form.push(
                row![
                    text("Day of month")
                        .size(13)
                        .color(c.text_secondary)
                        .width(Length::Fixed(110.0)),
                    pick_list(opts, sel, |o: Choice<u8>| Message::ScheduleDayOfMonth(
                        o.value
                    ))
                    .text_size(13.0)
                    .width(Length::Fixed(160.0)),
                ]
                .spacing(10)
                .align_y(Alignment::Center),
            );
        }
        Frequency::Minutes => {
            let opts: Vec<_> =
                cleansys_core::engine::schedule::interval_options(d.interval_minutes)
                    .into_iter()
                    .map(|n| choice(n, format!("{n} min")))
                    .collect();
            let sel = Some(choice(
                d.interval_minutes,
                format!("{} min", d.interval_minutes),
            ));
            form = form.push(
                row![
                    text("Every")
                        .size(13)
                        .color(c.text_secondary)
                        .width(Length::Fixed(110.0)),
                    pick_list(opts, sel, |o: Choice<u8>| Message::ScheduleInterval(
                        o.value
                    ))
                    .text_size(13.0)
                    .width(Length::Fixed(160.0)),
                ]
                .spacing(10)
                .align_y(Alignment::Center),
            );
        }
        Frequency::Hourly | Frequency::Daily => {}
    }

    // Time row: hour+minute (daily and up), minute only (hourly), none (every N minutes).
    let time_row: Option<Element<'a, Message>> = match d.frequency {
        Frequency::Minutes => None,
        Frequency::Hourly => Some(
            row![
                text("Minute past")
                    .size(13)
                    .color(c.text_secondary)
                    .width(Length::Fixed(110.0)),
                pick_list(minute_opts, minute_sel, |o: Choice<u8>| {
                    Message::ScheduleMinute(o.value)
                })
                .text_size(13.0)
                .width(Length::Fixed(80.0)),
            ]
            .spacing(10)
            .align_y(Alignment::Center)
            .into(),
        ),
        _ => Some(
            row![
                text("Time")
                    .size(13)
                    .color(c.text_secondary)
                    .width(Length::Fixed(110.0)),
                pick_list(hour_opts, hour_sel, |o: Choice<u8>| Message::ScheduleHour(
                    o.value
                ))
                .text_size(13.0)
                .width(Length::Fixed(80.0)),
                text(":").size(14).color(c.text_primary),
                pick_list(minute_opts, minute_sel, |o: Choice<u8>| {
                    Message::ScheduleMinute(o.value)
                })
                .text_size(13.0)
                .width(Length::Fixed(80.0)),
            ]
            .spacing(10)
            .align_y(Alignment::Center)
            .into(),
        ),
    };
    if let Some(r) = time_row {
        form = form.push(r);
    }
    form = form.push(
        row![
            text("Cleans")
                .size(13)
                .color(c.text_secondary)
                .width(Length::Fixed(110.0)),
            pick_list(scope_opts, scope_sel, |o: Choice<Scope>| {
                Message::ScheduleScope(o.value)
            })
            .text_size(13.0)
            .width(Length::Fixed(320.0)),
        ]
        .spacing(10)
        .align_y(Alignment::Center),
    );

    if cfg!(all(unix, not(target_os = "macos"))) {
        let opts = vec![
            choice(Backend::Auto, "Auto (systemd timer, else cron)"),
            choice(Backend::Systemd, "systemd user timer"),
            choice(Backend::Cron, "cron (crontab)"),
        ];
        let sel = opts.iter().find(|o| o.value == d.backend).cloned();
        form = form.push(
            row![
                text("Backend")
                    .size(13)
                    .color(c.text_secondary)
                    .width(Length::Fixed(110.0)),
                pick_list(opts, sel, |o: Choice<Backend>| Message::ScheduleBackend(
                    o.value
                ))
                .text_size(13.0)
                .width(Length::Fixed(260.0)),
            ]
            .spacing(10)
            .align_y(Alignment::Center),
        );
    }

    let status_line = match &state.schedule_installed {
        Some(b) => text(format!("Status: ACTIVE via {b} \u{2014} {}", d.describe()))
            .size(13)
            .color(c.green),
        None => text("Status: not scheduled").size(13).color(c.muted),
    };
    let last_run: Element<'a, Message> = match &state.schedule_last_run {
        Some(l) => text(format!(
            "Last run: {} \u{2014} freed {} ({} cleaners{})",
            l.ago(),
            format_size(l.bytes_freed),
            l.cleaners_run,
            if l.scheduled { ", scheduled" } else { "" }
        ))
        .size(12)
        .color(c.text_secondary)
        .into(),
        None => Space::new().height(Length::Fixed(0.0)).into(),
    };

    let buttons = row![
        button(text("Save"))
            .padding([8, 16])
            .style(clean_button_style(c))
            .on_press(Message::ScheduleApply),
        Space::new().width(Length::Fill),
        button(text("Back"))
            .padding([8, 16])
            .style(action_button_style(c))
            .on_press(Message::ScheduleBack),
    ]
    .spacing(10);

    let content = column![
        text(format!(
            "\u{23F0} Schedule [{}]{}",
            d.id,
            if d.enabled { "" } else { " (paused)" }
        ))
        .size(22)
        .color(c.text_primary),
        status_line,
        last_run,
        rule::horizontal(1),
        form,
        rule::horizontal(1),
        text(format!("Will run: {}", d.describe())).size(13).color(c.text_primary),
        text("Unattended runs only touch user-land cleaners, skip apps that are open, and never include caution-risk cleaners unless you picked them.")
            .size(11)
            .color(c.muted),
        text(state.schedule_message.clone()).size(12).color(c.accent),
        buttons,
    ]
    .spacing(12)
    .padding(28)
    .width(Length::Fill);

    let card = container(content).padding(8).style(surface_style(c));
    modal_backdrop(card.into(), c)
}
