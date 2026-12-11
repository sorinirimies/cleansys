//! # cleansys-gui
//!
//! Iced-based desktop GUI for `CleanSys`.
//!
//! Domain logic (cleaners, permission checks, formatting) lives in
//! [`cleansys_core`]; this crate only owns presentation state and rendering.

#![allow(missing_docs)]

/// Message type describing every user interaction and async result.
pub mod message;

/// Application state.
pub mod state;

/// Update (Elm-style) logic.
pub mod update;

/// View (rendering) logic.
pub mod view;

/// Bootstrap icon font glyph constants.
pub mod icons;

/// Theme colour derivation (`ThemeColors::from_core`, custom `iced::Theme`).
pub mod theme;

/// Theme picker widget (`pick_list` of all `cleansys-core` themes).
pub mod theme_selector;

/// macOS: the standard Window menu (Zoom, Move & Resize / tiling).
#[cfg(target_os = "macos")]
pub mod macos;

/// The app's keyboard shortcuts (mirroring the TUI's keys).
pub mod keys;

/// Window presets, resize shortcuts and the remembered size.
pub mod window;

/// Desktop notifications and (Windows-only) elevated relaunch helper.
pub mod platform;

pub use message::Message;
pub use state::CleanSysGui;
pub use update::update;
pub use view::view;

/// Keyboard shortcuts, window resize events and the progress animation tick.
pub fn subscription(state: &CleanSysGui) -> iced::Subscription<Message> {
    use iced::{Event, event, keyboard, window as win};
    let events = event::listen_with(|event, status, _id| match event {
        Event::Keyboard(keyboard::Event::KeyPressed { key, modifiers, .. }) => {
            keys::shortcut(&key, modifiers, status == event::Status::Captured)
        }
        Event::Window(win::Event::Resized(size)) => {
            Some(Message::WindowResized(size.width, size.height))
        }
        _ => None,
    });
    let mut subs = vec![events];
    // The spinner and the bar highlight only tick while something is in progress.
    if state.is_animating() {
        subs.push(iced::Subscription::run(animation_stream));
    }
    // While the activity panel's edge is being dragged, follow the cursor until release.
    if state.log_drag.is_some() {
        subs.push(event::listen_with(|event, _status, _id| match event {
            Event::Mouse(iced::mouse::Event::CursorMoved { position }) => {
                Some(Message::LogDragMoved(position.y))
            }
            Event::Mouse(iced::mouse::Event::ButtonReleased(iced::mouse::Button::Left)) => {
                Some(Message::LogDragEnd)
            }
            _ => None,
        }));
    }
    if state.follow_system {
        subs.push(iced::Subscription::run(system_theme_stream));
    }
    iced::Subscription::batch(subs)
}

/// Emits [`Message::SystemThemeTick`] every few seconds (only subscribed while following the system).
fn system_theme_stream() -> impl iced::futures::Stream<Item = Message> {
    iced::futures::stream::unfold((), |()| async {
        std::thread::sleep(std::time::Duration::from_secs(3));
        Some((Message::SystemThemeTick, ()))
    })
}

/// Interval of the animation tick.
const ANIMATION_STEP: std::time::Duration = std::time::Duration::from_millis(50);

/// Emits [`Message::AnimationTick`] every [`ANIMATION_STEP`]. The blocking sleep is fine:
/// each subscription runs on its own worker.
fn animation_stream() -> impl iced::futures::Stream<Item = Message> {
    iced::futures::stream::unfold((), |()| async {
        std::thread::sleep(ANIMATION_STEP);
        Some((Message::AnimationTick, ()))
    })
}
