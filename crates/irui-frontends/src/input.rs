//! Normalized input from `ui-events` types (feature `ui-events`):
//! backends that produce ui-events (web, touch, custom platforms) feed
//! `UiEventsInput`; the winit runners map winit events directly to
//! `FrameInput` (same normalized shape). Pointer position/button state
//! persists across takes; click edges are consumed per take.

use crate::ui::FrameInput;
use irui_core::core::Point;
use ui_events::pointer::{PointerButton, PointerEvent};

#[derive(Debug, Default)]
pub struct UiEventsInput {
    mouse: Option<Point>,
    mouse_down: bool,
    click_edge: bool,
}

impl UiEventsInput {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn on_pointer_event(&mut self, ev: &PointerEvent) {
        match ev {
            PointerEvent::Down(e) if e.pointer.is_primary_pointer() => {
                self.mouse = Some(Point::new(
                    e.state.position.x as f32,
                    e.state.position.y as f32,
                ));
                if e.button == Some(PointerButton::Primary) {
                    self.click_edge = true;
                }
                self.mouse_down = e.state.buttons.contains(PointerButton::Primary);
            }
            PointerEvent::Up(e) if e.pointer.is_primary_pointer() => {
                self.mouse = Some(Point::new(
                    e.state.position.x as f32,
                    e.state.position.y as f32,
                ));
                if e.button == Some(PointerButton::Primary) {
                    self.mouse_down = false;
                }
            }
            PointerEvent::Move(u) if u.pointer.is_primary_pointer() => {
                self.mouse = Some(Point::new(
                    u.current.position.x as f32,
                    u.current.position.y as f32,
                ));
                self.mouse_down = u.current.buttons.contains(PointerButton::Primary);
            }
            _ => {}
        }
    }

    /// Take the accumulated pointer frame (click edge consumed; position
    /// and button state persist for the next frame).
    pub fn take(&mut self) -> FrameInput {
        let f = FrameInput {
            mouse: self.mouse,
            click_edge: self.click_edge,
            mouse_down: self.mouse_down,
            ..Default::default()
        };
        self.click_edge = false;
        f
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ui_events::pointer::PointerState;

    fn state(x: f64, y: f64, primary: bool) -> PointerState {
        let mut s = PointerState::default();
        s.position.x = x;
        s.position.y = y;
        if primary {
            s.buttons.insert(PointerButton::Primary);
        }
        s
    }

    #[test]
    fn pointer_events_accumulate_to_frame_input() {
        use ui_events::pointer::{PointerId, PointerInfo, PointerUpdate};
        let mut input = UiEventsInput::new();
        let info = PointerInfo {
            pointer_id: Some(PointerId::PRIMARY),
            persistent_device_id: None,
            pointer_type: Default::default(),
        };
        let down = ui_events::pointer::PointerButtonEvent {
            button: Some(PointerButton::Primary),
            pointer: info,
            state: state(10.0, 20.0, true),
        };
        let _ = down;
        input.on_pointer_event(&PointerEvent::Down(down));
        let f = input.take();
        assert_eq!(f.mouse, Some(Point::new(10.0, 20.0)));
        assert!(f.click_edge && f.mouse_down);
        let f2 = input.take();
        assert!(
            !f2.click_edge && f2.mouse_down,
            "edge consumed, state persists"
        );
        let mv = PointerUpdate {
            pointer: info,
            current: state(30.0, 40.0, true),
            coalesced: Vec::new(),
            predicted: Vec::new(),
        };
        input.on_pointer_event(&PointerEvent::Move(mv));
        assert_eq!(input.take().mouse, Some(Point::new(30.0, 40.0)));
    }
}
