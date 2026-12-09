//! kasuari linear-constraint solver plugin (feature `kasuari-layout`): solves each container's children as a Cassowary
//! system — direction, gap, padding, explicit/measured sizes, grow
//! distribution, justify and align — behind the same `arrange` seam as
//! the built-in solver and taffy. Grid containers and margined children
//! fall back to the built-in solver for that subtree.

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
    exp_main: Option<f64>,
    exp_cross: Option<f64>,
    meas_main: f64,
    meas_cross: f64,
    grow: f64,
}

fn sum_expr(vars: &[Variable]) -> Expression {
    vars.iter()
        .fold(Expression::from(0.0), |a, v| a + Expression::from(*v))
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
    let fallback = |order: &mut Vec<NodeId>,
                    rects: &mut FastMap<NodeId, Rect>,
                    text: &mut TextCache,
                    cache: &mut LayoutCache| {
        order.pop();
        rects.remove(&node.id);
        arrange_ex(
            arena, interner, text, cache, idx, rect, rects, order, customs,
        );
    };
    if node.style.grid_cols.is_some()
        || kids
            .iter()
            .any(|&c| arena.get(c).style.margin != Edges::ZERO)
    {
        return fallback(order, rects, text, cache);
    }

    let style = &node.style;
    let pad = &style.padding;
    let content = Rect::new(
        rect.x + pad.left,
        rect.y + pad.top,
        (rect.w - pad.horizontal()).max(0.0),
        (rect.h - pad.vertical()).max(0.0),
    );
    let (row, avail) = (
        style.direction == Direction::Row,
        Size::new(content.w, content.h),
    );
    let vars: Vec<Kid> = kids
        .iter()
        .map(|&ki| {
            let kid = arena.get(ki);
            let m = measure_ex(arena, interner, text, cache, ki, avail, customs);
            let (exp_main, exp_cross, meas_main, meas_cross) = if row {
                (
                    kid.style.width.map(f64::from),
                    kid.style.height.map(f64::from),
                    f64::from(m.w),
                    f64::from(m.h),
                )
            } else {
                (
                    kid.style.height.map(f64::from),
                    kid.style.width.map(f64::from),
                    f64::from(m.h),
                    f64::from(m.w),
                )
            };
            Kid {
                idx: ki,
                x: Variable::new(),
                y: Variable::new(),
                w: Variable::new(),
                h: Variable::new(),
                exp_main,
                exp_cross,
                meas_main,
                meas_cross,
                grow: f64::from(kid.style.grow),
            }
        })
        .collect();

    let mp = |k: &Kid| if row { k.x } else { k.y };
    let ms = |k: &Kid| if row { k.w } else { k.h };
    let cp = |k: &Kid| if row { k.y } else { k.x };
    let cs = |k: &Kid| if row { k.h } else { k.w };
    let (m0, c0, mlen, clen) = if row {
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
    let (gap, n) = (f64::from(style.gap), vars.len());
    let gaps_total = gap * (n - 1) as f64;
    let mut cons = Vec::new();
    let total_grow: f64 = vars.iter().map(|k| k.grow).sum();
    let grow_vars: Vec<_> = vars.iter().filter(|k| k.grow > 0.0).map(ms).collect();
    for k in &vars {
        cons.push(ms(k) | GE(Strength::REQUIRED) | 0.0);
        if let Some(v) = k.exp_main {
            cons.push(ms(k) | EQ(Strength::REQUIRED) | v);
        } else if k.grow <= 0.0 {
            cons.push(ms(k) | EQ(Strength::STRONG) | k.meas_main);
        }
    }
    let all_sizes: Vec<_> = vars.iter().map(ms).collect();
    let size_sum = sum_expr(&all_sizes);
    if total_grow > 0.0 {
        cons.push(size_sum.clone() | EQ(Strength::REQUIRED) | (mlen - gaps_total));
        let grow_sum = sum_expr(&grow_vars);
        for k in vars.iter().filter(|k| k.grow > 0.0) {
            cons.push(
                (Expression::from(ms(k)) * total_grow - grow_sum.clone() * k.grow)
                    | EQ(Strength::REQUIRED)
                    | 0.0,
            );
        }
    }
    let between = Variable::new();
    match style.justify {
        Justify::Start => cons.push(mp(&vars[0]) | EQ(Strength::REQUIRED) | m0),
        Justify::Center => cons.push(
            (Expression::from(mp(&vars[0])) * 2.0 + size_sum)
                | EQ(Strength::REQUIRED)
                | (2.0 * m0 + mlen - gaps_total),
        ),
        Justify::End => cons.push(
            (Expression::from(mp(&vars[0])) + size_sum)
                | EQ(Strength::REQUIRED)
                | (m0 + mlen - gaps_total),
        ),
        Justify::SpaceBetween if n > 1 => {
            cons.push(mp(&vars[0]) | EQ(Strength::REQUIRED) | m0);
            cons.push(
                (Expression::from(mp(&vars[n - 1])) + Expression::from(ms(&vars[n - 1])))
                    | EQ(Strength::REQUIRED)
                    | (m0 + mlen),
            );
        }
        Justify::SpaceBetween => cons.push(mp(&vars[0]) | EQ(Strength::REQUIRED) | m0),
    }
    for pair in vars.windows(2) {
        let rhs = Expression::from(mp(&pair[0]))
            + Expression::from(ms(&pair[0]))
            + if style.justify == Justify::SpaceBetween && n > 1 {
                Expression::from(between)
            } else {
                Expression::from(gap)
            };
        cons.push(Expression::from(mp(&pair[1])) | EQ(Strength::REQUIRED) | rhs);
    }
    for k in &vars {
        if let Some(v) = k.exp_cross {
            cons.push(cs(k) | EQ(Strength::REQUIRED) | v);
        } else if style.align == Align::Stretch {
            cons.push(cs(k) | EQ(Strength::REQUIRED) | clen);
        } else {
            cons.push(cs(k) | EQ(Strength::STRONG) | k.meas_cross);
        }
        match style.align {
            Align::Start | Align::Stretch => cons.push(cp(k) | EQ(Strength::REQUIRED) | c0),
            Align::Center => cons.push(
                (Expression::from(cp(k)) * 2.0 + Expression::from(cs(k)))
                    | EQ(Strength::REQUIRED)
                    | (2.0 * c0 + clen),
            ),
            Align::End => cons.push(
                (Expression::from(cp(k)) + Expression::from(cs(k)))
                    | EQ(Strength::REQUIRED)
                    | (c0 + clen),
            ),
        }
    }

    let mut solver = Solver::new();
    if solver.add_constraints(cons).is_err() {
        return fallback(order, rects, text, cache);
    }
    for k in &vars {
        let kr = Rect::new(
            solver.get_value(k.x) as f32,
            solver.get_value(k.y) as f32,
            (solver.get_value(k.w) as f32).max(0.0),
            (solver.get_value(k.h) as f32).max(0.0),
        );
        arrange_kasuari(
            arena, interner, text, cache, k.idx, kr, rects, order, customs,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use irui_core::tree::Kind;

    fn solve(style: Style, kid_styles: &[Style], w: f32, h: f32) -> FastMap<NodeId, Rect> {
        let mut arena = Arena::default();
        let mut rn = Node::new(1, Kind::Container);
        rn.style = style;
        let root = arena.alloc(rn);
        let mut prev = None;
        for (i, st) in kid_styles.iter().enumerate() {
            let mut n = Node::new(2 + i as u64, Kind::Label);
            n.style = st.clone();
            let ci = arena.alloc(n);
            if let Some(p) = prev {
                arena.get_mut(p).next_sibling = Some(ci);
            } else {
                arena.get_mut(root).first_child = Some(ci);
            }
            let r = arena.get_mut(root);
            r.last_child = Some(ci);
            r.child_count += 1;
            prev = Some(ci);
        }
        let (inr, mut text, mut cache, mut rects, mut order) = (
            Interner::new(),
            TextCache::default(),
            LayoutCache::default(),
            FastMap::default(),
            Vec::new(),
        );
        arrange_kasuari(
            &arena,
            &inr,
            &mut text,
            &mut cache,
            root,
            Rect::new(0.0, 0.0, w, h),
            &mut rects,
            &mut order,
            None,
        );
        rects
    }

    #[test]
    fn row_grow_overflow_justify_align_and_stretch() {
        let sz = |w, h| Style::default().size(w, h);
        let r = solve(
            Style::default().row().gap(5.0).padding_all(10.0),
            &[sz(30.0, 10.0), sz(20.0, 10.0)],
            200.0,
            100.0,
        );
        assert_eq!(
            (r[&2], r[&3]),
            (
                Rect::new(10.0, 10.0, 30.0, 10.0),
                Rect::new(45.0, 10.0, 20.0, 10.0)
            )
        );

        let r = solve(
            Style::default().row(),
            &[
                sz(40.0, 10.0),
                Style::default().grow(1.0).height(10.0),
                Style::default().grow(3.0).height(10.0),
            ],
            200.0,
            50.0,
        );
        assert!(
            r[&2].w == 40.0
                && (r[&3].w - 40.0).abs() < 0.01
                && (r[&4].w - 120.0).abs() < 0.01
                && r[&3].x == 40.0
                && r[&4].x == 80.0
        );

        let r = solve(
            Style::default().row(),
            &[
                sz(150.0, 10.0),
                Style::default().grow(1.0).height(10.0),
                Style::default().grow(1.0).height(10.0),
            ],
            100.0,
            50.0,
        );
        assert!(r[&3].x == 150.0 && r[&4].x >= r[&3].right());

        let r = solve(
            Style::default()
                .row()
                .justify(Justify::Center)
                .align(Align::Center),
            &[sz(20.0, 10.0), sz(20.0, 10.0)],
            100.0,
            50.0,
        );
        assert_eq!(
            (r[&2], r[&3]),
            (
                Rect::new(30.0, 20.0, 20.0, 10.0),
                Rect::new(50.0, 20.0, 20.0, 10.0)
            )
        );

        let r = solve(
            Style::default()
                .row()
                .justify(Justify::SpaceBetween)
                .align(Align::End),
            &[sz(20.0, 10.0), sz(20.0, 10.0)],
            100.0,
            50.0,
        );
        assert_eq!(
            (r[&2], r[&3]),
            (
                Rect::new(0.0, 40.0, 20.0, 10.0),
                Rect::new(80.0, 40.0, 20.0, 10.0)
            )
        );

        let r = solve(
            Style::default().align(Align::Stretch),
            &[Style::default().height(15.0)],
            120.0,
            60.0,
        );
        assert_eq!(r[&2], Rect::new(0.0, 0.0, 120.0, 15.0));
    }
}
