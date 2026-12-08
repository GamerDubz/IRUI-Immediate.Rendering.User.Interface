//! Crossterm runner (feature `crossterm`): blocking terminal event
//! loop feeding `FrameInput` into `App`, rendering through
//! `TerminalDevice`. Keyboard navigation (Tab/arrows/editing) is
//! core `KeyAction` handling in `App` — unchanged. Timer/signal
//! wakeups redraw on the next event (blocking read); the layout
//! tree, damage and cell-diff present are the same as every backend.

use crate::terminal::TerminalDevice;
use crossterm::event::{Event, KeyCode, KeyEventKind, KeyModifiers, MouseButton, MouseEventKind};
use irui_core::core::{KeyAction, Point, Size};
use irui_frontends::ui::{App, FrameInput, Program};

/// Map one crossterm event to a frame input. `Resize` maps to `None`
/// (the runner resizes `App` + device itself); Ctrl-modified chars
/// map to `None` (the runner intercepts Ctrl-C as quit).
pub fn event_to_frame(ev: &Event, cell_w: f32, cell_h: f32) -> Option<FrameInput> {
    match ev {
        Event::Key(key) => {
            if key.kind == KeyEventKind::Release {
                return None;
            }
            let mut f = FrameInput::default();
            match key.code {
                KeyCode::Char(c) => {
                    if key.modifiers.contains(KeyModifiers::CONTROL) {
                        return None;
                    }
                    if c == ' ' {
                        f.key = Some(KeyAction::Space);
                    }
                    f.text = c.to_string();
                }
                KeyCode::Enter => {
                    f.key = Some(KeyAction::Enter);
                    f.text = "\n".to_owned();
                }
                KeyCode::Backspace => f.backspace = true,
                KeyCode::Left => f.key = Some(KeyAction::Left),
                KeyCode::Right => f.key = Some(KeyAction::Right),
                KeyCode::Home => f.key = Some(KeyAction::Home),
                KeyCode::End => f.key = Some(KeyAction::End),
                KeyCode::PageUp => f.key = Some(KeyAction::PageUp),
                KeyCode::PageDown => f.key = Some(KeyAction::PageDown),
                KeyCode::Delete => f.key = Some(KeyAction::Delete),
                KeyCode::Tab => f.key = Some(KeyAction::Tab),
                KeyCode::BackTab => f.key = Some(KeyAction::BackTab),
                _ => return None,
            }
            Some(f)
        }
        Event::Mouse(m) => {
            let mut f = FrameInput {
                mouse: Some(Point::new(m.column as f32 * cell_w, m.row as f32 * cell_h)),
                ..Default::default()
            };
            match m.kind {
                MouseEventKind::Down(MouseButton::Left) => {
                    f.click_edge = true;
                    f.mouse_down = true;
                }
                MouseEventKind::Drag(MouseButton::Left) => f.mouse_down = true,
                MouseEventKind::Up(MouseButton::Left) | MouseEventKind::Moved => {}
                _ => return None,
            }
            Some(f)
        }
        Event::Paste(s) => Some(FrameInput {
            paste: Some(s.clone()),
            ..Default::default()
        }),
        _ => None,
    }
}

fn is_quit(ev: &Event) -> bool {
    matches!(ev, Event::Key(k) if k.kind != KeyEventKind::Release
        && (k.code == KeyCode::Esc
            || (k.code == KeyCode::Char('c') && k.modifiers.contains(KeyModifiers::CONTROL))))
}

#[derive(Default)]
struct PointerState {
    position: Option<Point>,
    is_down: bool,
}

impl PointerState {
    fn frame(&mut self, event: &Event, width: f32, height: f32) -> Option<FrameInput> {
        let mut frame = if matches!(event, Event::Resize(..)) {
            FrameInput::default()
        } else {
            event_to_frame(event, width, height)?
        };
        if let Event::Mouse(mouse) = event {
            self.position = frame.mouse;
            match mouse.kind {
                MouseEventKind::Down(MouseButton::Left)
                | MouseEventKind::Drag(MouseButton::Left) => {
                    self.is_down = true;
                }
                MouseEventKind::Up(MouseButton::Left) => self.is_down = false,
                _ => {}
            }
        }
        frame.mouse = self.position;
        frame.mouse_down = self.is_down;
        Some(frame)
    }
}

struct RawModeGuard;
impl Drop for RawModeGuard {
    fn drop(&mut self) {
        let _ = crossterm::execute!(std::io::stdout(), crossterm::event::DisableMouseCapture);
        let _ = crossterm::terminal::disable_raw_mode();
    }
}

/// Run the Elm loop in the terminal until Esc or Ctrl-C (matching
/// the windowed runner's Esc handling). Errors when stdin/stdout
/// is not a terminal (raw mode setup).
pub fn run_tui<P: Program>(model: P::Model) -> Result<(), Box<dyn std::error::Error>> {
    crossterm::terminal::enable_raw_mode()?;
    let _guard = RawModeGuard;
    crossterm::execute!(std::io::stdout(), crossterm::event::EnableMouseCapture)?;
    let (cols, rows) = crossterm::terminal::size()?;
    let mut dev = TerminalDevice::new(std::io::stdout(), cols, rows);
    let mut app = App::<P>::new(
        model,
        Size::new(cols as f32 * dev.cell_w, rows as f32 * dev.cell_h),
    );
    app.frame_with(&FrameInput::default(), &mut dev);
    let mut pointer = PointerState::default();
    loop {
        let ev = crossterm::event::read()?;
        if is_quit(&ev) {
            break;
        }
        if let Event::Resize(c, r) = ev {
            dev.resize(c, r);
            app.resize(Size::new(c as f32 * dev.cell_w, r as f32 * dev.cell_h));
        }
        if let Some(f) = pointer.frame(&ev, dev.cell_w, dev.cell_h) {
            app.frame_with(&f, &mut dev);
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crossterm::event::{KeyEvent, MouseEvent};

    fn key(code: KeyCode) -> Event {
        Event::Key(KeyEvent::new(code, KeyModifiers::NONE))
    }

    #[test]
    fn keys_map_to_frame_input() {
        let f = event_to_frame(&key(KeyCode::Char('a')), 8.0, 16.0).unwrap();
        assert_eq!(f.text, "a");
        let f = event_to_frame(&key(KeyCode::Backspace), 8.0, 16.0).unwrap();
        assert!(f.backspace);
        let f = event_to_frame(&key(KeyCode::Tab), 8.0, 16.0).unwrap();
        assert_eq!(f.key, Some(KeyAction::Tab));
        let f = event_to_frame(&key(KeyCode::Left), 8.0, 16.0).unwrap();
        assert_eq!(f.key, Some(KeyAction::Left));
        // Ctrl-modified chars are not text (Ctrl-C quits in the runner).
        let ctrl_c = Event::Key(KeyEvent::new(KeyCode::Char('c'), KeyModifiers::CONTROL));
        assert!(event_to_frame(&ctrl_c, 8.0, 16.0).is_none());
        assert!(is_quit(&ctrl_c));
        assert!(is_quit(&key(KeyCode::Esc)));
    }

    #[test]
    fn activation_keys_also_preserve_editor_text() {
        for (code, action, text) in [
            (KeyCode::Enter, KeyAction::Enter, "\n"),
            (KeyCode::Char(' '), KeyAction::Space, " "),
        ] {
            let frame = event_to_frame(&key(code), 8.0, 16.0).unwrap();
            assert_eq!(frame.key, Some(action));
            assert_eq!(frame.text, text);
        }
    }

    #[test]
    fn keyboard_and_resize_keep_the_pointer_pressed_until_release() {
        let mouse = |kind| {
            Event::Mouse(MouseEvent {
                kind,
                column: 3,
                row: 2,
                modifiers: KeyModifiers::NONE,
            })
        };
        let mut pointer = PointerState::default();
        let down = pointer
            .frame(&mouse(MouseEventKind::Down(MouseButton::Left)), 8.0, 16.0)
            .unwrap();
        assert!(down.click_edge && down.mouse_down);
        for event in [key(KeyCode::Char('x')), Event::Resize(80, 24)] {
            let frame = pointer.frame(&event, 8.0, 16.0).unwrap();
            assert_eq!(frame.mouse, down.mouse);
            assert!(frame.mouse_down && !frame.click_edge);
        }
        let up = pointer
            .frame(&mouse(MouseEventKind::Up(MouseButton::Left)), 8.0, 16.0)
            .unwrap();
        assert!(!up.mouse_down);
    }

    #[test]
    fn mouse_and_paste_map_to_frame_input() {
        let down = Event::Mouse(MouseEvent {
            kind: MouseEventKind::Down(MouseButton::Left),
            column: 3,
            row: 2,
            modifiers: KeyModifiers::NONE,
        });
        let f = event_to_frame(&down, 8.0, 16.0).unwrap();
        assert_eq!(f.mouse, Some(Point::new(24.0, 32.0)));
        assert!(f.click_edge && f.mouse_down);
        let f = event_to_frame(&Event::Paste("hi".to_owned()), 8.0, 16.0).unwrap();
        assert_eq!(f.paste.as_deref(), Some("hi"));
        assert!(event_to_frame(&Event::Resize(80, 24), 8.0, 16.0).is_none());
    }
}
