//! The main loop on a test backend with scripted events: what is drawn, when it stops, and
//! that an idle tick does not redraw.

use std::cell::Cell;
use std::collections::VecDeque;
use std::rc::Rc;

use anyhow::anyhow;
use cleansys_tui::app::App;
use cleansys_tui::event_loop::run;
use cleansys_tui::events::Event;
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::{
    Terminal,
    backend::{Backend, TestBackend},
};

fn key(c: KeyCode) -> Event {
    Event::Input(KeyEvent::new(c, KeyModifiers::NONE))
}

fn app() -> App {
    let mut app = App::new();
    app.persist = false;
    app.follow_system = false;
    app
}

/// A test backend that counts how often the screen is actually drawn.
struct Counting {
    inner: TestBackend,
    draws: Rc<Cell<usize>>,
}

impl Backend for Counting {
    type Error = <TestBackend as Backend>::Error;

    fn draw<'a, I>(&mut self, content: I) -> Result<(), Self::Error>
    where
        I: Iterator<Item = (u16, u16, &'a ratatui::buffer::Cell)>,
    {
        self.draws.set(self.draws.get() + 1);
        self.inner.draw(content)
    }
    fn hide_cursor(&mut self) -> Result<(), Self::Error> {
        self.inner.hide_cursor()
    }
    fn show_cursor(&mut self) -> Result<(), Self::Error> {
        self.inner.show_cursor()
    }
    fn get_cursor_position(&mut self) -> Result<ratatui::layout::Position, Self::Error> {
        self.inner.get_cursor_position()
    }
    fn set_cursor_position<P: Into<ratatui::layout::Position>>(
        &mut self,
        p: P,
    ) -> Result<(), Self::Error> {
        self.inner.set_cursor_position(p)
    }
    fn clear(&mut self) -> Result<(), Self::Error> {
        self.inner.clear()
    }
    fn clear_region(&mut self, t: ratatui::backend::ClearType) -> Result<(), Self::Error> {
        self.inner.clear_region(t)
    }
    fn size(&self) -> Result<ratatui::layout::Size, Self::Error> {
        self.inner.size()
    }
    fn window_size(&mut self) -> Result<ratatui::backend::WindowSize, Self::Error> {
        self.inner.window_size()
    }
    fn flush(&mut self) -> Result<(), Self::Error> {
        self.inner.flush()
    }
}

/// Run `events`, then fail the source; the result, the number of draws and the last screen.
fn play(app: &mut App, events: Vec<Event>) -> (anyhow::Result<()>, usize, String) {
    let draws = Rc::new(Cell::new(0));
    let mut t = Terminal::new(Counting {
        inner: TestBackend::new(100, 30),
        draws: Rc::clone(&draws),
    })
    .unwrap();
    let mut left: VecDeque<Event> = events.into();
    let r = run(&mut t, app, || {
        left.pop_front().ok_or_else(|| anyhow!("no more events"))
    });
    let buf = t.backend().inner.buffer();
    let text = (0..buf.area.height)
        .map(|y| {
            (0..buf.area.width)
                .map(|x| buf[(x, y)].symbol().to_string())
                .collect::<String>()
                + "\n"
        })
        .collect();
    (r, draws.get(), text)
}

#[test]
fn quitting_with_q_ends_the_loop_cleanly_after_drawing_once() {
    let mut a = app();
    let (r, draws, screen) = play(&mut a, vec![key(KeyCode::Char('q'))]);
    assert!(r.is_ok(), "{r:?}");
    assert_eq!(draws, 1, "the first frame, before any event");
    assert!(screen.contains("CleanSys"), "{screen}");
}

#[test]
fn an_event_source_that_fails_ends_the_loop_with_its_error() {
    let mut a = app();
    let (r, _, _) = play(&mut a, vec![]);
    assert_eq!(r.unwrap_err().to_string(), "no more events");
}

#[test]
fn an_idle_tick_does_not_redraw_but_a_key_and_a_resize_do() {
    let mut a = app();
    // Frame 1 (before anything). Idle ticks: nothing moves, nothing is drawn.
    let (_, draws, _) = play(&mut a, vec![Event::Tick, Event::Tick, Event::Tick]);
    assert_eq!(draws, 1, "idle ticks must not redraw");
    // A key redraws; so does a resize.
    let (_, draws, _) = play(&mut a, vec![key(KeyCode::Down), Event::Resize(80, 24)]);
    assert_eq!(draws, 3, "first frame + key + resize");
}

#[test]
fn help_opens_over_the_list_and_closes_again() {
    let mut a = app();
    let (_, _, screen) = play(&mut a, vec![key(KeyCode::Char('?'))]);
    assert!(
        screen.to_lowercase().contains("help") || screen.contains("Esc"),
        "{screen}"
    );
    let (_, _, screen) = play(&mut a, vec![key(KeyCode::Esc)]);
    assert!(screen.contains("CleanSys"), "{screen}");
}
