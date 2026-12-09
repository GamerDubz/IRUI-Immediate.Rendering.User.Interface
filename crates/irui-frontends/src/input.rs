//! Normalized input from `ui-events` types (feature `ui-events`):
//! backends that produce ui-events (web, touch, custom platforms) feed
//! `UiEventsInput`; the winit runners map winit events directly to
//! `FrameInput` (same normalized shape). Pointer position/button state
//! persists across takes; click edges are consumed per take.

use crate::ui::FrameInput;
use irui_core::core::Point;
use ui_events::pointer::{PointerButton, PointerEvent};

/// Folds `ui-events` pointer events into the pointer fields of a [`FrameInput`].
#[derive(Debug, Default)]
pub struct UiEventsInput {
    mouse: Option<Point>,
    mouse_down: bool,
    click_edge: bool,
}

impl UiEventsInput {
    /// State with no pointer seen yet.
    pub fn new() -> Self {
        Self::default()
    }

    /// Updates the pointer state from one event.
    pub fn on_pointer_event(&mut self, ev: &PointerEvent) {
        // Positions arrive in physical pixels; the app lays out in logical ones.
        let pt = |s: &ui_events::pointer::PointerState| {
            let p = s.logical_position();
            Some(Point::new(p.x as f32, p.y as f32))
        };
        match ev {
            PointerEvent::Down(e) if e.pointer.is_primary_pointer() => {
                self.mouse = pt(&e.state);
                self.click_edge |= e.button == Some(PointerButton::Primary);
                self.mouse_down = e.state.buttons.contains(PointerButton::Primary);
            }
            PointerEvent::Up(e) if e.pointer.is_primary_pointer() => {
                self.mouse = pt(&e.state);
                if e.button == Some(PointerButton::Primary) {
                    self.mouse_down = false;
                }
            }
            PointerEvent::Move(u) if u.pointer.is_primary_pointer() => {
                self.mouse = pt(&u.current);
                self.mouse_down = u.current.buttons.contains(PointerButton::Primary);
            }
            _ => {}
        }
    }

    /// Take the accumulated pointer frame (click edge consumed; position
    /// and button state persist for the next frame).
    pub fn take(&mut self) -> FrameInput {
        FrameInput {
            mouse: self.mouse,
            click_edge: std::mem::take(&mut self.click_edge),
            mouse_down: self.mouse_down,
            ..Default::default()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ui_events::pointer::{
        PointerButtonEvent, PointerId, PointerInfo, PointerState, PointerUpdate,
    };

    #[test]
    fn pointer_events_accumulate_to_frame_input() {
        let st = |x, y| {
            let mut s = PointerState::default();
            (s.position.x, s.position.y) = (x, y);
            s.buttons.insert(PointerButton::Primary);
            s
        };
        let (mut inp, info) = (
            UiEventsInput::new(),
            PointerInfo {
                pointer_id: Some(PointerId::PRIMARY),
                persistent_device_id: None,
                pointer_type: Default::default(),
            },
        );
        inp.on_pointer_event(&PointerEvent::Down(PointerButtonEvent {
            button: Some(PointerButton::Primary),
            pointer: info,
            state: st(10.0, 20.0),
        }));
        let f = inp.take();
        assert_eq!(
            (f.mouse, f.click_edge, f.mouse_down),
            (Some(Point::new(10.0, 20.0)), true, true)
        );
        let f2 = inp.take();
        assert!(!f2.click_edge && f2.mouse_down);
        inp.on_pointer_event(&PointerEvent::Move(PointerUpdate {
            pointer: info,
            current: st(30.0, 40.0),
            coalesced: Vec::new(),
            predicted: Vec::new(),
        }));
        assert_eq!(inp.take().mouse, Some(Point::new(30.0, 40.0)));
    }
}
