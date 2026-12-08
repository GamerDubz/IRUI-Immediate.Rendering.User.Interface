//! # irui-layout — IRUI Layer 3, swappable solver plugins
//!
//! Text/layout engines behind the `irui-core` seams: cosmic-text shaping
//! (`shaped-text`), parley measurement (`parley-text`), the ropey editor
//! buffer (`rope`) and the taffy whole-tree solver (`taffy-layout`).
//! Extracted from the single `irui` crate by ROADMAP P1.1 slice 2
//! (behaviour unchanged); the `irui` facade re-exports every item at its
//! original path. The built-in flex/grid solver stays in `irui-core` as
//! the dependency-free default.
//!
//! The one core-facing layout seam is [`arrange`] (P1.3): front-ends
//! call it once and never know which solver ran — taffy under
//! `taffy-layout`, the built-in solver otherwise. Text goes through
//! core's `TextSystem` trait; cosmic/parley above are its plugins
//! (selected via `App::set_text_system`, default = core bitmap).

use irui_core::core::{Arena, FastMap, Interner, NodeId, Rect, TextCache};
use irui_core::tree::{LayoutCache, Node, WidgetRegistry};

#[cfg(feature = "grapheme")]
pub mod grapheme;
#[cfg(feature = "kasuari-layout")]
pub mod kasuari_layout;
#[cfg(feature = "parley-text")]
pub mod parley_text;
#[cfg(feature = "rope")]
pub mod rope_editor;
#[cfg(feature = "shaped-text")]
pub mod shaping;
#[cfg(feature = "taffy-layout")]
pub mod taffy_layout;

/// Whether this build uses the built-in layout solver.
pub const USES_BUILT_IN_LAYOUT: bool =
    !cfg!(any(feature = "taffy-layout", feature = "kasuari-layout"));

/// Arrange the subtree at `idx` into absolute `rects`/`order` (DFS paint
/// order). The single layout entry point for front-ends: taffy
/// whole-tree solve under `taffy-layout`, built-in flex/grid otherwise.
/// Both measure through the shared caches, so unchanged subtrees cost
/// a cache hit; the caller's structural-hash gate skips this entirely
/// on unchanged frames.
#[allow(clippy::too_many_arguments)]
pub fn arrange(
    arena: &Arena<Node>,
    interner: &Interner,
    text: &mut TextCache,
    cache: &mut LayoutCache,
    idx: usize,
    rect: Rect,
    rects: &mut FastMap<NodeId, Rect>,
    order: &mut Vec<NodeId>,
    customs: Option<&WidgetRegistry>,
) {
    // Precedence: taffy > kasuari > built-in (all-features builds keep
    // taffy's tested behaviour; kasuari-only builds exercise it).
    #[cfg(feature = "taffy-layout")]
    taffy_layout::arrange_taffy(
        arena, interner, text, cache, idx, rect, rects, order, customs,
    );
    #[cfg(all(feature = "kasuari-layout", not(feature = "taffy-layout")))]
    kasuari_layout::arrange_kasuari(
        arena, interner, text, cache, idx, rect, rects, order, customs,
    );
    #[cfg(not(any(feature = "taffy-layout", feature = "kasuari-layout")))]
    irui_core::tree::arrange_ex(
        arena, interner, text, cache, idx, rect, rects, order, customs,
    );
}
