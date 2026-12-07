//! Taffy whole-tree solver plugin (feature `taffy-layout`): builds a
//! TaffyTree mirroring the arena, solves once, writes absolute rects.
//! Moved out of `irui-core::tree` by ROADMAP P1.1 slice 2; logic unchanged.

use irui_core::core::*;
use irui_core::tree::{children, measure_ex, LayoutCache, Node, WidgetRegistry};

#[cfg(feature = "taffy-layout")]
fn to_taffy_style(style: &Style, leaf: Option<Size>) -> taffy::Style {
    use taffy::prelude::*;
    let mut ts = taffy::Style::default();
    let dim = |v: Option<f32>| v.map(Dimension::length);
    ts.display = if style.grid_cols.is_some() {
        Display::Grid
    } else {
        Display::Flex
    };
    if let Some(cols) = style.grid_cols {
        ts.grid_template_columns = vec![
            GridTemplateComponent::Single(TrackSizingFunction {
                min: MinTrackSizingFunction::AUTO,
                max: MaxTrackSizingFunction::fr(1.0),
            });
            cols.max(1)
        ];
    }
    ts.flex_direction = match style.direction {
        Direction::Row => FlexDirection::Row,
        Direction::Column => FlexDirection::Column,
    };
    ts.align_items = match style.align {
        Align::Start => AlignItems::FLEX_START,
        Align::Center => AlignItems::CENTER,
        Align::End => AlignItems::FLEX_END,
        Align::Stretch => AlignItems::STRETCH,
    };
    ts.justify_content = match style.justify {
        Justify::Start => JustifyContent::FLEX_START,
        Justify::Center => JustifyContent::CENTER,
        Justify::End => JustifyContent::FLEX_END,
        Justify::SpaceBetween => JustifyContent::SPACE_BETWEEN,
    };
    ts.gap = Size {
        width: length(style.gap),
        height: length(style.gap),
    };
    ts.padding = Rect {
        left: length(style.padding.left),
        right: length(style.padding.right),
        top: length(style.padding.top),
        bottom: length(style.padding.bottom),
    };
    ts.margin = Rect {
        left: length(style.margin.left),
        right: length(style.margin.right),
        top: length(style.margin.top),
        bottom: length(style.margin.bottom),
    };
    ts.flex_grow = style.grow;
    if let Some(s) = leaf {
        ts.size = Size {
            width: length(s.w),
            height: length(s.h),
        };
    }
    if let Some(w) = dim(style.width) {
        ts.size.width = w;
    }
    if let Some(h) = dim(style.height) {
        ts.size.height = h;
    }
    ts
}

/// Whole-tree arrangement via taffy (feature `taffy-layout`): builds a
/// TaffyTree mirroring the arena (leaf sizes from our cached measure),
/// solves once, and writes absolute rects in DFS order.
#[cfg(feature = "taffy-layout")]
#[allow(clippy::too_many_arguments)]
pub fn arrange_taffy(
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
    use taffy::TaffyTree;
    fn build(
        tree: &mut TaffyTree<()>,
        map: &mut Vec<(taffy::NodeId, NodeId)>,
        arena: &Arena<Node>,
        idx: usize,
        map_root: (usize, Size),
    ) -> taffy::NodeId {
        let node = arena.get(idx).clone();
        let kids = children(arena, idx);
        // Leaf intrinsic sizes come from the measure callback at solve time
        // (not baked into the style), so stretch alignment still applies.
        let mut style = to_taffy_style(&node.style, None);
        if idx == map_root.0 {
            // Taffy sizes an auto root to fit-content; our root is the
            // viewport rect by definition.
            style.size = taffy::Size {
                width: taffy::Dimension::length(map_root.1.w),
                height: taffy::Dimension::length(map_root.1.h),
            };
        }
        let tid = if kids.is_empty() {
            tree.new_leaf(style).expect("taffy leaf")
        } else {
            let child_tids: Vec<taffy::NodeId> = kids
                .iter()
                .map(|&c| build(tree, map, arena, c, map_root))
                .collect();
            tree.new_with_children(style, &child_tids)
                .expect("taffy container")
        };
        map.push((tid, node.id));
        tid
    }
    fn walk(
        tree: &TaffyTree<()>,
        map: &FastMap<taffy::NodeId, NodeId>,
        tid: taffy::NodeId,
        parent_abs: Point,
        rects: &mut FastMap<NodeId, Rect>,
    ) {
        let layout = tree.layout(tid).expect("taffy layout");
        let abs = Point::new(
            parent_abs.x + layout.location.x,
            parent_abs.y + layout.location.y,
        );
        if let Some(id) = map.get(&tid) {
            rects.insert(
                *id,
                Rect::new(abs.x, abs.y, layout.size.width, layout.size.height),
            );
        }
        for child in tree.children(tid).unwrap_or_default() {
            walk(tree, map, child, abs, rects);
        }
    }
    // DFS order from the arena itself (paint order).
    fn dfs(arena: &Arena<Node>, idx: usize, order: &mut Vec<NodeId>) {
        order.push(arena.get(idx).id);
        for c in children(arena, idx) {
            dfs(arena, c, order);
        }
    }
    dfs(arena, idx, order);
    let mut tree: TaffyTree<()> = TaffyTree::new();
    let mut pairs: Vec<(taffy::NodeId, NodeId)> = Vec::new();
    let root_tid = build(
        &mut tree,
        &mut pairs,
        arena,
        idx,
        (idx, Size::new(rect.w, rect.h)),
    );
    let map: FastMap<taffy::NodeId, NodeId> = pairs.iter().copied().collect();
    let arena_idx: FastMap<taffy::NodeId, usize> = pairs
        .iter()
        .map(|(tid, id)| {
            let aidx = arena
                .iter_alive()
                .find(|(_, n)| n.id == *id)
                .map(|(i, _)| i)
                .unwrap_or(0);
            (*tid, aidx)
        })
        .collect();
    let _ = tree.compute_layout_with_measure(
        root_tid,
        taffy::Size {
            width: taffy::AvailableSpace::Definite(rect.w),
            height: taffy::AvailableSpace::Definite(rect.h),
        },
        |input, tid, _ctx, _style| {
            let known = input.known_dimensions;
            let available = input.available_space;
            let fallback = Size::new(rect.w, rect.h);
            let mut meas = |aidx: usize| {
                measure_ex(
                    arena,
                    interner,
                    text,
                    cache,
                    aidx,
                    Size::new(
                        match available.width {
                            taffy::AvailableSpace::Definite(v) => v,
                            _ => known.width.unwrap_or(fallback.w),
                        },
                        match available.height {
                            taffy::AvailableSpace::Definite(v) => v,
                            _ => known.height.unwrap_or(fallback.h),
                        },
                    ),
                    customs,
                )
            };
            let size = match arena_idx.get(&tid) {
                Some(&aidx) => {
                    let s = meas(aidx);
                    taffy::Size {
                        width: known.width.unwrap_or(s.w),
                        height: known.height.unwrap_or(s.h),
                    }
                }
                None => taffy::Size {
                    width: known.width.unwrap_or(fallback.w),
                    height: known.height.unwrap_or(fallback.h),
                },
            };
            let mut out = taffy::tree::LayoutOutput::HIDDEN;
            out.size = size;
            out
        },
    );
    walk(&tree, &map, root_tid, Point::new(rect.x, rect.y), rects);
}
