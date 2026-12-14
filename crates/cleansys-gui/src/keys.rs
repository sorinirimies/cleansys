//! Keyboard shortcuts of the app (the window ones live in [`crate::window::shortcut`]).
//!
//! They mirror the TUI's keys with `⌘` (macOS) / `Ctrl` (elsewhere) in front, so typing
//! in the search box never triggers one:
//!
//! | keys | action | TUI |
//! |---|---|---|
//! | `⌘F` | focus the search box | `/` |
//! | `⌘R` · `⌘.` | scan · stop the scan | `S` · `Esc` |
//! | `⌘⇧R` | tick the recommended cleaners | `r` |
//! | `⌘P` | preview | `d` |
//! | `⌘↩` | clean (asks first) | `Enter` |
//! | `⌘D` · `⌘U` · `⌘M` · `⌘K` | Overview · Disk usage · Machines · Schedule | `D` · `U` · `M` · `C` |
//! | `⌘L` | activity log | `L` |
//! | `⌘,` · `⌘I` · `⌘/` | Settings (lists these shortcuts) · About · Settings | `o` · `i` · `?` |
//! | `Esc` | close the top dialog, else stop the scan, else clear the search | `Esc` |
//!
//! In the disk usage browser: `↑/↓` move, `↩`/`→` open, `←`/`⌫` up, `⌦` delete (asks),
//! then `↩`/`y` confirm, `p` trash ↔ permanent, `n`/`Esc` cancel.

use iced::keyboard::{Key, Modifiers, key::Named};

use crate::message::Message;
use crate::state::SettingsTab;

/// A key for the disk usage browser (ignored when it is closed).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UsageKey {
    Up,
    Down,
    /// Open the highlighted folder, or confirm a pending delete.
    Enter,
    Back,
    Delete,
    /// Confirm a pending delete.
    Yes,
    /// Cancel a pending delete.
    No,
    /// Trash ↔ permanent for a pending delete.
    TogglePermanent,
}

/// Map a key press to an app action. `captured`: a widget (the search box, a list)
/// already used the key, so plain keys are left alone.
pub fn shortcut(key: &Key, mods: Modifiers, captured: bool) -> Option<Message> {
    if let Some(m) = crate::window::shortcut(key, mods) {
        return Some(m);
    }
    if mods.command() {
        return command_shortcut(key, mods);
    }
    if let Key::Named(Named::Escape) = key {
        return Some(Message::Escape);
    }
    if captured || mods.alt() || mods.control() || mods.logo() {
        return None;
    }
    let k = match key {
        Key::Named(Named::ArrowUp) => UsageKey::Up,
        Key::Named(Named::ArrowDown) => UsageKey::Down,
        Key::Named(Named::Enter | Named::ArrowRight) => UsageKey::Enter,
        Key::Named(Named::ArrowLeft | Named::Backspace) => UsageKey::Back,
        Key::Named(Named::Delete) => UsageKey::Delete,
        Key::Character(c) => match c.as_str() {
            "y" | "Y" => UsageKey::Yes,
            "n" | "N" => UsageKey::No,
            "p" | "P" => UsageKey::TogglePermanent,
            _ => return None,
        },
        _ => return None,
    };
    Some(Message::UsageKey(k))
}

fn command_shortcut(key: &Key, mods: Modifiers) -> Option<Message> {
    if let Key::Named(Named::Enter) = key {
        return Some(Message::RequestRun);
    }
    let Key::Character(c) = key else {
        return None;
    };
    Some(match c.to_lowercase().as_str() {
        "f" => Message::FocusSearch,
        "p" => Message::RequestPreview,
        "d" => Message::OpenOverview,
        "u" => Message::OpenUsage,
        "m" => Message::OpenMachines,
        "k" => Message::OpenSchedule,
        "l" => Message::ToggleLog,
        // ⌘/ opens Settings too: the shortcuts are listed there.
        "," | "/" | "?" => Message::OpenSettings(SettingsTab::Settings),
        "i" => Message::OpenSettings(SettingsTab::About),
        "r" if mods.shift() => Message::SelectRecommended,
        _ => return None,
    })
}

/// The app shortcuts as `(keys, action)` rows, for the Settings dialog.
pub fn cheat_sheet() -> Vec<(String, &'static str)> {
    let m = crate::window::modifier_label();
    vec![
        (format!("{m}F"), "search"),
        (format!("{m}R · {m}."), "scan · stop the scan"),
        (format!("{m}⇧R"), "tick the recommended cleaners"),
        (format!("{m}P"), "preview (deletes nothing)"),
        (format!("{m}↩"), "clean (asks first)"),
        (
            format!("{m}D · {m}U · {m}M · {m}K"),
            "Overview · Disk usage · Machines · Schedule",
        ),
        (format!("{m}L"), "activity log"),
        (format!("{m}, · {m}I"), "Settings · About"),
        (
            "Esc".to_string(),
            "close the dialog / stop the scan / clear the search",
        ),
        (
            "↑ ↓ ↩ ← ⌦".to_string(),
            "disk usage: move, open, up, delete (↩/y confirm, p permanent, n cancel)",
        ),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `Message` has no `PartialEq`: compare what it prints.
    macro_rules! same {
        ($got:expr, $want:expr) => {
            assert_eq!(format!("{:?}", $got), format!("{:?}", $want))
        };
    }

    fn cmd() -> Modifiers {
        if cfg!(target_os = "macos") {
            Modifiers::LOGO
        } else {
            Modifiers::CTRL
        }
    }

    fn ch(s: &str) -> Key {
        Key::Character(s.into())
    }

    #[test]
    fn command_letters_mirror_the_tui() {
        let m = |s: &str, mods| shortcut(&ch(s), mods, false);
        same!(m("d", cmd()), Some(Message::OpenOverview));
        same!(m("u", cmd()), Some(Message::OpenUsage));
        same!(m("m", cmd()), Some(Message::OpenMachines));
        same!(m("k", cmd()), Some(Message::OpenSchedule));
        same!(m("p", cmd()), Some(Message::RequestPreview));
        same!(m("l", cmd()), Some(Message::ToggleLog));
        same!(m("f", cmd()), Some(Message::FocusSearch));
        same!(
            m(",", cmd()),
            Some(Message::OpenSettings(SettingsTab::Settings))
        );
        same!(
            m("i", cmd()),
            Some(Message::OpenSettings(SettingsTab::About))
        );
        same!(m("r", cmd()), Some(Message::ScanAll));
        same!(
            m("R", cmd() | Modifiers::SHIFT),
            Some(Message::SelectRecommended)
        );
        same!(
            shortcut(&Key::Named(Named::Enter), cmd(), false),
            Some(Message::RequestRun)
        );
    }

    #[test]
    fn plain_letters_never_fire_app_actions_so_typing_is_safe() {
        for s in ["d", "u", "k", "p", "l", "f", "r", "R", "s", "q"] {
            let got = shortcut(&ch(s), Modifiers::empty(), false);
            assert!(
                got.is_none() || matches!(got, Some(Message::UsageKey(_))),
                "{s} -> {got:?}"
            );
        }
        // Captured by the search box: nothing at all.
        same!(
            shortcut(&ch("y"), Modifiers::empty(), true),
            None::<Message>
        );
        same!(
            shortcut(&Key::Named(Named::ArrowDown), Modifiers::empty(), true),
            None::<Message>
        );
    }

    #[test]
    fn escape_and_browser_keys() {
        same!(
            shortcut(&Key::Named(Named::Escape), Modifiers::empty(), true),
            Some(Message::Escape)
        );
        let k = |key| shortcut(&key, Modifiers::empty(), false);
        same!(
            k(Key::Named(Named::ArrowUp)),
            Some(Message::UsageKey(UsageKey::Up))
        );
        same!(
            k(Key::Named(Named::ArrowRight)),
            Some(Message::UsageKey(UsageKey::Enter))
        );
        same!(
            k(Key::Named(Named::Backspace)),
            Some(Message::UsageKey(UsageKey::Back))
        );
        same!(
            k(Key::Named(Named::Delete)),
            Some(Message::UsageKey(UsageKey::Delete))
        );
        same!(
            k(ch("p")),
            Some(Message::UsageKey(UsageKey::TogglePermanent))
        );
    }

    #[test]
    fn cheat_sheet_lists_every_dialog_shortcut() {
        let all = cheat_sheet()
            .iter()
            .map(|(k, a)| format!("{k} {a}"))
            .collect::<Vec<_>>()
            .join("\n");
        for word in [
            "Overview",
            "Disk usage",
            "Schedule",
            "preview",
            "Esc",
            "search",
        ] {
            assert!(all.contains(word), "{word} missing:\n{all}");
        }
    }
}
