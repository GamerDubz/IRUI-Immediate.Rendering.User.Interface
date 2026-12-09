//! Shared AppKit/UIKit bookkeeping, with no Objective-C or window lifecycle.

use irui_core::core::{FastMap, NodeId};
use irui_core::tree::Kind;
use std::collections::VecDeque;

const MAX_PENDING: usize = 64;

#[derive(Debug, Default)]
pub(super) struct ControlEvents {
    buttons: FastMap<usize, NodeId>,
    pending: VecDeque<NodeId>,
    pub(super) edits: FastMap<usize, Edit>,
    changed: VecDeque<NodeId>,
    sliders: FastMap<usize, NodeId>,
    slider_changed: VecDeque<NodeId>,
}

#[derive(Debug)]
pub(super) struct Edit {
    pub(super) id: NodeId,
    pub(super) bound: bool,
}

impl ControlEvents {
    pub(super) fn register(&mut self, key: usize, kind: Kind, id: NodeId) {
        match kind {
            Kind::Button | Kind::Checkbox => {
                self.buttons.insert(key, id);
            }
            Kind::TextInput => {
                self.edits.insert(key, Edit { id, bound: false });
            }
            Kind::Slider => {
                self.sliders.insert(key, id);
            }
            _ => {}
        }
    }

    pub(super) fn remove(&mut self, key: usize, id: NodeId) {
        self.buttons.remove(&key);
        self.pending.retain(|&pending| pending != id);
        self.edits.remove(&key);
        self.changed.retain(|&changed| changed != id);
        self.sliders.remove(&key);
        self.slider_changed.retain(|&changed| changed != id);
    }

    pub(super) fn click(&mut self, key: usize) {
        if let Some(&id) = self.buttons.get(&key) {
            if self.pending.len() < MAX_PENDING {
                self.pending.push_back(id);
            }
        }
    }

    pub(super) fn bind_edit(&mut self, key: usize, id: NodeId) {
        if let Some(edit) = self.edits.get_mut(&key) {
            edit.bound = true;
            self.changed.retain(|&changed| changed != id);
        }
    }

    pub(super) fn text_edited(&mut self, key: usize) {
        if let Some(edit) = self.edits.get(&key) {
            if edit.bound && !self.changed.contains(&edit.id) {
                self.changed.push_back(edit.id);
            }
        }
    }

    pub(super) fn slider_moved(&mut self, key: usize) {
        if let Some(&id) = self.sliders.get(&key) {
            if !self.slider_changed.contains(&id) {
                self.slider_changed.push_back(id);
            }
        }
    }

    pub(super) fn next_click(&mut self) -> Option<NodeId> {
        self.pending.pop_front()
    }

    pub(super) fn next_edit(&mut self) -> Option<NodeId> {
        self.changed.pop_front()
    }

    pub(super) fn next_slider(&mut self) -> Option<NodeId> {
        self.slider_changed.pop_front()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn removal_and_text_rebinding_discard_stale_native_events() {
        let mut events = ControlEvents::default();
        events.register(1, Kind::Checkbox, 1);
        events.click(1);
        events.remove(1, 1);
        events.click(1);
        assert_eq!(events.next_click(), None);

        events.register(2, Kind::TextInput, 2);
        events.text_edited(2);
        assert_eq!(events.next_edit(), None);
        events.bind_edit(2, 2);
        events.text_edited(2);
        events.text_edited(2);
        assert_eq!(events.next_edit(), Some(2));
        events.text_edited(2);
        events.bind_edit(2, 2);
        assert_eq!(events.next_edit(), None);

        events.register(3, Kind::Slider, 3);
        events.slider_moved(3);
        events.slider_moved(3);
        assert_eq!(
            [events.next_slider(), events.next_slider()],
            [Some(3), None]
        );
    }
}
