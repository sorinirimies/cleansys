//! Popup helpers; the dialog box itself is `tui_dialogs::Dialog`.

use ratatui::{
    buffer::Buffer,
    layout::Rect,
    style::Style,
    widgets::{Block, Clear, Widget},
};
use tui_nuances::Theme;

pub(crate) use tui_dialogs::centered;

/// Wipe `rect` and fill it with the theme's background and text colour, so the area is opaque
/// even where the reset colour is transparent. For popups you draw yourself.
pub(crate) fn paint_background(t: &Theme, rect: Rect, buf: &mut Buffer) {
    Clear.render(rect, buf);
    Block::default()
        .style(
            Style::default()
                .fg(crate::theme::popup_fg(t))
                .bg(crate::theme::popup_bg(t)),
        )
        .render(rect, buf);
}

#[cfg(test)]
mod tests {
    use super::*;
    use ratatui::style::Color;

    #[test]
    fn paint_background_is_opaque() {
        let area = Rect::new(0, 0, 10, 3);
        let mut buf = Buffer::empty(area);
        buf.set_string(0, 0, "XXXXXXXXXX", Style::default());
        let th = Theme::default().background(Some(Color::Rgb(1, 2, 3)));
        paint_background(&th, area, &mut buf);
        assert_eq!(buf[(0, 0)].symbol(), " ");
        assert_eq!(buf[(0, 0)].bg, Color::Rgb(1, 2, 3));
    }
}
