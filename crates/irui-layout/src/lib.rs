//! Layer 3 swappable layout and text solver plugins.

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

pub const USES_BUILT_IN_LAYOUT: bool =
    !cfg!(any(feature = "taffy-layout", feature = "kasuari-layout"));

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
