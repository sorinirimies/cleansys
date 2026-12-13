use anyhow::Result;
use ratatui::{
    Frame,
    layout::Rect,
    style::{Modifier, Style},
    text::{Line, Span},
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

        use tui_dialogs::{Dialog, Tone};
        let th = crate::theme::th();
        let mut lines = vec![
            Line::raw(""),
            Line::from(vec![
                Span::styled("Password: ", Style::default().fg(th.accent)),
                Span::styled(
                    "•".repeat(self.password_input.chars().count()),
                    Style::default()
                        .fg(th.foreground)
                        .add_modifier(Modifier::BOLD),
                ),
                Span::styled("_", Style::default().fg(th.warning)),
            ]),
        ];
        if let Some(error) = &self.error_message {
            lines.push(Line::raw(""));
            lines.push(Line::styled(
                format!("❌ {error}"),
                Style::default().fg(th.error),
            ));
        }
        let dialog = Dialog::new("Authentication Required")
            .theme(crate::theme::dialog_theme(&th))
            .tone(Tone::Warning)
            .message(
                "🔒 System Cleaner Authentication\n\nSystem cleaners require root privileges to \
                 clean system files.\nPlease enter your password to continue:",
            )
            .lines(lines)
            .hint("Press Enter to authenticate | ESC to cancel")
            .hint_style(Style::default().fg(th.muted).add_modifier(Modifier::ITALIC));
        f.render_widget(&dialog, area);
    }
}
