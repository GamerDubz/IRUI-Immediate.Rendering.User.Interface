//! kasuari linear-constraint solver plugin (feature `kasuari-layout`,
//! P3.5 evaluation): solves each container's children as a Cassowary
//! system — direction, gap, padding, explicit/measured sizes, grow
//! distribution, justify and align — behind the same `arrange` seam as
//! the built-in solver and taffy. Grid containers and margined children
//! fall back to the built-in solver for that subtree; see PLAN.md P3.5.

use irui_core::core::*;
use irui_core::tree::{arrange_ex, children, measure_ex, LayoutCache, Node, WidgetRegistry};
use kasuari::WeightedRelation::*;
use kasuari::{Expression, Solver, Strength, Variable};

struct Kid {
    idx: usize,
    x: Variable,
    y: Variable,
    w: Variable,
    h: Variable,
    explicit_main: Option<f64>,
    explicit_cross: Option<f64>,
    measured_main: f64,
    measured_cross: f64,
    grow: f64,
}

fn sum_expr(vars: &[Variable]) -> Expression {
    vars.iter()
        .fold(Expression::from(0.0), |acc, v| acc + Expression::from(*v))
}

/// Arrange via per-container kasuari solves (feature `kasuari-layout`).
#[allow(clippy::too_many_arguments)]
pub fn arrange_kasuari(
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
    let node = arena.get(idx);
    order.push(node.id);
    rects.insert(node.id, rect);
    let kids = children(arena, idx);
    if kids.is_empty() {
        return;
    }
    let unsupported = node.style.grid_cols.is_some()
        || kids.iter().any(|&c| {
            let m = &arena.get(c).style.margin;
            m.left != 0.0 || m.right != 0.0 || m.top != 0.0 || m.bottom != 0.0
        });
    if unsupported {
        // Built-in solver redoes this subtree (including this node).
        order.pop();
        rects.remove(&node.id);
        arrange_ex(
            arena, interner, text, cache, idx, rect, rects, order, customs,
        );
        return;
    }

    let style = node.style.clone();
    let pad = &style.padding;
    let content = Rect::new(
        rect.x + pad.left,
        rect.y + pad.top,
        (rect.w - pad.left - pad.right).max(0.0),
        (rect.h - pad.top - pad.bottom).max(0.0),
    );
    let row = style.direction == Direction::Row;
    let avail = Size::new(content.w, content.h);

    let mut solver = Solver::new();
    let mut vars: Vec<Kid> = Vec::with_capacity(kids.len());
    for &kid_idx in &kids {
        let kid = arena.get(kid_idx);
        let measured = measure_ex(arena, interner, text, cache, kid_idx, avail, customs);
        let (explicit_main, explicit_cross, measured_main, measured_cross) = if row {
            (
                kid.style.width.map(f64::from),
                kid.style.height.map(f64::from),
                f64::from(measured.w),
                f64::from(measured.h),
            )
        } else {
            (
                kid.style.height.map(f64::from),
                kid.style.width.map(f64::from),
                f64::from(measured.h),
                f64::from(measured.w),
            )
        };
        vars.push(Kid {
            idx: kid_idx,
            x: Variable::new(),
            y: Variable::new(),
            w: Variable::new(),
            h: Variable::new(),
            explicit_main,
            explicit_cross,
            measured_main,
            measured_cross,
            grow: f64::from(kid.style.grow),
        });
    }

    // Axis views over the same four variables per child.
    let main_pos = |k: &Kid| if row { k.x } else { k.y };
    let main_size = |k: &Kid| if row { k.w } else { k.h };
    let cross_pos = |k: &Kid| if row { k.y } else { k.x };
    let cross_size = |k: &Kid| if row { k.h } else { k.w };
    let (main_start, cross_start, main_len, cross_len) = if row {
        (
            f64::from(content.x),
            f64::from(content.y),
            f64::from(content.w),
            f64::from(content.h),
        )
    } else {
        (
            f64::from(content.y),
            f64::from(content.x),
            f64::from(content.h),
            f64::from(content.w),
        )
    };
    let gap = f64::from(style.gap);
    let n = vars.len();
    let gaps_total = gap * (n - 1) as f64;
    let mut constraints = Vec::new();

    // Main-axis sizes: explicit required, measured strong, grow shared.
    let total_grow: f64 = vars.iter().map(|k| k.grow).sum();
    let grow_vars: Vec<Variable> = vars
        .iter()
        .filter(|k| k.grow > 0.0)
        .map(&main_size)
        .collect();
    for kid in &vars {
        constraints.push(main_size(kid) | GE(Strength::REQUIRED) | 0.0);
        if let Some(v) = kid.explicit_main {
            constraints.push(main_size(kid) | EQ(Strength::REQUIRED) | v);
        } else if kid.grow <= 0.0 {
            constraints.push(main_size(kid) | EQ(Strength::STRONG) | kid.measured_main);
        }
    }
    if total_grow > 0.0 {
        let all_sizes: Vec<Variable> = vars.iter().map(&main_size).collect();
        constraints.push(sum_expr(&all_sizes) | EQ(Strength::REQUIRED) | (main_len - gaps_total));
        let grow_sum = sum_expr(&grow_vars);
        for kid in vars.iter().filter(|k| k.grow > 0.0) {
            constraints.push(
                (Expression::from(main_size(kid)) * total_grow - grow_sum.clone() * kid.grow)
                    | EQ(Strength::REQUIRED)
                    | 0.0,
            );
        }
    }

    // Main-axis positions from justify.
    let all_sizes: Vec<Variable> = vars.iter().map(&main_size).collect();
    let size_sum = sum_expr(&all_sizes);
    let between = Variable::new();
    match style.justify {
        Justify::Start => {
            constraints.push(main_pos(&vars[0]) | EQ(Strength::REQUIRED) | main_start);
        }
        Justify::Center => {
            constraints.push(
                (Expression::from(main_pos(&vars[0])) * 2.0 + size_sum.clone())
                    | EQ(Strength::REQUIRED)
                    | (2.0 * main_start + main_len - gaps_total),
            );
        }
        Justify::End => {
            constraints.push(
                (Expression::from(main_pos(&vars[0])) + size_sum.clone())
                    | EQ(Strength::REQUIRED)
                    | (main_start + main_len - gaps_total),
            );
        }
        Justify::SpaceBetween if n > 1 => {
            constraints.push(main_pos(&vars[0]) | EQ(Strength::REQUIRED) | main_start);
            constraints.push(
                (Expression::from(main_pos(&vars[n - 1]))
                    + Expression::from(main_size(&vars[n - 1])))
                    | EQ(Strength::REQUIRED)
                    | (main_start + main_len),
            );
        }
        Justify::SpaceBetween => {
            constraints.push(main_pos(&vars[0]) | EQ(Strength::REQUIRED) | main_start);
        }
    }
    for pair in vars.windows(2) {
        let (prev, next) = (&pair[0], &pair[1]);
        if style.justify == Justify::SpaceBetween && n > 1 {
            constraints.push(
                Expression::from(main_pos(next))
                    | EQ(Strength::REQUIRED)
                    | (Expression::from(main_pos(prev))
                        + Expression::from(main_size(prev))
                        + Expression::from(between)),
            );
        } else {
            constraints.push(
                Expression::from(main_pos(next))
                    | EQ(Strength::REQUIRED)
                    | (Expression::from(main_pos(prev)) + Expression::from(main_size(prev)) + gap),
            );
        }
    }

    // Cross-axis sizes and positions from align.
    for kid in &vars {
        if let Some(v) = kid.explicit_cross {
            constraints.push(cross_size(kid) | EQ(Strength::REQUIRED) | v);
        } else if style.align == Align::Stretch {
            constraints.push(cross_size(kid) | EQ(Strength::REQUIRED) | cross_len);
        } else {
            constraints.push(cross_size(kid) | EQ(Strength::STRONG) | kid.measured_cross);
        }
        match style.align {
            Align::Start | Align::Stretch => {
                constraints.push(cross_pos(kid) | EQ(Strength::REQUIRED) | cross_start);
            }
            Align::Center => {
                constraints.push(
                    (Expression::from(cross_pos(kid)) * 2.0 + Expression::from(cross_size(kid)))
                        | EQ(Strength::REQUIRED)
                        | (2.0 * cross_start + cross_len),
                );
            }
            Align::End => {
                constraints.push(
                    (Expression::from(cross_pos(kid)) + Expression::from(cross_size(kid)))
                        | EQ(Strength::REQUIRED)
                        | (cross_start + cross_len),
                );
            }
        }
    }

    if solver.add_constraints(constraints).is_err() {
        order.pop();
        rects.remove(&node.id);
        arrange_ex(
            arena, interner, text, cache, idx, rect, rects, order, customs,
        );
        return;
    }

    let solved: Vec<(usize, Rect)> = vars
        .iter()
        .map(|k| {
            let r = Rect::new(
                solver.get_value(k.x) as f32,
                solver.get_value(k.y) as f32,
                (solver.get_value(k.w) as f32).max(0.0),
                (solver.get_value(k.h) as f32).max(0.0),
            );
            (k.idx, r)
        })
        .collect();
    for (kid_idx, kid_rect) in solved {
        arrange_kasuari(
            arena, interner, text, cache, kid_idx, kid_rect, rects, order, customs,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use irui_core::tree::Kind;

    fn link(arena: &mut Arena<Node>, parent: usize, child: usize) {
        {
            let p = arena.get_mut(parent);
            if p.first_child.is_none() {
                p.first_child = Some(child);
            }
            p.last_child = Some(child);
            p.child_count += 1;
        }
    }

    fn leaf(arena: &mut Arena<Node>, id: u64, style: Style) -> usize {
        let mut node = Node::new(id, Kind::Label);
        node.style = style;
        arena.alloc(node)
    }

    fn root(arena: &mut Arena<Node>, style: Style, kids: &[usize]) -> usize {
        let mut node = Node::new(1, Kind::Container);
        node.style = style;
        let root_idx = arena.alloc(node);
        let mut prev: Option<usize> = None;
        for &kid in kids {
            link(arena, root_idx, kid);
            if let Some(p) = prev {
                arena.get_mut(p).next_sibling = Some(kid);
            }
            prev = Some(kid);
        }
        root_idx
    }

    fn solve(arena: &Arena<Node>, root_idx: usize, w: f32, h: f32) -> FastMap<NodeId, Rect> {
        let interner = Interner::new();
        let mut text = TextCache::default();
        let mut cache = LayoutCache::default();
        let mut rects = FastMap::default();
        let mut order = Vec::new();
        arrange_kasuari(
            arena,
            &interner,
            &mut text,
            &mut cache,
            root_idx,
            Rect::new(0.0, 0.0, w, h),
            &mut rects,
            &mut order,
            None,
        );
        rects
    }

    fn sized(w: f32, h: f32) -> Style {
        Style::default().size(w, h)
    }

    #[test]
    fn row_places_fixed_children_with_gap_and_padding() {
        let mut arena = Arena::default();
        let a = leaf(&mut arena, 2, sized(30.0, 10.0));
        let b = leaf(&mut arena, 3, sized(20.0, 10.0));
        let style = Style::default().row().gap(5.0).padding_all(10.0);
        let r = root(&mut arena, style, &[a, b]);
        let rects = solve(&arena, r, 200.0, 100.0);
        assert_eq!(rects[&2], Rect::new(10.0, 10.0, 30.0, 10.0));
        assert_eq!(rects[&3], Rect::new(45.0, 10.0, 20.0, 10.0));
    }

    #[test]
    fn grow_splits_remaining_space_proportionally() {
        let mut arena = Arena::default();
        let fixed = leaf(&mut arena, 2, sized(40.0, 10.0));
        let g1 = leaf(&mut arena, 3, Style::default().grow(1.0).height(10.0));
        let g2 = leaf(&mut arena, 4, Style::default().grow(3.0).height(10.0));
        let r = root(&mut arena, Style::default().row(), &[fixed, g1, g2]);
        let rects = solve(&arena, r, 200.0, 50.0);
        assert_eq!(rects[&2].w, 40.0);
        assert!(
            (rects[&3].w - 40.0).abs() < 0.01,
            "1/4 of 160: {}",
            rects[&3].w
        );
        assert!(
            (rects[&4].w - 120.0).abs() < 0.01,
            "3/4 of 160: {}",
            rects[&4].w
        );
        assert_eq!(rects[&3].x, 40.0);
        assert_eq!(rects[&4].x, 80.0);
    }

    #[test]
    fn overflowing_fixed_child_does_not_push_later_grow_children_backwards() {
        let mut arena = Arena::default();
        let fixed = leaf(&mut arena, 2, sized(150.0, 10.0));
        let first = leaf(&mut arena, 3, Style::default().grow(1.0).height(10.0));
        let second = leaf(&mut arena, 4, Style::default().grow(1.0).height(10.0));
        let root = root(&mut arena, Style::default().row(), &[fixed, first, second]);
        let rects = solve(&arena, root, 100.0, 50.0);
        assert_eq!(rects[&3].x, 150.0);
        assert!(rects[&4].x >= rects[&3].right());
    }

    #[test]
    fn justify_and_align_center_end_and_space_between() {
        let mut arena = Arena::default();
        let a = leaf(&mut arena, 2, sized(20.0, 10.0));
        let b = leaf(&mut arena, 3, sized(20.0, 10.0));
        let centered = Style::default()
            .row()
            .justify(Justify::Center)
            .align(Align::Center);
        let r = root(&mut arena, centered, &[a, b]);
        let rects = solve(&arena, r, 100.0, 50.0);
        assert_eq!(rects[&2], Rect::new(30.0, 20.0, 20.0, 10.0));
        assert_eq!(rects[&3], Rect::new(50.0, 20.0, 20.0, 10.0));

        let mut arena = Arena::default();
        let a = leaf(&mut arena, 2, sized(20.0, 10.0));
        let b = leaf(&mut arena, 3, sized(20.0, 10.0));
        let between = Style::default()
            .row()
            .justify(Justify::SpaceBetween)
            .align(Align::End);
        let r = root(&mut arena, between, &[a, b]);
        let rects = solve(&arena, r, 100.0, 50.0);
        assert_eq!(rects[&2], Rect::new(0.0, 40.0, 20.0, 10.0));
        assert_eq!(rects[&3], Rect::new(80.0, 40.0, 20.0, 10.0));
    }

    #[test]
    fn column_stretch_fills_cross_axis() {
        let mut arena = Arena::default();
        let a = leaf(&mut arena, 2, Style::default().height(15.0));
        let r = root(&mut arena, Style::default().align(Align::Stretch), &[a]);
        let rects = solve(&arena, r, 120.0, 60.0);
        assert_eq!(rects[&2], Rect::new(0.0, 0.0, 120.0, 15.0));
    }
}
