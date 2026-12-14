//! Small shared widgets and styles: buttons, badges, the modal backdrop and the
//! animated progress ring / bar.

use iced::widget::{Space, button, canvas, container, row, text};
use iced::{Alignment, Color, Element, Length};

use crate::icons;
use crate::message::Message;
use crate::theme::ThemeColors;

// ── Small shared widgets ─────────────────────────────────────────────────────

pub(super) fn mix(a: Color, b: Color, t: f32) -> Color {
    Color {
        r: a.r + (b.r - a.r) * t,
        g: a.g + (b.g - a.g) * t,
        b: a.b + (b.b - a.b) * t,
        a: 1.0,
    }
}

/// Clearly outlined action-bar button: tinted fill, accent border, strong
/// hover/press feedback, visibly dimmed when disabled.
pub(super) fn action_button_style(
    c: ThemeColors,
) -> impl Fn(&iced::Theme, button::Status) -> button::Style {
    move |_t, status| {
        let (bg, border, text) = match status {
            button::Status::Active => (
                mix(c.surface, c.accent, 0.12),
                mix(c.border, c.accent, 0.55),
                c.text_primary,
            ),
            button::Status::Hovered => (mix(c.surface, c.accent, 0.28), c.accent, c.text_primary),
            button::Status::Pressed => (mix(c.surface, c.accent, 0.42), c.accent, c.text_primary),
            button::Status::Disabled => (
                mix(c.surface, c.bg, 0.4),
                mix(c.border, c.bg, 0.4),
                mix(c.muted, c.bg, 0.4),
            ),
        };
        button::Style {
            background: Some(bg.into()),
            text_color: text,
            border: iced::Border {
                color: border,
                width: 1.0,
                radius: 7.0.into(),
            },
            ..Default::default()
        }
    }
}

/// Prominent solid accent button for the main "Clean" action.
pub(super) fn clean_button_style(
    c: ThemeColors,
) -> impl Fn(&iced::Theme, button::Status) -> button::Style {
    move |_t, status| {
        // Pick readable text for the accent fill.
        let lum = 0.299 * c.accent.r + 0.587 * c.accent.g + 0.114 * c.accent.b;
        let on_accent = if lum > 0.6 {
            Color::from_rgb(0.06, 0.07, 0.1)
        } else {
            Color::WHITE
        };
        let (bg, text) = match status {
            button::Status::Active => (c.accent, on_accent),
            button::Status::Hovered => (mix(c.accent, Color::WHITE, 0.18), on_accent),
            button::Status::Pressed => (mix(c.accent, Color::BLACK, 0.2), on_accent),
            button::Status::Disabled => (mix(c.surface, c.accent, 0.2), mix(c.muted, c.bg, 0.3)),
        };
        button::Style {
            background: Some(bg.into()),
            text_color: text,
            border: iced::Border {
                color: if matches!(status, button::Status::Disabled) {
                    mix(c.border, c.bg, 0.4)
                } else {
                    mix(c.accent, Color::WHITE, 0.35)
                },
                width: 1.0,
                radius: 7.0.into(),
            },
            ..Default::default()
        }
    }
}

/// A reusable "elevated surface" container style (cards, panels) tinted by
/// the active theme.
pub(super) fn surface_style(c: ThemeColors) -> impl Fn(&iced::Theme) -> container::Style {
    move |_theme: &iced::Theme| container::Style {
        background: Some(c.surface.into()),
        border: iced::Border {
            color: c.border,
            width: 1.0,
            radius: 8.0.into(),
        },
        ..Default::default()
    }
}

/// The app icon, `side` pixels square.
pub(super) fn brand(side: f32) -> Element<'static, Message> {
    iced::widget::image(crate::window::brand_image())
        .width(Length::Fixed(side))
        .height(Length::Fixed(side))
        .into()
}

pub(super) fn icon(glyph: char, color: Color) -> Element<'static, Message> {
    text(glyph.to_string())
        .font(icons::FONT)
        .size(13)
        .color(color)
        .into()
}

pub(super) fn badge(label: &'static str, color: Color) -> Element<'static, Message> {
    container(text(label).size(11).color(Color::WHITE))
        .padding([3, 8])
        .style(move |_theme: &iced::Theme| container::Style {
            background: Some(color.into()),
            text_color: Some(Color::WHITE),
            border: iced::Border {
                radius: 4.0.into(),
                ..Default::default()
            },
            ..Default::default()
        })
        .into()
}

/// A generic centered modal wrapper: card content on top of a full-window
/// backdrop tinted with the theme's background colour.
pub(super) fn modal_backdrop(card: Element<'_, Message>, c: ThemeColors) -> Element<'_, Message> {
    // The card fills the window up to a comfortable maximum and is centred,
    // so dialogs adapt to narrow windows instead of overflowing.
    container(container(card).width(Length::Fill).max_width(620))
        .padding(16)
        .width(Length::Fill)
        .height(Length::Fill)
        .center_x(Length::Fill)
        .center_y(Length::Fill)
        .style(move |_theme: &iced::Theme| container::Style {
            background: Some(Color::from_rgba(c.bg.r, c.bg.g, c.bg.b, 0.97).into()),
            text_color: Some(c.text_primary),
            ..Default::default()
        })
        .into()
}

// ── Animated progress ─────────────────────────────────────────────────────────

/// A round progress ring: a faint track with an accent arc that turns and breathes, drawn on
/// a canvas. The GUI's counterpart of the web UI's `.spin` and the TUI's braille spinner.
pub(super) struct Ring {
    tick: u32,
    color: Color,
    track: Color,
    stroke: f32,
}

impl canvas::Program<Message> for Ring {
    type State = ();

    fn draw(
        &self,
        _state: &(),
        renderer: &iced::Renderer,
        _theme: &iced::Theme,
        bounds: iced::Rectangle,
        _cursor: iced::mouse::Cursor,
    ) -> Vec<canvas::Geometry> {
        use std::f32::consts::TAU;
        let mut frame = canvas::Frame::new(renderer, bounds.size());
        let center = frame.center();
        let radius = (bounds.width.min(bounds.height) / 2.0 - self.stroke).max(1.0);
        frame.stroke(
            &canvas::Path::circle(center, radius),
            canvas::Stroke::default()
                .with_color(self.track)
                .with_width(self.stroke),
        );
        // One turn per second; the arc grows and shrinks between ~60° and ~240°.
        let (start, sweep) = cleansys_core::anim::ring_arc(self.tick, 20, 40);
        let arc = canvas::Path::new(|b| {
            b.arc(canvas::path::Arc {
                center,
                radius,
                start_angle: iced::Radians(start * TAU),
                end_angle: iced::Radians((start + sweep) * TAU),
            });
        });
        frame.stroke(
            &arc,
            canvas::Stroke::default()
                .with_color(self.color)
                .with_width(self.stroke)
                .with_line_cap(canvas::LineCap::Round),
        );
        vec![frame.into_geometry()]
    }
}

/// A round progress ring of `size` pixels, animated by `tick`.
pub(super) fn ring<'a>(c: &ThemeColors, tick: u32, size: f32) -> Element<'a, Message> {
    canvas(Ring {
        tick,
        color: c.accent,
        track: c.surface_highlight,
        stroke: (size / 7.0).max(1.5),
    })
    .width(Length::Fixed(size))
    .height(Length::Fixed(size))
    .into()
}

/// Ring + label: the text line above a progress bar.
pub(super) fn progress_label<'a>(
    c: &ThemeColors,
    tick: u32,
    label: String,
) -> Element<'a, Message> {
    row![
        ring(c, tick, 16.0),
        text(label).size(13).color(c.text_primary),
    ]
    .spacing(8)
    .align_y(Alignment::Center)
    .into()
}

/// A progress bar whose filled part carries a highlight that sweeps along it — the same
/// look as the TUI's bar and the web's `.progress` (see `cleansys_core::anim`).
///
/// Built from fill-portions only (no canvas, no pixel maths): the filled part and the rest
/// share 1000 portions, and inside the filled part the highlight's offset changes with `tick`.
pub(super) fn animated_bar<'a>(c: &ThemeColors, frac: f32, tick: u32) -> Element<'a, Message> {
    const TOTAL: u16 = 1000;
    const HIGHLIGHT: u16 = 260;
    let c = *c;
    let filled = ((frac.clamp(0.0, 1.0) * f32::from(TOTAL)).round() as u16).min(TOTAL);
    let seg = |portion: u16| Length::FillPortion(portion.max(1));
    let radius = 4.0;

    let filled_part: Element<'a, Message> = if filled == 0 {
        Space::new().into()
    } else {
        let lead = (cleansys_core::anim::sweep(tick, 20) * f32::from(TOTAL - HIGHLIGHT)) as u16;
        let sheen = container(Space::new())
            .width(seg(HIGHLIGHT))
            .height(Length::Fill)
            .style(move |_t: &iced::Theme| container::Style {
                background: Some(Color::from_rgba(1.0, 1.0, 1.0, 0.38).into()),
                border: iced::Border {
                    radius: radius.into(),
                    ..Default::default()
                },
                ..Default::default()
            });
        container(row![
            Space::new().width(seg(lead)),
            sheen,
            Space::new().width(seg(TOTAL - HIGHLIGHT - lead)),
        ])
        .width(seg(filled))
        .height(Length::Fill)
        .style(move |_t: &iced::Theme| container::Style {
            background: Some(c.accent.into()),
            border: iced::Border {
                radius: radius.into(),
                ..Default::default()
            },
            ..Default::default()
        })
        .into()
    };
    let rest: Element<'a, Message> = if filled >= TOTAL {
        Space::new().into()
    } else {
        Space::new().width(seg(TOTAL - filled)).into()
    };
    // A fully empty / full bar has one zero-width side: give it no portion at all.
    let bar = match filled {
        0 => row![Space::new().width(Length::Fill)],
        f if f >= TOTAL => row![filled_part],
        _ => row![filled_part, rest],
    };
    container(bar)
        .width(Length::Fill)
        .height(Length::Fixed(8.0))
        .clip(true)
        .style(move |_t: &iced::Theme| container::Style {
            background: Some(c.surface_highlight.into()),
            border: iced::Border {
                radius: radius.into(),
                ..Default::default()
            },
            ..Default::default()
        })
        .into()
}

/// A pick-list entry pairing a value with its label.
#[derive(Clone, PartialEq, Eq)]
pub(super) struct Choice<T: Clone + PartialEq + Eq> {
    pub(super) value: T,
    pub(super) label: String,
}

impl<T: Clone + PartialEq + Eq> std::fmt::Display for Choice<T> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.label)
    }
}

pub(super) fn choice<T: Clone + PartialEq + Eq>(value: T, label: impl Into<String>) -> Choice<T> {
    Choice {
        value,
        label: label.into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use iced::widget::button;

    fn colors() -> ThemeColors {
        crate::state::CleanSysGui::new().colors()
    }

    const STATUSES: [button::Status; 4] = [
        button::Status::Active,
        button::Status::Hovered,
        button::Status::Pressed,
        button::Status::Disabled,
    ];

    #[test]
    fn mix_blends_each_channel_linearly_between_the_ends() {
        let (a, b) = (
            Color::from_rgb(0.0, 0.2, 1.0),
            Color::from_rgb(1.0, 0.6, 0.0),
        );
        assert_eq!(mix(a, b, 0.0), a);
        assert_eq!(mix(a, b, 1.0), b);
        let m = mix(a, b, 0.5);
        assert!((m.r - 0.5).abs() < 1e-6 && (m.g - 0.4).abs() < 1e-6 && (m.b - 0.5).abs() < 1e-6);
    }

    #[test]
    fn button_styles_differ_by_state_and_a_disabled_button_is_dimmer_than_an_active_one() {
        let c = colors();
        let theme = iced::Theme::Dark;
        let check = |s: Vec<button::Style>| {
            assert!(s.iter().all(|x| x.background.is_some()));
            assert_ne!(s[0].background, s[1].background, "hover is visible");
            assert_ne!(s[1].background, s[2].background, "pressed is visible");
            assert_ne!(s[0].text_color, s[3].text_color, "disabled text is muted");
            assert!(s.iter().all(|x| x.border.width > 0.0));
        };
        let (action, clean) = (action_button_style(c), clean_button_style(c));
        check(STATUSES.iter().map(|st| action(&theme, *st)).collect());
        check(STATUSES.iter().map(|st| clean(&theme, *st)).collect());
        // The clean button's text stays readable on a light *and* a dark accent.
        let mut light = c;
        light.accent = Color::from_rgb(0.95, 0.95, 0.6);
        let dark_text = clean_button_style(light)(&theme, button::Status::Active).text_color;
        assert!(
            dark_text.r < 0.5,
            "dark text on a light accent: {dark_text:?}"
        );
        let mut dark = c;
        dark.accent = Color::from_rgb(0.05, 0.1, 0.3);
        assert_eq!(
            clean_button_style(dark)(&theme, button::Status::Active).text_color,
            Color::WHITE
        );
    }

    #[test]
    fn surfaces_and_widgets_build_for_every_size_and_progress() {
        let c = colors();
        let s = surface_style(c)(&iced::Theme::Dark);
        assert_eq!(s.border.width, 1.0);
        let _ = (brand(24.0), icon('x', c.accent), badge("USER", c.accent));
        let _ = modal_backdrop(text("card").into(), c);
        for tick in [0, 1, 19, 20, u32::MAX] {
            let _ = (
                ring(&c, tick, 16.0),
                progress_label(&c, tick, "Scanning".into()),
            );
            for frac in [-1.0, 0.0, 0.001, 0.5, 1.0, 7.0] {
                let _ = animated_bar(&c, frac, tick);
            }
        }
        let ch = choice(3u8, "three");
        assert_eq!((ch.value, ch.to_string().as_str()), (3, "three"));
    }
}
