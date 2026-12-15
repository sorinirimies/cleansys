use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant};

use anyhow::Result;
use crossterm::event::{self, Event as CrosstermEvent, KeyEvent, KeyEventKind};

#[derive(Debug)]
pub enum Event {
    Input(KeyEvent),
    Tick,
    Resize(u16, u16),
}

/// A small event handler that wrap crossterm input and tick events
#[derive(Debug)]
pub struct Events {
    /// The event receiver channel
    rx: mpsc::Receiver<Event>,
    /// To make sure only one instance of Events exists at a time
    _tx: mpsc::Sender<Event>,
}

impl Events {
    /// Constructs an new instance of `Events` with custom config.
    pub fn with_config(config: Config) -> Self {
        let (tx, rx) = mpsc::channel();
        let event_tx = tx.clone();
        let tick_rate = config.tick_rate;

        thread::spawn(move || {
            let mut last_tick = Instant::now();
            loop {
                // Poll for events with a timeout matching tick rate
                let timeout = tick_rate
                    .checked_sub(last_tick.elapsed())
                    .unwrap_or_else(|| Duration::from_secs(0));

                match event::poll(timeout) {
                    Ok(true) => match event::read() {
                        Ok(ev) => {
                            if let Some(mapped) = map_crossterm_event(ev)
                                && event_tx.send(mapped).is_err()
                            {
                                // Receiver dropped (app is shutting down) —
                                // exit quietly instead of panicking on the
                                // next send.
                                break;
                            }
                        }
                        // Terminal event stream error (e.g. stdin closed) —
                        // nothing sensible to do but stop polling.
                        Err(_) => break,
                    },
                    Ok(false) => {}
                    // Polling itself failed — same as above, stop cleanly.
                    Err(_) => break,
                }

                if last_tick.elapsed() >= tick_rate {
                    if event_tx.send(Event::Tick).is_err() {
                        break;
                    }
                    last_tick = Instant::now();
                }
            }
        });

        Self { rx, _tx: tx }
    }

    /// Attempts to read an event.
    pub fn next(&self) -> Result<Event> {
        Ok(self.rx.recv()?)
    }
}

#[derive(Debug)]
pub struct Config {
    pub tick_rate: Duration,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            tick_rate: Duration::from_millis(250),
        }
    }
}

fn map_crossterm_event(ev: CrosstermEvent) -> Option<Event> {
    match ev {
        // Windows (and terminals using the Kitty keyboard protocol) emit both
        // `Press` and `Release` for every keystroke; forwarding `Release`
        // makes every arrow key, Tab, Space, etc. fire twice and forces
        // redundant redraws. Keep `Press` and `Repeat` so holding a key still
        // navigates.
        CrosstermEvent::Key(key) if key.kind != KeyEventKind::Release => Some(Event::Input(key)),
        CrosstermEvent::Resize(width, height) => Some(Event::Resize(width, height)),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crossterm::event::{KeyCode, KeyModifiers};

    #[test]
    fn maps_key_press_and_repeat_but_ignores_release() {
        let press = KeyEvent::new_with_kind(KeyCode::Down, KeyModifiers::NONE, KeyEventKind::Press);
        assert!(matches!(
            map_crossterm_event(CrosstermEvent::Key(press)),
            Some(Event::Input(k)) if k.code == KeyCode::Down && k.kind == KeyEventKind::Press
        ));

        let repeat =
            KeyEvent::new_with_kind(KeyCode::Down, KeyModifiers::NONE, KeyEventKind::Repeat);
        assert!(matches!(
            map_crossterm_event(CrosstermEvent::Key(repeat)),
            Some(Event::Input(k)) if k.code == KeyCode::Down && k.kind == KeyEventKind::Repeat
        ));

        let release =
            KeyEvent::new_with_kind(KeyCode::Down, KeyModifiers::NONE, KeyEventKind::Release);
        assert!(map_crossterm_event(CrosstermEvent::Key(release)).is_none());
    }

    #[test]
    fn ignores_other_events() {
        assert!(map_crossterm_event(CrosstermEvent::FocusGained).is_none());
        assert!(map_crossterm_event(CrosstermEvent::FocusLost).is_none());
        assert!(map_crossterm_event(CrosstermEvent::Paste("x".into())).is_none());
    }

    #[test]
    fn maps_resize_events() {
        assert!(matches!(
            map_crossterm_event(CrosstermEvent::Resize(80, 24)),
            Some(Event::Resize(80, 24))
        ));
    }
}
