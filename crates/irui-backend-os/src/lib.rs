//! # irui-backend-os — IRUI Layer 4, native OS projector
//!
//! The platform-neutral [`Projector`] compares arena snapshots and forwards
//! changes to a [`NativeHost`]. The Win32 host (feature `windows`), the
//! AppKit host (feature `appkit`), the GTK4 host (feature `gtk`), and the
//! UIKit host (feature `uikit`) project controls and expose native events
//! for the application to consume.

// Every unsafe block in the native hosts states why it is sound. Tests drive
// the same FFI directly and are exempt.
#![cfg_attr(not(test), warn(clippy::undocumented_unsafe_blocks))]

use irui_core::core::NodeId;
use irui_core::tree::NodeSnapshot;
use std::collections::BTreeMap;

/// A native widget surface the projector can mutate. Called ONLY
/// for nodes the snapshot diff touched (changed properties only):
/// `upsert` creates or fully updates one widget's text/rect/value,
/// `remove` destroys it.
pub trait NativeHost {
    fn upsert(&mut self, node: &NodeSnapshot);
    fn remove(&mut self, id: NodeId);
}

/// Snapshot-diffing projector over any [`NativeHost`]. Holds the
/// consumer-side mirror state and forwards only diffs to the host.
pub struct Projector<H: NativeHost> {
    host: H,
    state: BTreeMap<NodeId, NodeSnapshot>,
}

impl<H: NativeHost> Projector<H> {
    pub fn new(host: H, _viewport: (f32, f32)) -> Self {
        Self {
            host,
            state: BTreeMap::new(),
        }
    }

    pub fn host(&mut self) -> &mut H {
        &mut self.host
    }

    pub fn state(&self) -> &BTreeMap<NodeId, NodeSnapshot> {
        &self.state
    }

    /// Project a new arena snapshot onto the host. Native controls repaint
    /// themselves, so there is no need to build a damage list.
    pub fn apply_snapshot(&mut self, snapshot: &[NodeSnapshot]) {
        let current: BTreeMap<_, _> = snapshot.iter().map(|node| (node.id, node)).collect();
        let removals: Vec<_> = self
            .state
            .keys()
            .copied()
            .filter(|id| !current.contains_key(id))
            .collect();
        for id in &removals {
            self.host.remove(*id);
        }
        let parent_origin = |parent: &NodeSnapshot| (parent.rect.x, parent.rect.y);
        let mut changed = Vec::new();
        for node in snapshot {
            let node_changed = self.state.get(&node.id) != Some(node);
            let parent_moved = node.parent.is_some_and(|id| {
                self.state.get(&id).map(parent_origin)
                    != current.get(&id).map(|parent| parent_origin(parent))
            });
            if node_changed || parent_moved {
                self.host.upsert(node);
            }
            if node_changed {
                changed.push(node);
            }
        }
        for id in removals {
            self.state.remove(&id);
        }
        for node in changed {
            self.state.insert(node.id, node.clone());
        }
    }
}

#[cfg(all(feature = "windows", target_os = "windows"))]
pub mod windows_host;

#[cfg(any(
    test,
    all(feature = "appkit", target_os = "macos"),
    all(feature = "uikit", any(target_os = "ios", target_os = "tvos")),
))]
mod apple_control_events;

#[cfg(all(feature = "appkit", target_os = "macos"))]
pub mod apple_host;

#[cfg(all(feature = "gtk", target_os = "linux"))]
pub mod gtk_host;

#[cfg(all(feature = "uikit", any(target_os = "ios", target_os = "tvos")))]
pub mod uikit_host;

#[cfg(test)]
mod tests {
    use super::*;
    use irui_core::core::{Rect, Style};
    use irui_core::tree::Kind;

    #[derive(Default)]
    struct RecordingHost {
        calls: Vec<String>,
    }
    impl NativeHost for RecordingHost {
        fn upsert(&mut self, node: &NodeSnapshot) {
            self.calls.push(format!("upsert:{}:{}", node.id, node.text));
        }
        fn remove(&mut self, id: NodeId) {
            self.calls.push(format!("remove:{id}"));
        }
    }

    fn snap(id: u64, parent: Option<u64>, kind: Kind, text: &str) -> NodeSnapshot {
        NodeSnapshot {
            id,
            parent,
            sibling_index: 0,
            kind,
            text: text.to_owned(),
            rect: Rect::new(0.0, 0.0, 10.0, 10.0),
            style: Style::default(),
            value: 0.0,
            checked: false,
        }
    }

    #[test]
    fn moving_a_parent_repositions_its_child_at_the_same_absolute_origin() {
        let mut projector = Projector::new(RecordingHost::default(), (200.0, 100.0));
        let mut nodes = [
            snap(1, None, Kind::Container, ""),
            snap(2, Some(1), Kind::Label, "child"),
        ];
        projector.apply_snapshot(&nodes);
        projector.host().calls.clear();
        nodes[0].rect.x = 4.0;
        projector.apply_snapshot(&nodes);
        assert_eq!(projector.host().calls, ["upsert:1:", "upsert:2:child"]);
    }

    #[test]
    fn projector_only_forwards_diffs() {
        let root = snap(1, None, Kind::Container, "");
        let label = snap(2, Some(1), Kind::Label, "hello");
        let btn = snap(3, Some(1), Kind::Button, "ok");
        let mut p = Projector::new(RecordingHost::default(), (300.0, 100.0));
        p.apply_snapshot(&[root.clone(), label.clone(), btn.clone()]);
        assert_eq!(
            p.host().calls.len(),
            3,
            "initial: create all: {:?}",
            p.host().calls
        );

        p.host().calls.clear();
        p.apply_snapshot(&[root.clone(), label.clone(), btn.clone()]);
        assert!(p.host().calls.is_empty());

        // One text change -> exactly one upsert, nothing else.
        let mut label2 = label.clone();
        label2.text = "changed".to_owned();
        p.host().calls.clear();
        p.apply_snapshot(&[root.clone(), label2, btn.clone()]);
        assert_eq!(p.host().calls, vec!["upsert:2:changed"]);

        // Removal -> exactly one remove.
        p.host().calls.clear();
        p.apply_snapshot(&[root, btn]);
        assert_eq!(p.host().calls, vec!["remove:2"]);
        assert_eq!(p.state().len(), 2);
    }
}
