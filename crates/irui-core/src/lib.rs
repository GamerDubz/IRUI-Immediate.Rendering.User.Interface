//! # irui-core — IRUI Layer 2, the universal brain
//!
//! Geometry, the slab arena + style interner + signals, flex layout with
//! the structural-hash skip gate, own-hash diff/damage, the batched scene
//! and `GpuDevice` seam, the CPU rasterizer, animation springs and the
//! task executor. Extracted from the single `irui` crate by ROADMAP P1.1
//! slice 1 (behaviour unchanged); the `irui` facade re-exports every item
//! here at its original path.
//!
//! Dependency-free by default (AGENTS.md invariant 1): the only optional
//! dependency is `taffy` behind `taffy-layout`, pending its move to
//! `irui-layout` in P1.3. `no_std` conversion is P1.2.

pub mod anim;
pub mod core;
pub mod executor;
pub mod geom;
pub mod render;
pub mod tree;

pub use anim::{Easing, Keyframes, Spring};
pub use core::{
    char_advance, deps_changed, fnv1a, mix_u64, register_wakeup, shape_text, signal_version, track,
    visual_order, wrap_lines, Align, Arena, BuildFastHasher, Clipboard, Color, DefaultTextSystem,
    Direction, Edges, FastHasher, FastMap, FileDialog, GenHandle, Glyph, GlyphImage, InternId,
    Interner, Justify, KeyAction, NodeId, OutlineCmd, Point, Rect, ShapedText, Signal, Size, Style,
    TextCache, TextEditor, TextSystem,
};
pub use executor::{Executor, TaskId};
pub use render::{
    batch, Batch, BatchKind, CpuRenderer, DisplayItem, GpuDevice, NullGpu, TerminalDevice, TextItem,
};
pub use tree::{
    arrange_ex, build_scene_ex, capture_subtree, diff, hash_subtree, measure, measure_ex,
    AccessInfo, AccessNode, AccessRole, CustomWidget, Damage, Kind, LayoutCache, Node, Retained,
    SpatialIndex, WidgetEvent, WidgetRegistry,
};
#[cfg(feature = "persistent-arena")]
pub use tree::{build_scene_persistent, PrevScene};
