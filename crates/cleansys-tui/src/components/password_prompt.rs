use anyhow::Result;
use ratatui::{
    Frame,
    layout::Rect,
    style::{Modifier, Style},
    text::Line,
};

/// Password prompt component for sudo authentication
#[derive(Debug)]
pub struct PasswordPrompt {
    /// The password input (stored temporarily during entry)
    password_input: String,
    /// Error message to display if authentication fails
    error_message: Option<String>,
    /// Whether the prompt is currently visible
    visible: bool,
    /// Whether authentication was successful
    authenticated: bool,
}

impl Default for PasswordPrompt {
    fn default() -> Self {
        Self::new()
    }
}

impl PasswordPrompt {
    /// Create a new password prompt
    pub fn new() -> Self {
        Self {
            password_input: String::new(),
            error_message: None,
            visible: false,
            authenticated: false,
        }
    }

    /// Show the password prompt
    pub fn show(&mut self) {
        self.visible = true;
        self.password_input.clear();
        self.error_message = None;
    }

    /// Hide the password prompt
    pub fn hide(&mut self) {
        self.visible = false;
        self.password_input.clear();
        self.error_message = None;
    }

    /// Check if the prompt is visible
    pub fn is_visible(&self) -> bool {
        self.visible
    }

    /// Check if authentication was successful
    pub fn is_authenticated(&self) -> bool {
        self.authenticated
    }

    /// Force the "already authenticated this session" flag for tests,
    /// without shelling out to a real `sudo` process. Only compiled into
    /// debug builds (which is what `cargo test` uses), never shipped in a
    /// release binary.
    #[cfg(debug_assertions)]
    pub fn mark_authenticated_for_tests(&mut self) {
        self.authenticated = true;
    }

    /// Number of characters typed so far, for tests that check a keystroke
    /// is entered exactly once. Debug builds only, like
    /// [`Self::mark_authenticated_for_tests`]; never shipped in a release binary.
    #[cfg(debug_assertions)]
    pub fn typed_len_for_tests(&self) -> usize {
        self.password_input.chars().count()
    }

    /// Add a character to the password input
    pub fn add_char(&mut self, c: char) {
        self.password_input.push(c);
    }

    /// Remove the last character from the password input
    pub fn remove_char(&mut self) {
        self.password_input.pop();
    }

    /// Verify the password using sudo (delegates to shared core logic).
    pub fn verify_password(&mut self) -> Result<bool> {
        match cleansys_core::check_sudo_password(&self.password_input)? {
            Ok(()) => {
                self.authenticated = true;
                self.visible = false;
                self.password_input.clear();
                self.error_message = None;
                Ok(true)
            }
            Err(why) => {
                // Say what sudo really said: a locked-out account refuses the right
                // password too, and "incorrect" would only lead to more lockout attempts.
                self.error_message = Some(why.message());
                self.password_input.clear();
                Ok(false)
            }
        }
    }

    /// Handle the submit action (Enter key)
    pub fn submit(&mut self) -> Result<bool> {
        self.verify_password()
    }

    /// Handle the cancel action (ESC key)
    pub fn cancel(&mut self) {
        self.hide();
    }

    /// Render the password prompt as an overlay
    pub fn render(&self, f: &mut Frame, area: Rect) {
        if !self.visible {
            return;
        }

        use tui_dialogs::{Dialog, InputState};
        let th = crate::theme::th();
        let typed = InputState::with_text(self.password_input.as_str());
        let mut dialog = Dialog::password("Authentication Required", "Password:", &typed)
            .theme(crate::theme::dialog_theme(&th))
            .message(
                "System cleaners require root privileges to clean system files.\n\
                 Please enter your password to continue:",
            )
            .buttons(Vec::<&str>::new())
            .hint("Enter: authenticate · Esc: cancel")
            .hint_style(Style::default().fg(th.muted).add_modifier(Modifier::ITALIC));
        if let Some(error) = &self.error_message {
            dialog = dialog.lines([
                Line::raw(""),
                Line::styled(format!("✖ {error}"), Style::default().fg(th.error)),
            ]);
        }
        f.render_widget(&dialog, area);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn starts_hidden_and_unauthenticated() {
        let p = PasswordPrompt::new();
        assert!(!p.is_visible());
        assert!(!p.is_authenticated());
        assert_eq!(p.typed_len_for_tests(), 0);
    }

    #[test]
    fn show_clears_previous_input_and_error() {
        let mut p = PasswordPrompt::new();
        p.add_char('a');
        p.error_message = Some("nope".into());
        p.show();
        assert!(p.is_visible());
        assert_eq!(p.typed_len_for_tests(), 0);
        assert!(p.error_message.is_none());
    }

    #[test]
    fn add_and_remove_char_edit_the_end() {
        let mut p = PasswordPrompt::new();
        for c in "héy".chars() {
            p.add_char(c);
        }
        assert_eq!(p.typed_len_for_tests(), 3);
        p.remove_char();
        assert_eq!(p.typed_len_for_tests(), 2);
        p.remove_char();
        p.remove_char();
        p.remove_char(); // backspace on empty is a no-op
        assert_eq!(p.typed_len_for_tests(), 0);
    }

    #[test]
    fn cancel_hides_and_forgets_the_input() {
        let mut p = PasswordPrompt::new();
        p.show();
        p.add_char('x');
        p.cancel();
        assert!(!p.is_visible());
        assert_eq!(p.typed_len_for_tests(), 0);
        assert!(!p.is_authenticated());
    }

    #[test]
    fn mark_authenticated_sets_the_session_flag() {
        let mut p = PasswordPrompt::new();
        p.mark_authenticated_for_tests();
        assert!(p.is_authenticated());
    }
}
