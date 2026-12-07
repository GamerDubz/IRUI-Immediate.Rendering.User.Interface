//! # irui-core — IRUI Layer 2, the universal brain
//!
//! Geometry, the slab arena + style interner + signals, flex layout with
//! the structural-hash skip gate, own-hash diff/damage, the batched scene
//! and `GpuDevice` seam, the CPU rasterizer, animation springs and the
//! task executor. Extracted from the single `irui` crate by ROADMAP P1.1
//! slice 1 (behaviour unchanged); the `irui` facade re-exports every item
//! here at its original path.
//!
//! Dependency-free (AGENTS.md invariant 1): no dependencies at all —
//! solver plugins live in `irui-layout` (P1.1 slice 2).
//!
//! `#![no_std]` + `alloc` (P1.2): the default `std` feature adds only
//! the std-gated surface (thread-local signal registries, `FileDialog`,
//! PPM/terminal io). `--no-default-features` builds pure no_std+alloc
//! for single-threaded targets (wasm32/MCU); every workspace consumer
//! enables the default `std` feature.

#![no_std]

#[cfg_attr(not(feature = "std"), macro_use)]
extern crate alloc;
#[cfg(feature = "std")]
#[macro_use]
extern crate std;

pub mod anim;
pub mod backend;
pub mod core;
pub mod executor;
pub mod geom;
pub mod render;
pub mod tree;

pub use anim::{Easing, Keyframes, Spring};
pub use backend::{Frame, IRUIBackend};
#[cfg(feature = "std")]
pub use core::FileDialog;
pub use core::{
    char_advance, deps_changed, fnv1a, mix_u64, register_wakeup, shape_text, signal_version, track,
    visual_order, wrap_lines, Align, Arena, BuildFastHasher, Clipboard, Color, DefaultTextSystem,
    Direction, Edges, FastHasher, FastMap, GenHandle, Glyph, GlyphImage, InternId, Interner,
    Justify, KeyAction, NodeId, OutlineCmd, Point, Rect, ShapedText, Signal, Size, Style,
    TextCache, TextEditor, TextSystem,
};
pub use executor::{Executor, TaskId};
#[cfg(feature = "std")]
pub use render::TerminalDevice;
pub use render::{batch, Batch, BatchKind, CpuRenderer, DisplayItem, GpuDevice, NullGpu, TextItem};
pub use tree::{
    arrange_ex, build_scene_ex, capture_subtree, diff, hash_subtree, measure, measure_ex,
    AccessInfo, AccessNode, AccessRole, CustomWidget, Damage, Kind, LayoutCache, Node, Retained,
    SpatialIndex, WidgetEvent, WidgetRegistry,
};
#[cfg(feature = "persistent-arena")]
pub use tree::{build_scene_persistent, PrevScene};
