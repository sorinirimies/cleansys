//! The Settings / About dialog.

use iced::widget::{
    Space, button, checkbox, column, container, pick_list, row, rule, scrollable, text, text_input,
};
use iced::{Alignment, Element, Length};

use super::widgets::{
    Choice, action_button_style, brand, choice, clean_button_style, modal_backdrop, surface_style,
};
use crate::message::Message;
use crate::state::{CleanSysGui, SettingsTab};
use crate::theme::ThemeColors;
use crate::window::WindowPreset;

// ── Settings / About dialog ───────────────────────────────────────────────────

/// One labelled row of the settings form.
pub(super) fn setting_row<'a>(
    c: &ThemeColors,
    label: &'a str,
    control: impl Into<Element<'a, Message>>,
) -> Element<'a, Message> {
    row![
        text(label)
            .size(13)
            .color(c.text_secondary)
            .width(Length::Fixed(230.0)),
        control.into(),
    ]
    .spacing(10)
    .align_y(Alignment::Center)
    .into()
}

pub(super) fn settings_dialog<'a>(state: &'a CleanSysGui, c: &ThemeColors) -> Element<'a, Message> {
    let c = *c;
    let tab_btn = |label: &'static str, tab: SettingsTab| {
        button(text(label).size(13))
            .padding([6, 14])
            .style(move |t: &iced::Theme, s: button::Status| {
                if state.settings_tab == tab {
                    clean_button_style(c)(t, s)
                } else {
                    action_button_style(c)(t, s)
                }
            })
            .on_press(Message::SettingsTabSelected(tab))
    };
    let tabs = row![
        tab_btn("⚙ Settings", SettingsTab::Settings),
        tab_btn("ℹ About", SettingsTab::About),
        Space::new().width(Length::Fill),
        text(cleansys_core::appinfo::title())
            .size(13)
            .color(c.muted),
    ]
    .spacing(8)
    .align_y(Alignment::Center);

    let body: Element<'a, Message> = match state.settings_tab {
        SettingsTab::Settings => settings_tab_body(state, &c),
        SettingsTab::About => about_tab_body(&c),
    };

    let footer = row![
        text(state.settings_message.clone())
            .size(12)
            .color(c.accent)
            .width(Length::Fill),
        button(text("Close"))
            .padding([8, 16])
            .style(action_button_style(c))
            .on_press(Message::CloseSettings),
    ]
    .spacing(10)
    .align_y(Alignment::Center);

    let content = column![
        tabs,
        rule::horizontal(1),
        scrollable(body).height(Length::Fill),
        rule::horizontal(1),
        footer,
    ]
    .spacing(12)
    .padding(24)
    .width(Length::Fill)
    .height(Length::Fill);

    let card = container(content)
        .padding(8)
        .height(Length::Fill)
        .style(surface_style(c));
    modal_backdrop(card.into(), c)
}

pub(super) fn settings_tab_body<'a>(
    state: &'a CleanSysGui,
    c: &ThemeColors,
) -> Element<'a, Message> {
    let c = *c;
    let cfg = &state.engine_cfg;

    let age_opts: Vec<Choice<u64>> = {
        let mut v: Vec<u64> = cleansys_core::engine::config::MIN_AGE_CHOICES.to_vec();
        if !v.contains(&cfg.min_age_days) {
            v.push(cfg.min_age_days);
            v.sort_unstable();
        }
        v.into_iter()
            .map(|d| choice(d, cleansys_core::engine::config::min_age_label(d)))
            .collect()
    };
    let age_sel = age_opts
        .iter()
        .find(|o| o.value == cfg.min_age_days)
        .cloned();
    let depth_opts: Vec<Choice<usize>> = {
        let mut v: Vec<usize> = cleansys_core::engine::config::MAX_DEPTH_CHOICES.to_vec();
        if !v.contains(&cfg.max_depth) {
            v.push(cfg.max_depth);
            v.sort_unstable();
        }
        v.into_iter().map(|d| choice(d, d.to_string())).collect()
    };
    let depth_sel = depth_opts
        .iter()
        .find(|o| o.value == cfg.max_depth)
        .cloned();

    let heading = |t: &'static str| text(t).size(15).color(c.text_primary);

    // Window: presets, maximise, full screen, and the shortcut cheat sheet.
    let preset_opts: Vec<Choice<WindowPreset>> = WindowPreset::ALL
        .into_iter()
        .map(|p| {
            let (w, h) = p.size();
            choice(p, format!("{} — {w:.0}×{h:.0}", p.label()))
        })
        .collect();
    let preset_sel = WindowPreset::matching(state.window_size)
        .and_then(|p| preset_opts.iter().find(|o| o.value == p).cloned());
    let small = |label: &'static str, msg: Message| {
        button(text(label).size(12))
            .padding([6, 12])
            .style(action_button_style(c))
            .on_press(msg)
    };
    let window_section = column![
        heading("Window"),
        setting_row(
            &c,
            "Size",
            row![
                pick_list(preset_opts, preset_sel, |o: Choice<WindowPreset>| {
                    Message::WindowPreset(o.value)
                })
                .placeholder(format!(
                    "{:.0} × {:.0}",
                    state.window_size.0, state.window_size.1
                ))
                .text_size(13.0)
                .width(Length::Fixed(230.0)),
                small(
                    "Smaller",
                    Message::WindowScale(1.0 / crate::window::GROW_FACTOR)
                ),
                small("Larger", Message::WindowScale(crate::window::GROW_FACTOR)),
            ]
            .spacing(8)
            .align_y(Alignment::Center),
        ),
        setting_row(
            &c,
            "",
            row![
                small("Maximise", Message::ToggleMaximize),
                small(
                    if state.fullscreen {
                        "Leave full screen"
                    } else {
                        "Full screen"
                    },
                    Message::ToggleFullscreen,
                ),
                small("Reset", Message::WindowReset),
            ]
            .spacing(8),
        ),
        text(format!(
            "Shortcuts: {}. The size is remembered for next time.",
            crate::window::shortcut_hint()
        ))
        .size(11)
        .color(c.muted),
    ]
    .spacing(10);

    let keys_section = column(
        crate::keys::cheat_sheet()
            .into_iter()
            .map(|(k, what)| {
                row![
                    text(k).size(12).color(c.accent).width(Length::Fixed(130.0)),
                    text(what).size(12).color(c.text_secondary),
                ]
                .spacing(10)
                .into()
            })
            .collect::<Vec<_>>(),
    )
    .spacing(4);

    let mut col = column![
        window_section,
        heading("Keyboard shortcuts"),
        keys_section,
        heading("Scanning"),
        setting_row(
            &c,
            "Project idle for at least",
            pick_list(age_opts, age_sel, |o: Choice<u64>| Message::SetMinAge(o.value))
                .text_size(13.0)
                .width(Length::Fixed(160.0)),
        ),
        setting_row(
            &c,
            "Scan depth (folders below a root)",
            pick_list(depth_opts, depth_sel, |o: Choice<usize>| Message::SetMaxDepth(
                o.value
            ))
            .text_size(13.0)
            .width(Length::Fixed(100.0)),
        ),
        text("Build output (target/, node_modules, …) is only offered once its project has been untouched this long.")
            .size(11)
            .color(c.muted),
        heading("Behaviour"),
        checkbox(state.hide_empty)
            .label("Hide cleaners with nothing to clean")
            .size(15)
            .text_size(13)
            .on_toggle(|_| Message::ToggleHideEmpty),
        checkbox(state.detect_apps)
            .label("Detect installed apps' caches (applies from the next start)")
            .size(15)
            .text_size(13)
            .on_toggle(|_| Message::ToggleDetectApps),
        checkbox(state.confirm_before_run)
            .label("Ask before cleaning")
            .size(15)
            .text_size(13)
            .on_toggle(|_| Message::ToggleConfirm),
        heading("Project folders scanned for build output"),
    ]
    .spacing(10);

    for (i, root) in cfg.roots_for_editing().into_iter().enumerate() {
        col = col.push(
            row![
                text(root)
                    .size(13)
                    .color(c.text_primary)
                    .width(Length::Fill),
                button(text("Remove").size(12))
                    .padding([4, 10])
                    .style(action_button_style(c))
                    .on_press(Message::RemoveRoot(i)),
            ]
            .spacing(10)
            .align_y(Alignment::Center),
        );
    }
    col = col.push(
        row![
            text_input("Add a folder, e.g. ~/code", &state.new_root)
                .on_input(Message::NewRootChanged)
                .on_submit(Message::AddRoot)
                .padding(6)
                .size(13)
                .width(Length::Fill),
            button(text("Add").size(12))
                .padding([6, 14])
                .style(clean_button_style(c))
                .on_press(Message::AddRoot),
        ]
        .spacing(10)
        .align_y(Alignment::Center),
    );

    col = col.push(heading(
        "Deep clean searches (large / old / duplicate files)",
    ));
    col = col.push(
        text("Your home folder unless you list folders here — add another drive to include it.")
            .size(11)
            .color(c.muted),
    );
    for (i, root) in cfg.deep_roots_for_editing().into_iter().enumerate() {
        col = col.push(
            row![
                text(root)
                    .size(13)
                    .color(c.text_primary)
                    .width(Length::Fill),
                button(text("Remove").size(12))
                    .padding([4, 10])
                    .style(action_button_style(c))
                    .on_press(Message::RemoveDeepRoot(i)),
            ]
            .spacing(10)
            .align_y(Alignment::Center),
        );
    }
    col = col.push(
        row![
            text_input("Add a folder, e.g. /mnt/data", &state.new_deep_root)
                .on_input(Message::NewDeepRootChanged)
                .on_submit(Message::AddDeepRoot)
                .padding(6)
                .size(13)
                .width(Length::Fill),
            button(text("Add").size(12))
                .padding([6, 14])
                .style(clean_button_style(c))
                .on_press(Message::AddDeepRoot),
        ]
        .spacing(10)
        .align_y(Alignment::Center),
    );

    col = col.push(heading("Never delete (glob patterns)"));
    for (i, pat) in cfg.exclude.iter().enumerate() {
        col = col.push(
            row![
                text(pat.clone())
                    .size(13)
                    .color(c.text_primary)
                    .width(Length::Fill),
                button(text("Remove").size(12))
                    .padding([4, 10])
                    .style(action_button_style(c))
                    .on_press(Message::RemoveExclude(i)),
            ]
            .spacing(10)
            .align_y(Alignment::Center),
        );
    }
    col = col.push(
        row![
            text_input(
                "Add a path or pattern, e.g. ~/work/keep/**",
                &state.new_exclude
            )
            .on_input(Message::NewExcludeChanged)
            .on_submit(Message::AddExclude)
            .padding(6)
            .size(13)
            .width(Length::Fill),
            button(text("Add").size(12))
                .padding([6, 14])
                .style(clean_button_style(c))
                .on_press(Message::AddExclude),
        ]
        .spacing(10)
        .align_y(Alignment::Center),
    );
    col.padding(iced::Padding {
        right: 12.0,
        ..Default::default()
    })
    .into()
}

pub(super) fn about_tab_body<'a>(c: &ThemeColors) -> Element<'a, Message> {
    let c = *c;
    let mut col = column![
        row![
            brand(56.0),
            text(cleansys_core::appinfo::title())
                .size(26)
                .color(c.text_primary),
        ]
        .spacing(14)
        .align_y(Alignment::Center),
        text(cleansys_core::appinfo::TAGLINE)
            .size(13)
            .color(c.muted),
    ]
    .spacing(6);
    col = col.push(Space::new().height(Length::Fixed(8.0)));
    for (label, value) in cleansys_core::appinfo::about_rows() {
        let control: Element<'a, Message> = if cleansys_core::appinfo::is_link(&value) {
            button(text(value.clone()).size(13))
                .padding([2, 8])
                .style(button::text)
                .on_press(Message::OpenUrl(value))
                .into()
        } else {
            text(value).size(13).color(c.text_primary).into()
        };
        col = col.push(
            row![
                text(label)
                    .size(13)
                    .color(c.text_secondary)
                    .width(Length::Fixed(120.0)),
                control,
            ]
            .spacing(10)
            .align_y(Alignment::Center),
        );
    }
    col.into()
}
