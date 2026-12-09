//! Taffy whole-tree solver plugin (feature `taffy-layout`): builds a
//! TaffyTree mirroring the arena, solves once, writes absolute rects.

use irui_core::core::*;
use irui_core::tree::{children, measure_ex, LayoutCache, Node, WidgetRegistry};

fn to_taffy_style(style: &Style) -> taffy::Style {
    use taffy::prelude::*;
    let mut ts = taffy::Style {
        display: if style.grid_cols.is_some() {
            Display::Grid
        } else {
            Display::Flex
        },
        ..Default::default()
    };
    if let Some(cols) = style.grid_cols {
        ts.grid_template_columns = vec![
            GridTemplateComponent::Single(TrackSizingFunction {
                min: MinTrackSizingFunction::AUTO,
                max: MaxTrackSizingFunction::fr(1.0)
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
    fn edges<T: FromLength>(e: Edges) -> taffy::Rect<T> {
        taffy::Rect {
            left: length(e.left),
            right: length(e.right),
            top: length(e.top),
            bottom: length(e.bottom),
        }
    }
    ts.padding = edges(style.padding);
    ts.margin = edges(style.margin);
    ts.flex_grow = style.grow;
    if let Some(w) = style.width {
        ts.size.width = Dimension::length(w);
    }
    if let Some(h) = style.height {
        ts.size.height = Dimension::length(h);
    }
    ts
}

/// Whole-tree arrangement via taffy (feature `taffy-layout`): builds a
/// TaffyTree mirroring the arena (leaf sizes from our cached measure),
/// solves once, and writes absolute rects in DFS order.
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
        map: &mut Vec<(taffy::NodeId, NodeId, usize)>,
        arena: &Arena<Node>,
        idx: usize,
        root: (usize, Size),
        order: &mut Vec<NodeId>,
    ) -> taffy::NodeId {
        let node = arena.get(idx);
        order.push(node.id);
        let mut style = to_taffy_style(&node.style);
        if idx == root.0 {
            style.size = taffy::Size {
                width: taffy::Dimension::length(root.1.w),
                height: taffy::Dimension::length(root.1.h),
            };
        }
        let kids = children(arena, idx);
        let tid = if kids.is_empty() {
            tree.new_leaf(style).expect("taffy leaf")
        } else {
            let ctids: Vec<_> = kids
                .iter()
                .map(|&c| build(tree, map, arena, c, root, order))
                .collect();
            tree.new_with_children(style, &ctids)
                .expect("taffy container")
        };
        map.push((tid, node.id, idx));
        tid
    }
    fn walk(
        tree: &TaffyTree<()>,
        map: &FastMap<taffy::NodeId, NodeId>,
        tid: taffy::NodeId,
        parent: Point,
        rects: &mut FastMap<NodeId, Rect>,
    ) {
        let l = tree.layout(tid).expect("taffy layout");
        let abs = Point::new(parent.x + l.location.x, parent.y + l.location.y);
        if let Some(&id) = map.get(&tid) {
            rects.insert(id, Rect::new(abs.x, abs.y, l.size.width, l.size.height));
        }
        for c in tree.children(tid).unwrap_or_default() {
            walk(tree, map, c, abs, rects);
        }
    }

    let (mut tree, mut entries) = (TaffyTree::<()>::new(), Vec::new());
    tree.disable_rounding();
    let root_tid = build(
        &mut tree,
        &mut entries,
        arena,
        idx,
        (idx, Size::new(rect.w, rect.h)),
        order,
    );
    let map: FastMap<_, _> = entries.iter().map(|&(t, id, _)| (t, id)).collect();
    let arena_idx: FastMap<_, _> = entries.iter().map(|&(t, _, ai)| (t, ai)).collect();
    let _ = tree.compute_layout_with_measure(
        root_tid,
        taffy::Size {
            width: taffy::AvailableSpace::Definite(rect.w),
            height: taffy::AvailableSpace::Definite(rect.h),
        },
        |input, tid, _, _| {
            let (known, avail) = (input.known_dimensions, input.available_space);
            let dim = |a, k: Option<f32>, fb| match a {
                taffy::AvailableSpace::Definite(v) => v,
                _ => k.unwrap_or(fb),
            };
            let size = match arena_idx.get(&tid) {
                Some(&ai) => {
                    let s = measure_ex(
                        arena,
                        interner,
                        text,
                        cache,
                        ai,
                        Size::new(
                            dim(avail.width, known.width, rect.w),
                            dim(avail.height, known.height, rect.h),
                        ),
                        customs,
                    );
                    taffy::Size {
                        width: known.width.unwrap_or(s.w),
                        height: known.height.unwrap_or(s.h),
                    }
                }
                None => taffy::Size {
                    width: known.width.unwrap_or(rect.w),
                    height: known.height.unwrap_or(rect.h),
                },
            };
            let mut out = taffy::tree::LayoutOutput::HIDDEN;
            out.size = size;
            out
        },
    );
    walk(&tree, &map, root_tid, Point::new(rect.x, rect.y), rects);
}
