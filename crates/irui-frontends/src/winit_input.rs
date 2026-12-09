//! Input shared by the native winit hosts; window lifecycle stays in each host.

use crate::ui::FrameInput;
use irui_core::core::{KeyAction, NodeId, Point};
use winit::event::{ElementState, Ime, MouseButton, MouseScrollDelta, WindowEvent};
use winit::keyboard::{Key, KeyCode, ModifiersState, NamedKey, PhysicalKey};

#[derive(Debug, PartialEq, Eq)]
pub enum InputResponse {
    NoRedraw,
    Redraw,
    Exit,
}

#[derive(Default)]
pub struct WinitInput {
    frame: FrameInput,
    modifiers: ModifiersState,
}

impl WinitInput {
    pub fn on_event(
        &mut self,
        event: WindowEvent,
        read_clipboard: impl FnOnce() -> Option<String>,
    ) -> InputResponse {
        let frame = &mut self.frame;
        match event {
            WindowEvent::CursorLeft { .. } => {
                frame.mouse = None;
                return InputResponse::NoRedraw;
            }
            WindowEvent::MouseWheel { delta, .. } if frame.mouse.is_some() => {
                frame.scroll_y += match delta {
                    MouseScrollDelta::LineDelta(_, y) => -y * 28.0,
                    MouseScrollDelta::PixelDelta(p) => -(p.y as f32),
                };
            }
            WindowEvent::CursorMoved { position, .. } => {
                frame.mouse = Some(Point::new(position.x as f32, position.y as f32));
            }
            WindowEvent::MouseInput {
                state,
                button: MouseButton::Left,
                ..
            } => {
                frame.mouse_down = state == ElementState::Pressed;
                frame.click_edge |= frame.mouse_down;
            }
            WindowEvent::ModifiersChanged(m) => {
                self.modifiers = m.state();
                return InputResponse::NoRedraw;
            }
            WindowEvent::Ime(ime) => match ime {
                Ime::Commit(s) => {
                    frame.ime_commit = Some(s);
                    frame.ime_composition = None;
                }
                Ime::Preedit(s, _) => frame.ime_composition = (!s.is_empty()).then_some(s),
                _ => {}
            },
            WindowEvent::KeyboardInput { event: key, .. } if key.state == ElementState::Pressed => {
                if key.logical_key == Key::Named(NamedKey::Escape) {
                    return InputResponse::Exit;
                }
                self.press(
                    key.physical_key,
                    key.repeat,
                    key.text.as_deref(),
                    read_clipboard,
                );
            }
            _ => return InputResponse::NoRedraw,
        }
        InputResponse::Redraw
    }

    fn press(
        &mut self,
        key: PhysicalKey,
        repeat: bool,
        text: Option<&str>,
        read_clipboard: impl FnOnce() -> Option<String>,
    ) {
        let code = |code| key == PhysicalKey::Code(code);
        self.frame.backspace |= code(KeyCode::Backspace);
        self.frame.key = match key {
            PhysicalKey::Code(KeyCode::Tab) if self.modifiers.shift_key() => {
                Some(KeyAction::BackTab)
            }
            PhysicalKey::Code(KeyCode::Tab) => Some(KeyAction::Tab),
            PhysicalKey::Code(KeyCode::ArrowLeft) => Some(KeyAction::Left),
            PhysicalKey::Code(KeyCode::ArrowRight) => Some(KeyAction::Right),
            PhysicalKey::Code(KeyCode::Home) => Some(KeyAction::Home),
            PhysicalKey::Code(KeyCode::End) => Some(KeyAction::End),
            PhysicalKey::Code(KeyCode::PageUp) => Some(KeyAction::PageUp),
            PhysicalKey::Code(KeyCode::PageDown) => Some(KeyAction::PageDown),
            PhysicalKey::Code(KeyCode::Delete) => Some(KeyAction::Delete),
            PhysicalKey::Code(KeyCode::Enter | KeyCode::NumpadEnter) if !repeat => {
                Some(KeyAction::Enter)
            }
            PhysicalKey::Code(KeyCode::Space) if !repeat => Some(KeyAction::Space),
            _ => None,
        };
        if code(KeyCode::KeyV) && self.modifiers.control_key() {
            if let Some(text) = read_clipboard() {
                self.frame.paste = Some(text);
            }
        }
        if let Some(text) = text {
            self.frame
                .text
                .extend(text.chars().filter(|&ch| ch == '\n' || !ch.is_control()));
        }
    }

    pub fn take_frame(
        &mut self,
        pointer: Option<FrameInput>,
        access_click: Option<NodeId>,
    ) -> FrameInput {
        let frame = &mut self.frame;
        let mut out = FrameInput {
            mouse: frame.mouse,
            click_edge: std::mem::take(&mut frame.click_edge),
            mouse_down: frame.mouse_down,
            scroll_y: std::mem::take(&mut frame.scroll_y),
            text: std::mem::take(&mut frame.text),
            backspace: std::mem::take(&mut frame.backspace),
            paste: frame.paste.take(),
            ime_composition: frame.ime_composition.clone(),
            ime_commit: frame.ime_commit.take(),
            key: frame.key.take(),
            access_click,
        };
        if let Some(pointer) = pointer {
            if out.scroll_y == 0.0 {
                out.mouse = pointer.mouse.or(out.mouse);
            }
            out.click_edge |= pointer.click_edge;
            out.mouse_down = pointer.mouse_down;
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use winit::dpi::PhysicalPosition;
    use winit::event::{DeviceId, TouchPhase};

    #[test]
    fn pointer_edges_and_scroll_preserve_raw_coordinates() {
        let mut input = WinitInput::default();
        let mut event = |event| input.on_event(event, || panic!("no paste for pointer events"));
        let device_id = DeviceId::dummy();
        let wheel = |delta| WindowEvent::MouseWheel {
            device_id,
            delta,
            phase: TouchPhase::Moved,
        };
        let line = MouseScrollDelta::LineDelta(7.0, 1.0);
        let touchpad = MouseScrollDelta::PixelDelta(PhysicalPosition::new(10.0, -2.25));
        let motion = WindowEvent::CursorMoved {
            device_id,
            position: PhysicalPosition::new(12.25, 8.5),
        };
        assert_eq!(event(wheel(line)), InputResponse::NoRedraw);
        for e in [motion, wheel(line), wheel(touchpad)] {
            assert_eq!(event(e), InputResponse::Redraw);
        }
        for state in [ElementState::Pressed, ElementState::Released] {
            let click = WindowEvent::MouseInput {
                device_id,
                state,
                button: MouseButton::Left,
            };
            assert_eq!(event(click), InputResponse::Redraw);
        }
        let normalized = || FrameInput {
            mouse: Some(Point::new(4.0, 2.0)),
            mouse_down: true,
            ..Default::default()
        };
        let frame = input.take_frame(Some(normalized()), Some(19));
        assert_eq!(frame.mouse, Some(Point::new(12.25, 8.5)));
        assert_eq!(frame.scroll_y, -25.75);
        assert!(frame.click_edge && frame.mouse_down);
        assert_eq!(frame.access_click, Some(19));
        let next = input.take_frame(Some(normalized()), None);
        assert_eq!(next.mouse, Some(Point::new(4.0, 2.0)));
        assert_eq!(next.scroll_y, 0.0);
        assert!(!next.click_edge);
        assert!(!input.take_frame(None, None).mouse_down);
        assert_eq!(
            input.on_event(WindowEvent::CursorLeft { device_id }, || None),
            InputResponse::NoRedraw
        );
        assert!(input.take_frame(None, None).mouse.is_none());
    }

    #[test]
    fn key_repeat_text_and_paste_have_legacy_semantics() {
        let mut input = WinitInput::default();
        let no_paste = || panic!("clipboard should not be read");
        let code = PhysicalKey::Code;
        let modifiers = |m: ModifiersState| WindowEvent::ModifiersChanged(m.into());
        assert_eq!(
            input.on_event(modifiers(ModifiersState::SHIFT), no_paste),
            InputResponse::NoRedraw
        );
        input.press(code(KeyCode::Tab), true, Some("\t"), no_paste);
        let frame = input.take_frame(None, None);
        assert_eq!(frame.key, Some(KeyAction::BackTab));
        assert!(frame.text.is_empty());
        for (repeat, action) in [(false, Some(KeyAction::Enter)), (true, None)] {
            input.press(code(KeyCode::NumpadEnter), repeat, Some("\r"), no_paste);
            assert_eq!(input.take_frame(None, None).key, action);
        }
        input.press(code(KeyCode::Backspace), true, Some("\u{8}"), no_paste);
        input.press(code(KeyCode::Space), true, Some(" "), no_paste);
        input.press(code(KeyCode::KeyV), false, Some("é\n\r\u{7}"), no_paste);
        input.on_event(modifiers(ModifiersState::CONTROL), no_paste);
        input.press(code(KeyCode::KeyV), false, None, || Some("paste".into()));
        input.press(code(KeyCode::KeyV), true, None, || None);
        let frame = input.take_frame(None, None);
        assert!(frame.backspace);
        assert!(frame.key.is_none());
        assert_eq!(frame.text, " é\n");
        assert_eq!(frame.paste.as_deref(), Some("paste"));
        assert!(!input.take_frame(None, None).has_events());
    }

    #[test]
    fn ime_preedit_persists_but_commit_is_consumed() {
        let mut input = WinitInput::default();
        let preedit = |text: &str| WindowEvent::Ime(Ime::Preedit(text.into(), None));
        let outcome = input.on_event(preedit("日"), || None);
        assert_eq!(outcome, InputResponse::Redraw);
        for _ in 0..2 {
            assert_eq!(
                input.take_frame(None, None).ime_composition.as_deref(),
                Some("日")
            );
        }
        assert_eq!(input.on_event(preedit(""), || None), InputResponse::Redraw);
        assert!(input.take_frame(None, None).ime_composition.is_none());
        input.on_event(preedit("に"), || None);
        input.on_event(WindowEvent::Ime(Ime::Commit("日本".into())), || None);
        let committed = input.take_frame(None, None);
        assert!(committed.ime_composition.is_none());
        assert_eq!(committed.ime_commit.as_deref(), Some("日本"));
        assert!(input.take_frame(None, None).ime_commit.is_none());
    }
}
