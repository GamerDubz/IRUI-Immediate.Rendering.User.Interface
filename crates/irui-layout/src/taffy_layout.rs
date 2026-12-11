//! Taffy whole-tree solver plugin (feature `taffy-layout`): builds a
//! TaffyTree mirroring the arena, solves once, writes absolute rects.

use irui_core::core::*;
use irui_core::tree::{measure_ex, LayoutCache, Node, WidgetRegistry};
use taffy::prelude::TraversePartialTree;

fn to_taffy_style(style: &Style) -> taffy::Style {
    use taffy::prelude::*;
    fn edges<T: FromLength>(e: Edges) -> taffy::Rect<T> {
        taffy::Rect {
            left: length(e.left),
            right: length(e.right),
            top: length(e.top),
            bottom: length(e.bottom),
        }
    }
    taffy::Style {
        display: if style.grid_cols.is_some() {
            Display::Grid
        } else {
            Display::Flex
        },
        grid_template_columns: style.grid_cols.map_or_else(Vec::new, |cols| {
            vec![
                GridTemplateComponent::Single(TrackSizingFunction {
                    min: MinTrackSizingFunction::AUTO,
                    max: MaxTrackSizingFunction::fr(1.0),
                });
                cols.max(1)
            ]
        }),
        flex_direction: match style.direction {
            Direction::Row => FlexDirection::Row,
            Direction::Column => FlexDirection::Column,
        },
        align_items: match style.align {
            Align::Start => AlignItems::FLEX_START,
            Align::Center => AlignItems::CENTER,
            Align::End => AlignItems::FLEX_END,
            Align::Stretch => AlignItems::STRETCH,
        },
        justify_content: match style.justify {
            Justify::Start => JustifyContent::FLEX_START,
            Justify::Center => JustifyContent::CENTER,
            Justify::End => JustifyContent::FLEX_END,
            Justify::SpaceBetween => JustifyContent::SPACE_BETWEEN,
        },
        gap: Size {
            width: length(style.gap),
            height: length(style.gap),
        },
        padding: edges(style.padding),
        margin: edges(style.margin),
        flex_grow: style.grow,
        size: Size {
            width: style.width.map_or(Dimension::AUTO, Dimension::length),
            height: style.height.map_or(Dimension::AUTO, Dimension::length),
        },
        min_size: Size {
            width: style
                .min_width
                .map_or(LengthPercentageAuto::AUTO, LengthPercentageAuto::length),
            height: style
                .min_height
                .map_or(LengthPercentageAuto::AUTO, LengthPercentageAuto::length),
        },
        max_size: Size {
            width: style
                .max_width
                .map_or(LengthPercentageAuto::AUTO, LengthPercentageAuto::length),
            height: style
                .max_height
                .map_or(LengthPercentageAuto::AUTO, LengthPercentageAuto::length),
        },
        ..Default::default()
    }
}

/// Whole-tree arrangement via taffy (feature `taffy-layout`): builds a
/// TaffyTree mirroring the arena (leaf sizes from our cached measure),
/// solves once, and writes absolute rects in DFS order.
#[allow(clippy::too_many_arguments)]
pub fn arrange_taffy(
    arena: &Arena<Node>,
    styles: &StyleTable,
    interner: &Interner,
    text: &mut TextCache,
    cache: &mut LayoutCache,
    idx: usize,
    rect: Rect,
    rects: &mut FastMap<NodeId, Rect>,
    order: &mut Vec<NodeId>,
    customs: Option<&WidgetRegistry>,
) {
    arrange_taffy_with(
        arena,
        styles,
        interner,
        text,
        cache,
        idx,
        rect,
        customs,
        |index, rect| {
            let id = arena.get(index).id;
            rects.insert(id, rect);
            order.push(id);
        },
    );
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn arrange_taffy_with(
    arena: &Arena<Node>,
    styles: &StyleTable,
    interner: &Interner,
    text: &mut TextCache,
    cache: &mut LayoutCache,
    idx: usize,
    rect: Rect,
    customs: Option<&WidgetRegistry>,
    mut visit: impl FnMut(usize, Rect),
) {
    use taffy::TaffyTree;
    fn build(
        tree: &mut TaffyTree<usize>,
        arena: &Arena<Node>,
        styles: &StyleTable,
        idx: usize,
        root: (usize, Size),
    ) -> taffy::NodeId {
        let node = arena.get(idx);
        let mut style = to_taffy_style(styles.get(node.style));
        if idx == root.0 {
            style.size = taffy::Size {
                width: taffy::Dimension::length(root.1.w),
                height: taffy::Dimension::length(root.1.h),
            };
        }
        if node.first_child().is_none() {
            tree.new_leaf_with_context(style, idx).expect("taffy leaf")
        } else {
            let mut ctids = Vec::with_capacity(node.child_count as usize);
            let mut cur = node.first_child();
            while let Some(c) = cur {
                ctids.push(build(tree, arena, styles, c, root));
                cur = arena.get(c).next_sibling();
            }
            let tid = tree
                .new_with_children(style, &ctids)
                .expect("taffy container");
            tree.set_node_context(tid, Some(idx))
                .expect("taffy context");
            tid
        }
    }
    fn walk(
        tree: &TaffyTree<usize>,
        tid: taffy::NodeId,
        parent: Point,
        visit: &mut impl FnMut(usize, Rect),
    ) {
        let l = tree.layout(tid).expect("taffy layout");
        let abs = Point::new(parent.x + l.location.x, parent.y + l.location.y);
        if let Some(&ai) = tree.get_node_context(tid) {
            visit(ai, Rect::new(abs.x, abs.y, l.size.width, l.size.height));
        }
        for child in tree.child_ids(tid) {
            walk(tree, child, abs, visit);
        }
    }

    let mut tree = TaffyTree::<usize>::new();
    tree.disable_rounding();
    let root_tid = build(
        &mut tree,
        arena,
        styles,
        idx,
        (idx, Size::new(rect.w, rect.h)),
    );
    let _ = tree.compute_layout_with_measure(
        root_tid,
        taffy::Size {
            width: taffy::AvailableSpace::Definite(rect.w),
            height: taffy::AvailableSpace::Definite(rect.h),
        },
        |input, _, ctx, _| {
            let (known, avail) = (input.known_dimensions, input.available_space);
            let dim = |a, k: Option<f32>, fb| match a {
                taffy::AvailableSpace::Definite(v) => v,
                _ => k.unwrap_or(fb),
            };
            let size = match ctx {
                Some(&mut ai) => {
                    let s = measure_ex(
                        arena,
                        styles,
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
    walk(&tree, root_tid, Point::new(rect.x, rect.y), &mut visit);
}
