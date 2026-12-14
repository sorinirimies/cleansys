//! The TUI's main loop, apart from the terminal: draw when something changed, hand every
//! event to the app, stop when the app says so. `main.rs` feeds it a real terminal and the
//! crossterm event thread; the tests feed it a test backend and a scripted list of events.

use anyhow::Result;
use ratatui::{Terminal, backend::Backend};

use crate::app::App;
use crate::events::Event;
use crate::render::ui;

/// Run until a key quits (`Ok`), an event source or a key handler fails (`Err`), or the
/// terminal cannot be drawn on.
///
/// Draws only after a key, a resize, new results or an animation frame: an idle screen is
/// not redrawn ten times a second for nothing.
pub fn run<B: Backend>(
    terminal: &mut Terminal<B>,
    app: &mut App,
    mut next_event: impl FnMut() -> Result<Event>,
) -> Result<()>
where
    B::Error: Send + Sync + 'static,
{
    let mut dirty = true;
    loop {
        if dirty && let Err(e) = terminal.draw(|f| ui(f, app)) {
            return Err(e.into());
        }
        match next_event()? {
            Event::Input(key) => {
                if app.handle_key(key)? {
                    return Ok(());
                }
                dirty = true;
            }
            Event::Tick => {
                // Progress of a running clean, the background scan and a preview.
                let moving = app.update_animation() | app.machines_changed();
                let run = app.poll_run();
                let scan = app.poll_scan();
                let preview = app.poll_preview();
                dirty = moving || run || scan || preview;
            }
            Event::Resize(width, height) => {
                app.handle_resize(width, height);
                dirty = true;
            }
        }
    }
}
