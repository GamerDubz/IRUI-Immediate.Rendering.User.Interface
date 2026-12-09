//! Retained element tree (arena + sibling linked lists, no per-node allocation),
//! single-pass flex layout with a structural-hash cache, frame diffing into
//! damage rects, and scene building (GPUI's "elements -> scene" step).

use crate::core::*;
use crate::geom::floorf;
use crate::render::{DisplayItem, TextItem};
use alloc::borrow::ToOwned;
use alloc::boxed::Box;
use alloc::string::String;
use alloc::vec::Vec;

/// What a node is: a layout container or one of the built-in widgets.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// A layout box with children and no content of its own.
    Container,
    /// Static text.
    Label,
    /// A clickable button with a text label.
    Button,
    /// A single-line editable text field.
    TextInput,
    /// A checkbox with a label.
    Checkbox,
    /// A horizontal slider; `Node::value` holds its position.
    Slider,
    /// A progress bar; `Node::value` holds the fraction done.
    Progress,
    /// An image loaded from the path in `Node::text`.
    Image,
    /// User widget supplied through the `CustomWidget` trait (see `extend`).
    Custom,
}

/// A widget from another toolkit (Floem/Xilem-style custom view) hosted inside
/// IRUI's tree: it measures itself, paints into the shared scene, and
/// receives pointer events. Implementations are recreated by the view each
/// frame (immediate mode) and registered by node id for layout/paint.
pub trait CustomWidget: 'static {
    /// Natural size given the space available.
    fn measure(&self, avail: Size) -> Size;
    /// Appends the scene items that draw this widget inside `rect`.
    fn paint(&self, rect: Rect, out: &mut Vec<DisplayItem>);
    /// Return true if consumed. `clicked` is a press edge inside `rect`
    /// (from last frame's layout, like every other widget). Once pressed,
    /// the widget captures the pointer: subsequent `dragging` events are
    /// delivered even outside `rect`, ending with `released`.
    fn on_event(&self, _rect: Rect, _ev: &WidgetEvent) -> bool {
        false
    }
    /// Repaint-request protocol: change this value when internal state that
    /// affects painting changes. It is mixed into the node's own-hash, so
    /// diffing damages the widget exactly when the key changes.
    fn damage_key(&self) -> u64 {
        0
    }
    /// Optional accessibility description; without it screen readers see a
    /// blank custom control.
    fn accessibility(&self) -> Option<AccessInfo> {
        None
    }
    /// Whether this widget participates in keyboard focus (Tab cycling,
    /// click-to-focus, gated editing like the built-in text widgets).
    fn focusable(&self) -> bool {
        false
    }
}

/// What assistive technology should hear about a custom widget.
#[derive(Debug, Clone, PartialEq)]
pub struct AccessInfo {
    /// The kind of control.
    pub role: AccessRole,
    /// Accessible name read by screen readers.
    pub label: String,
}
/// Accessibility role of a node.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AccessRole {
    /// A pressable button (also used for checkboxes).
    Button,
    /// A slider.
    Slider,
    /// An editable text field.
    TextInput,
    /// A progress bar.
    ProgressBar,
    /// Static text.
    Text,
    /// A container or custom control with no more specific role.
    Generic,
}

/// Pointer state passed to [`CustomWidget::on_event`].
#[derive(Debug, Clone, Copy)]
pub struct WidgetEvent {
    /// Pointer position, if the pointer is over the window.
    pub mouse: Option<Point>,
    /// The primary button was pressed this frame inside the widget.
    pub clicked: bool,
    /// The button is held after a press that started inside the widget.
    pub dragging: bool,
    /// The button was released this frame, ending a press.
    pub released: bool,
}

/// Custom widgets for the current frame, keyed by node.
pub type WidgetRegistry = FastMap<NodeId, Box<dyn CustomWidget>>;

/// Caret, selection and IME preedit of a focused text field, as byte
/// offsets into the node's text. The scene builder draws them.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct TextCaret {
    /// Caret byte offset.
    pub cursor: u32,
    /// Selection anchor byte offset (equal to `cursor` when nothing is selected).
    pub anchor: u32,
    /// Start of the IME preedit (underlined).
    pub preedit_start: u32,
    /// End of the IME preedit.
    pub preedit_end: u32,
    /// Draw the selection but no caret (a line of a multi-line selection
    /// that the caret is not on).
    pub hide_caret: bool,
    /// The selection continues past the end of this line.
    pub select_eol: bool,
}
impl TextCaret {
    fn hash(&self) -> u64 {
        mix_u64(
            mix_u64(
                ((self.cursor as u64) << 32) | self.anchor as u64,
                ((self.preedit_start as u64) << 32) | self.preedit_end as u64,
            ),
            (self.hide_caret as u64) | ((self.select_eol as u64) << 1),
        )
    }
}

/// One node of the retained tree. Children form a singly linked list through arena indices.
#[derive(Debug, Clone)]
pub struct Node {
    /// Stable identity, used to match nodes across frames.
    pub id: NodeId,
    /// Container or widget kind.
    pub kind: Kind,
    /// Label, field text or image path, interned.
    pub text: InternId,
    /// Slider position 0..1; otherwise unused.
    pub value: f64,
    /// Checkbox state.
    pub checked: bool,
    #[doc(hidden)]
    pub disabled: bool,
    #[doc(hidden)]
    pub keyboard_button: bool,
    /// Layout and paint style.
    pub style: Style,
    /// Arena index of the first child.
    pub first_child: Option<usize>,
    /// Arena index of the last child.
    pub last_child: Option<usize>,
    /// Arena index of the next sibling.
    pub next_sibling: Option<usize>,
    /// Number of direct children.
    pub child_count: u32,
    /// Structural hash of this subtree, filled by `hash_subtree` each frame.
    pub hash: u64,
    /// Hash of this node's own fields only (no children). This is what frame
    /// diffing compares: a changed leaf damages itself, not every ancestor.
    pub own_hash: u64,
    /// `CustomWidget::damage_key` snapshot (0 for built-in widgets), mixed
    /// into `own_hash`.
    pub custom_hash: u64,
    /// Motion key for frame-to-frame rect interpolation (0 = static).
    /// See `Ui::motion`.
    pub motion_key: u64,
    /// Number of nodes in this subtree (including self), filled by `hash_subtree`.
    pub subtree_size: u32,
    /// Set on a focused `TextInput`.
    pub caret: Option<TextCaret>,
}
impl Node {
    /// A childless node with default style and no content.
    #[inline]
    pub fn new(id: NodeId, kind: Kind) -> Self {
        Self {
            id,
            kind,
            text: InternId(0),
            value: 0.0,
            checked: false,
            disabled: false,
            keyboard_button: false,
            style: Style::default(),
            first_child: None,
            last_child: None,
            next_sibling: None,
            child_count: 0,
            hash: 0,
            own_hash: 0,
            custom_hash: 0,
            motion_key: 0,
            subtree_size: 1,
            caret: None,
        }
    }
}

/// One node of the live accessibility tree (`App::accessibility_tree`).
#[derive(Debug, Clone, PartialEq)]
pub struct AccessNode {
    /// Node identity.
    pub id: NodeId,
    /// Parent in the accessibility tree; `None` for the root.
    pub parent: Option<NodeId>,
    /// Accessibility role.
    pub role: AccessRole,
    /// Accessible name.
    pub label: String,
    /// Bounds in window coordinates.
    pub rect: Rect,
    /// Whether this node has keyboard focus.
    pub focused: bool,
    /// Whether the control ignores input.
    pub disabled: bool,
    /// Whether the control can take keyboard focus.
    pub focusable: bool,
}

/// Snapshot a subtree as a standalone template (links remapped to template
/// indices, root's `next_sibling` cleared) for `Ui::memo` cloning.
pub fn capture_subtree(arena: &Arena<Node>, root: usize) -> Vec<Node> {
    fn visit(a: &Arena<Node>, idx: usize, map: &mut FastMap<usize, usize>, out: &mut Vec<Node>) {
        map.insert(idx, out.len());
        out.push(a.get(idx).clone());
        let mut cur = a.get(idx).first_child;
        while let Some(c) = cur {
            visit(a, c, map, out);
            cur = a.get(c).next_sibling;
        }
    }
    let (mut map, mut out) = (FastMap::default(), Vec::new());
    visit(arena, root, &mut map, &mut out);
    for (&old, &new) in &map {
        let (src, dst) = (arena.get(old), &mut out[new]);
        dst.first_child = src.first_child.and_then(|c| map.get(&c).copied());
        dst.last_child = src.last_child.and_then(|c| map.get(&c).copied());
        dst.next_sibling = src.next_sibling.and_then(|c| map.get(&c).copied());
    }
    if let Some(r) = out.first_mut() {
        r.next_sibling = None;
    }
    out
}

/// Children of `idx` in order, without mutating the arena.
pub fn children(arena: &Arena<Node>, idx: usize) -> Vec<usize> {
    let (mut out, mut cur) = (Vec::new(), arena.get(idx).first_child);
    while let Some(i) = cur {
        out.push(i);
        cur = arena.get(i).next_sibling;
    }
    out
}

/// Fills `hash`, `own_hash` and `subtree_size` for the subtree at `idx` and returns its structural hash.
pub fn hash_subtree(arena: &mut Arena<Node>, idx: usize) -> u64 {
    fn rec(nodes: &mut [Node], idx: usize) -> (u64, u32) {
        let (own, first) = {
            let n = &mut nodes[idx];
            let flags = (n.kind as u64)
                | ((n.text.0 as u64) << 8)
                | ((n.checked as u64) << 40)
                | ((n.disabled as u64) << 41)
                | ((n.child_count as u64) << 42);
            let mut h = mix_u64(mix_u64(0x2545_f491_4f6c_dd1d, n.id), flags);
            if n.value != 0.0 {
                h = mix_u64(h, n.value.to_bits());
            }
            if n.custom_hash != 0 {
                h = mix_u64(h, n.custom_hash);
            }
            if let Some(c) = &n.caret {
                h = mix_u64(h, c.hash() | 1);
            }
            let own = mix_u64(h, n.style.hash());
            if n.first_child.is_none() {
                (n.hash, n.own_hash, n.subtree_size) = (own, own, 1);
                return (own, 1);
            }
            (own, n.first_child)
        };
        let (mut h, mut size, mut cur) = (own, 1u32, first);
        while let Some(c) = cur {
            let next = nodes[c].next_sibling;
            let (ch, cs) = rec(nodes, c);
            size += cs;
            h = mix_u64(h, ch);
            cur = next;
        }
        let n = &mut nodes[idx];
        (n.hash, n.own_hash, n.subtree_size) = (h, own, size);
        (h, size)
    }
    rec(arena.as_mut_slice(), idx).0
}

/// Measured sizes keyed by subtree hash and available size, so unchanged subtrees skip measuring.
#[derive(Default)]
pub struct LayoutCache {
    map: FastMap<(u64, u32, u32), Size>,
    /// Lookups answered from the cache.
    pub hits: u64,
    /// Lookups that had to measure.
    pub misses: u64,
}
impl LayoutCache {
    /// Forgets every measurement.
    pub fn clear(&mut self) {
        self.map.clear();
    }
    /// Number of cached measurements.
    pub fn len(&self) -> usize {
        self.map.len()
    }
    /// Whether the cache is empty.
    pub fn is_empty(&self) -> bool {
        self.map.is_empty()
    }
}

struct LayoutCtx<'a> {
    arena: &'a Arena<Node>,
    interner: &'a Interner,
    text: &'a mut TextCache,
    cache: &'a mut LayoutCache,
    customs: Option<&'a WidgetRegistry>,
}

impl LayoutCtx<'_> {
    #[inline]
    fn leaf(&mut self, n: &Node, avail: Size) -> Size {
        let (st, pad) = (&n.style, n.style.padding);
        let sz = Size::new;
        let s = match n.kind {
            Kind::Label => {
                let ts = self.text.measure_size(self.interner, n.text, st.font_size);
                let aw = avail.w - pad.horizontal();
                let ts = if aw > 0.0 && ts.w > aw {
                    self.text
                        .measure_wrapped_str(self.interner, n.text, st.font_size, aw)
                } else {
                    ts
                };
                sz(ts.w + pad.horizontal(), ts.h + pad.vertical())
            }
            Kind::Button | Kind::TextInput => {
                let ts = self.text.measure_size(self.interner, n.text, st.font_size);
                let min_w = if n.kind == Kind::Button { 64.0 } else { 140.0 };
                sz(
                    (ts.w + pad.horizontal()).max(min_w),
                    (ts.h + pad.vertical()).max(30.0),
                )
            }
            Kind::Checkbox => {
                let ts = self.text.measure_size(self.interner, n.text, st.font_size);
                sz(
                    24.0 + ts.w + pad.horizontal(),
                    18.0f32.max(ts.h) + pad.vertical(),
                )
            }
            Kind::Slider => sz(st.width.unwrap_or(160.0), 24.0),
            Kind::Progress => sz(st.width.unwrap_or(200.0), st.height.unwrap_or(12.0)),
            Kind::Image => sz(st.width.unwrap_or(48.0), st.height.unwrap_or(48.0)),
            Kind::Custom => self
                .customs
                .and_then(|r| r.get(&n.id))
                .map_or(sz(48.0, 48.0), |w| w.measure(avail)),
            Kind::Container => Size::ZERO,
        };
        sz(st.width.unwrap_or(s.w), st.height.unwrap_or(s.h))
    }

    fn measure(&mut self, idx: usize, avail: Size) -> Size {
        let node = self.arena.get(idx);
        if !matches!(node.kind, Kind::Container | Kind::Custom) {
            if let (Some(w), Some(h)) = (node.style.width, node.style.height) {
                return Size::new(w, h);
            }
        }
        let key = match node.kind {
            Kind::Container | Kind::Custom => (node.hash, avail.w.to_bits(), avail.h.to_bits()),
            Kind::Label => (node.hash, avail.w.to_bits(), 0),
            _ => (node.hash, 0, 0),
        };
        if let Some(&s) = self.cache.map.get(&key) {
            self.cache.hits += 1;
            return s;
        }
        self.cache.misses += 1;
        let size = if node.kind != Kind::Container {
            self.leaf(node, avail)
        } else if let Some(cols) = node.style.grid_cols.filter(|&c| c > 0) {
            let (pad, rows) = (
                node.style.padding,
                (node.child_count as usize).div_ceil(cols),
            );
            let (mut cw, mut rh, mut cur, mut i) =
                (0.0f32, vec![0.0f32; rows], node.first_child, 0);
            while let Some(c) = cur {
                let ch = self.arena.get(c);
                cur = ch.next_sibling;
                let (cs, m) = (self.measure(c, avail), ch.style.margin);
                cw = cw.max(cs.w + m.horizontal());
                rh[i / cols] = rh[i / cols].max(cs.h + m.vertical());
                i += 1;
            }
            let gap = node.style.gap;
            let w = cols as f32 * cw + cols.saturating_sub(1) as f32 * gap + pad.horizontal();
            let h = rh.iter().sum::<f32>() + rows.saturating_sub(1) as f32 * gap + pad.vertical();
            Size::new(
                node.style.width.unwrap_or(w),
                node.style.height.unwrap_or(h),
            )
        } else {
            let (pad, n) = (node.style.padding, node.child_count as usize);
            let gap = if n > 1 {
                node.style.gap * (n as f32 - 1.0)
            } else {
                0.0
            };
            let row = node.style.direction == Direction::Row;
            let (mut main, mut cross, mut cur) = (0.0f32, 0.0f32, node.first_child);
            while let Some(c) = cur {
                let ch = self.arena.get(c);
                cur = ch.next_sibling;
                let known = (!row && node.style.width.is_some())
                    .then(|| fixed_text_input_height(ch))
                    .flatten();
                let (cs, m) = (
                    known.unwrap_or_else(|| self.measure(c, avail)),
                    ch.style.margin,
                );
                let (cm, cc) = if row {
                    (cs.w + m.horizontal(), cs.h + m.vertical())
                } else {
                    (cs.h + m.vertical(), cs.w + m.horizontal())
                };
                main += cm;
                cross = cross.max(cc);
            }
            let (w, h) = if row {
                (main + gap + pad.horizontal(), cross + pad.vertical())
            } else {
                (cross + pad.horizontal(), main + gap + pad.vertical())
            };
            Size::new(
                node.style.width.unwrap_or(w),
                node.style.height.unwrap_or(h),
            )
        };
        self.cache.map.insert(key, size);
        size
    }

    fn arrange(
        &mut self,
        idx: usize,
        rect: Rect,
        rects: &mut FastMap<NodeId, Rect>,
        order: &mut Vec<NodeId>,
        sc: &mut Vec<Size>,
    ) {
        let node = self.arena.get(idx);
        rects.insert(node.id, rect);
        order.push(node.id);
        if node.kind != Kind::Container || node.child_count == 0 {
            return;
        }
        let pad = node.style.padding;
        let ct = Rect::new(
            rect.x + pad.left,
            rect.y + pad.top,
            (rect.w - pad.horizontal()).max(0.0),
            (rect.h - pad.vertical()).max(0.0),
        );
        let (n_kids, base) = (node.child_count as usize, sc.len());
        sc.reserve(n_kids);

        if let Some(cols) = node.style.grid_cols.filter(|&c| c > 0) {
            let gap = node.style.gap;
            let cw = ((ct.w - (cols - 1) as f32 * gap) / cols as f32).max(0.0);
            let kids = children(self.arena, idx);
            for &c in &kids {
                sc.push(self.measure(c, Size::new(cw, ct.h)));
            }
            let (mut y, mut row) = (ct.y, 0usize);
            while row * cols < kids.len() {
                let end = ((row + 1) * cols).min(kids.len());
                let rh = (row * cols..end).fold(0.0f32, |m, k| m.max(sc[base + k].h));
                for col in 0..(end - row * cols) {
                    let (k, cc) = (row * cols + col, kids[row * cols + col]);
                    let (cs, m) = (sc[base + k], self.arena.get(cc).style.margin);
                    let w = if node.style.align == Align::Stretch {
                        (cw - m.horizontal()).max(0.0)
                    } else {
                        cs.w.min(cw)
                    };
                    let cr = Rect::new(ct.x + col as f32 * (cw + gap) + m.left, y + m.top, w, cs.h);
                    self.arrange(cc, cr, rects, order, sc);
                }
                y += rh + gap;
                row += 1;
            }
            sc.truncate(base);
            return;
        }

        let row = node.style.direction == Direction::Row;
        let (cm, cc) = if row { (ct.w, ct.h) } else { (ct.h, ct.w) };
        let gap_t = if n_kids > 1 {
            node.style.gap * (n_kids as f32 - 1.0)
        } else {
            0.0
        };
        let (mut fixed, mut grow, mut cur, avail) =
            (0.0f32, 0.0f32, node.first_child, Size::new(cm, cc));
        while let Some(c) = cur {
            let ch = self.arena.get(c);
            cur = ch.next_sibling;
            let known = (!row && node.style.align == Align::Stretch)
                .then(|| fixed_text_input_height(ch))
                .flatten();
            let (cs, m) = (
                known.unwrap_or_else(|| self.measure(c, avail)),
                ch.style.margin,
            );
            sc.push(cs);
            fixed += if row {
                cs.w + m.horizontal()
            } else {
                cs.h + m.vertical()
            };
            grow += ch.style.grow.max(0.0);
        }
        let leftover = (cm - fixed - gap_t).max(0.0);
        let mut used = fixed + gap_t;
        if grow > 0.0 {
            let (mut i, mut cur) = (0, node.first_child);
            while let Some(c) = cur {
                let ch = self.arena.get(c);
                cur = ch.next_sibling;
                let g = ch.style.grow.max(0.0);
                if g > 0.0 {
                    let ex = leftover * g / grow;
                    if row {
                        sc[base + i].w += ex;
                    } else {
                        sc[base + i].h += ex;
                    }
                }
                i += 1;
            }
            used = cm;
        }
        let free = (cm - used).max(0.0);
        let (mut cursor, spread) = match node.style.justify {
            Justify::Start => (0.0, 0.0),
            Justify::Center => (free / 2.0, 0.0),
            Justify::End => (free, 0.0),
            Justify::SpaceBetween => (
                0.0,
                if n_kids > 1 {
                    free / (n_kids as f32 - 1.0)
                } else {
                    0.0
                },
            ),
        };
        let (mut i, mut cur) = (0, node.first_child);
        while let Some(c) = cur {
            let ch = self.arena.get(c);
            cur = ch.next_sibling;
            let (m, mut cs) = (ch.style.margin, sc[base + i]);
            let (ms, mcs, mm, mc) = if row {
                (m.left, m.top, m.horizontal(), m.vertical())
            } else {
                (m.top, m.left, m.vertical(), m.horizontal())
            };
            let ca = (cc - mc).max(0.0);
            let exp = if row { ch.style.height } else { ch.style.width };
            let cx = if node.style.align == Align::Stretch {
                exp.map_or(ca, |v| v.min(ca))
            } else {
                (if row { cs.h } else { cs.w }).min(ca)
            };
            if row {
                cs.h = cx;
            } else {
                cs.w = cx;
            }
            let off = match node.style.align {
                Align::Start | Align::Stretch => 0.0,
                Align::Center => (ca - cx) / 2.0,
                Align::End => ca - cx,
            };
            let mp = cursor + ms;
            let cr = if row {
                Rect::new(ct.x + mp, ct.y + mcs + off, cs.w, cs.h)
            } else {
                Rect::new(ct.x + mcs + off, ct.y + mp, cs.w, cs.h)
            };
            self.arrange(c, cr, rects, order, sc);
            cursor += (if row { cs.w } else { cs.h }) + mm + node.style.gap + spread;
            i += 1;
        }
        sc.truncate(base);
    }
}

fn fixed_text_input_height(node: &Node) -> Option<Size> {
    (node.kind == Kind::TextInput)
        .then_some(node.style.height)
        .flatten()
        .map(|h| Size::new(0.0, h))
}

/// intrinsic (border-box, excl. own margin) size. Cached by structural hash.
pub fn measure(
    arena: &Arena<Node>,
    interner: &Interner,
    text: &mut TextCache,
    cache: &mut LayoutCache,
    idx: usize,
    avail: Size,
) -> Size {
    measure_ex(arena, interner, text, cache, idx, avail, None)
}
/// `measure` with a custom-widget registry (for `Kind::Custom` subtrees).
#[allow(clippy::too_many_arguments)]
pub fn measure_ex(
    arena: &Arena<Node>,
    interner: &Interner,
    text: &mut TextCache,
    cache: &mut LayoutCache,
    idx: usize,
    avail: Size,
    customs: Option<&WidgetRegistry>,
) -> Size {
    LayoutCtx {
        arena,
        interner,
        text,
        cache,
        customs,
    }
    .measure(idx, avail)
}
/// Top-down arrangement. `rects`/`order` (DFS paint order) are rebuilt each
/// non-skipped frame; measuring is what the cache saves.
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
) {
    arrange_ex(arena, interner, text, cache, idx, rect, rects, order, None);
}
/// `arrange` with a custom-widget registry (for `Kind::Custom` subtrees).
#[allow(clippy::too_many_arguments)]
pub fn arrange_ex(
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
    LayoutCtx {
        arena,
        interner,
        text,
        cache,
        customs,
    }
    .arrange(idx, rect, rects, order, &mut Vec::new());
}

/// Regions to repaint this frame. Nearby rectangles are merged, and past eight they collapse into one bounding box.
#[derive(Default, Clone)]
pub struct Damage {
    /// Rectangles to repaint.
    pub rects: Vec<Rect>,
}
impl Damage {
    /// Adds a region, merging it into an existing one when that is cheaper than drawing both.
    pub fn add(&mut self, r: Rect) {
        if r.is_empty() {
            return;
        }
        for ex in &mut self.rects {
            let u = ex.union(r);
            if ex.intersect(r.inflate(1.0)).area() > 0.0
                || ex.intersect(r).area() > 0.0
                || u.area() <= ex.area() + r.area() + 4096.0
            {
                *ex = u;
                return;
            }
        }
        self.rects.push(r);
        if self.rects.len() > 8 {
            let all = self.bounds();
            self.rects.clear();
            self.rects.push(all);
        }
    }
    /// Whether there is nothing to repaint.
    pub fn is_empty(&self) -> bool {
        self.rects.iter().all(Rect::is_empty)
    }
    /// The smallest rectangle covering every damaged region.
    pub fn bounds(&self) -> Rect {
        self.rects.iter().fold(Rect::EMPTY, |a, r| a.union(*r))
    }
    /// Removes every region.
    pub fn clear(&mut self) {
        self.rects.clear();
    }
}

/// Last frame's laid-out state, kept to diff against the next frame.
#[derive(Default)]
pub struct Retained {
    /// Rectangle of each node.
    pub rects: FastMap<NodeId, Rect>,
    /// Own-hash of each node.
    pub hashes: FastMap<NodeId, u64>,
    /// Kind and text of each node, for the accessibility tree.
    pub info: FastMap<NodeId, (Kind, InternId)>,
    /// Node IDs in paint order.
    pub order: Vec<NodeId>,
}

/// Wire-ready snapshot of one arena node for the patch protocol: its
/// identity, parent link, kind, resolved text, laid-out rect and the
/// node's own style. Produced by `App::arena_snapshot()` in the
/// front-ends; diffed/encoded by `irui-backend-web`.
#[derive(Debug, Clone, PartialEq)]
pub struct NodeSnapshot {
    /// Zero-based paint order among children of the same parent.
    pub sibling_index: usize,
    /// Node identity.
    pub id: NodeId,
    /// Parent node; `None` for the root.
    pub parent: Option<NodeId>,
    /// Container or widget kind.
    pub kind: Kind,
    /// Resolved label or field text.
    pub text: String,
    /// Laid-out rectangle in window coordinates.
    pub rect: Rect,
    /// The node's own style.
    pub style: Style,
    /// Slider/progress fraction 0..1 (0.0 for other kinds).
    pub value: f64,
    /// Checkbox state (false for other kinds).
    pub checked: bool,
}

/// Uniform-grid spatial index over retained rects (rstar-style hit testing
/// without the dependency): point queries touch one cell plus the
/// always-checked `large` list (rects spanning many cells).
pub struct SpatialIndex {
    cell: f32,
    map: FastMap<(i32, i32), Vec<(usize, NodeId)>>,
    large: Vec<(usize, NodeId)>,
}
impl Default for SpatialIndex {
    fn default() -> Self {
        Self {
            cell: 128.0,
            map: FastMap::default(),
            large: Vec::new(),
        }
    }
}
impl SpatialIndex {
    /// Indexes `rects` for hit testing; `order` is paint order, so later entries are on top.
    pub fn build(rects: &FastMap<NodeId, Rect>, order: &[NodeId]) -> Self {
        let mut ix = Self::default();
        let cell = ix.cell;
        for (pos, &id) in order.iter().enumerate() {
            let Some(r) = rects.get(&id).filter(|r| !r.is_empty()) else {
                continue;
            };
            let (x0, x1) = (
                floorf(r.x / cell) as i32,
                floorf((r.right() - 0.01) / cell) as i32,
            );
            let (y0, y1) = (
                floorf(r.y / cell) as i32,
                floorf((r.bottom() - 0.01) / cell) as i32,
            );
            if ((x1 - x0 + 1) * (y1 - y0 + 1)).max(0) > 64 {
                ix.large.push((pos, id));
            } else {
                for cx in x0..=x1 {
                    for cy in y0..=y1 {
                        ix.map.entry((cx, cy)).or_default().push((pos, id));
                    }
                }
            }
        }
        ix
    }
    /// Candidate node ids containing `p`, topmost (latest paint order) first.
    pub fn query(&self, p: Point, rects: &FastMap<NodeId, Rect>) -> Vec<NodeId> {
        let key = (
            floorf(p.x / self.cell) as i32,
            floorf(p.y / self.cell) as i32,
        );
        let mut cand: Vec<_> = self
            .map
            .get(&key)
            .into_iter()
            .flatten()
            .chain(&self.large)
            .copied()
            .collect();
        cand.sort_by_key(|e| core::cmp::Reverse(e.0));
        cand.into_iter()
            .map(|(_, id)| id)
            .filter(|id| rects.get(id).is_some_and(|r| r.contains(p)))
            .collect()
    }
}

/// Diff new layout against the retained frame -> damaged screen rects.
pub fn diff(
    old: &Retained,
    new_rects: &FastMap<NodeId, Rect>,
    new_hashes: &FastMap<NodeId, u64>,
) -> Damage {
    let mut d = Damage::default();
    for (id, &nr) in new_rects {
        match old.rects.get(id) {
            None => d.add(nr),
            Some(&or) if old.hashes.get(id) != new_hashes.get(id) || or != nr => {
                d.add(or.union(nr))
            }
            _ => {}
        }
    }
    for (id, &or) in &old.rects {
        if !new_rects.contains_key(id) {
            d.add(or);
        }
    }
    d
}

/// Previous frame's scene data for `build_scene_persistent` (experimental,
/// feature `persistent-arena`): per-node subtree hashes and rects, plus the
/// previous frame's flat item buffer with per-node (start, len) ranges into
/// it — recording ranges (not per-node item vecs) keeps reuse allocation-free
/// on the record side.
pub struct PrevScene<'a> {
    /// Subtree hash of each node last frame.
    pub subtree_hashes: &'a FastMap<NodeId, u64>,
    /// Rectangle of each node last frame.
    pub rects: &'a FastMap<NodeId, Rect>,
    /// Last frame's scene items, flattened.
    pub items_flat: &'a [DisplayItem],
    /// Each node's `(start, len)` range in `items_flat`.
    pub ranges: &'a FastMap<NodeId, (usize, usize)>,
    /// Viewport the previous build pruned against; reuse is only valid
    /// when the current build uses the same one (`None` = unpruned).
    pub viewport: Option<Rect>,
}

struct SceneCtx<'a> {
    arena: &'a Arena<Node>,
    rects: &'a FastMap<NodeId, Rect>,
    interner: &'a mut Interner,
    text: &'a mut TextCache,
    hover: Option<Point>,
    items: &'a mut Vec<DisplayItem>,
    customs: Option<&'a WidgetRegistry>,
    prev: Option<&'a PrevScene<'a>>,
    viewport: Option<Rect>,
}

impl SceneCtx<'_> {
    fn walk(&mut self, idx: usize, mut rec: Option<&mut FastMap<NodeId, (usize, usize)>>) {
        let node = self.arena.get(idx);
        let (rect, mark) = (self.rects[&node.id], self.items.len());
        if let Some(prev) = self.prev {
            if node.kind != Kind::Custom
                && !(node.kind == Kind::Button && self.hover.is_some())
                && prev.viewport == self.viewport
                && prev.subtree_hashes.get(&node.id) == Some(&node.hash)
                && prev.rects.get(&node.id) == Some(&rect)
            {
                if let Some(&(s, len)) = prev.ranges.get(&node.id) {
                    self.items
                        .extend(prev.items_flat[s..s + len].iter().cloned());
                    if let Some(r) = rec.as_deref_mut() {
                        r.insert(node.id, (mark, self.items.len() - mark));
                    }
                    return;
                }
            }
        }
        let vis = !matches!(node.kind, Kind::Container | Kind::Progress | Kind::Image)
            || self
                .viewport
                .is_none_or(|vp| !rect.intersect(vp).is_empty());
        if vis {
            self.emit_node(node, rect);
        }
        let mut cur = node.first_child;
        while let Some(c) = cur {
            cur = self.arena.get(c).next_sibling;
            self.walk(c, rec.as_deref_mut());
        }
        if let Some(r) = rec {
            r.insert(node.id, (mark, self.items.len() - mark));
        }
    }

    /// Text, selection, IME underline and caret of a `TextInput`. Long
    /// single-line text is windowed to the box (no clip primitive needed).
    fn emit_field_text(&mut self, node: &Node, rect: Rect) {
        use crate::text_edit::{nearest_boundary, FieldGeom};
        let st = &node.style;
        let fs = st.font_size;
        let sys = self.text.system();
        let measure = |s: &str| sys.map_or_else(|| measure_text_size(s, fs), |t| t.measure(s, fs));
        let full = self.interner.resolve(node.text);
        let caret = node.caret;
        let g = FieldGeom::new(rect, st, full, caret.map(|c| c.cursor as usize), &measure);
        let w = |s: &str| measure(s).w;
        let mut out: Vec<DisplayItem> = Vec::new();
        let mut text_items: Vec<(f32, f32, &str)> = Vec::new();
        let (sel_color, pre_color) = (Color::rgba(46, 139, 255, 110), st.fg);
        let (lo, hi) = caret.map_or((0, 0), |c| {
            (
                c.cursor.min(c.anchor) as usize,
                c.cursor.max(c.anchor) as usize,
            )
        });
        let (ps, pe) = caret.map_or((0, 0), |c| {
            (c.preedit_start as usize, c.preedit_end as usize)
        });
        let (left, right) = (g.x, g.x + g.inner_w);
        let mut ls = 0usize;
        for (i, line) in full.split('\n').enumerate() {
            let le = ls + line.len();
            let y = g.y + i as f32 * g.line_h;
            // Visible window of this line.
            let (b0, b1) = if g.multiline || (g.scroll == 0.0 && w(line) <= g.inner_w) {
                (0, line.len())
            } else {
                let b0 = nearest_boundary(line, g.scroll, &measure);
                let b0 = if w(&line[..b0]) < g.scroll {
                    line[b0..].chars().next().map_or(b0, |c| b0 + c.len_utf8())
                } else {
                    b0
                };
                let b1 = nearest_boundary(line, g.scroll + g.inner_w, &measure);
                let b1 = if w(&line[..b1]) > g.scroll + g.inner_w {
                    line[..b1].char_indices().next_back().map_or(b0, |(i, _)| i)
                } else {
                    b1
                };
                (b0, b1.max(b0))
            };
            let xat = |b: usize| (g.x + w(&line[..b]) - g.scroll).clamp(left, right);
            let span = |s: usize, e: usize| {
                let (s, e) = (s.max(ls).min(le) - ls, e.max(ls).min(le) - ls);
                (s < e).then(|| (xat(s), xat(e)))
            };
            if hi > lo && lo <= le && hi > ls {
                let (x0, mut x1) =
                    span(lo, hi).unwrap_or((xat(lo.max(ls) - ls), xat(lo.max(ls) - ls)));
                if hi > le {
                    x1 += fs * 0.3; // the selected newline
                }
                out.push(DisplayItem::Rect {
                    rect: Rect::new(x0, y, x1 - x0, g.line_h),
                    color: sel_color,
                    radius: 0.0,
                    border: None,
                });
            }
            if let Some((x0, x1)) = span(ps, pe) {
                out.push(DisplayItem::Rect {
                    rect: Rect::new(x0, y + g.line_h - 2.0, x1 - x0, 1.0),
                    color: pre_color,
                    radius: 0.0,
                    border: None,
                });
            }
            if b1 > b0 {
                text_items.push((g.x + w(&line[..b0]) - g.scroll, y, &line[b0..b1]));
            }
            ls = le + 1;
        }
        let single_whole =
            !g.multiline && text_items.len() == 1 && text_items[0].2.len() == full.len();
        let caret_rect = caret.map(|c| g.caret_rect(full, c.cursor as usize, &measure));
        let items: Vec<(f32, f32, String)> = text_items
            .into_iter()
            .map(|(x, y, t)| (x, y, t.to_owned()))
            .collect();
        self.items.extend(out);
        for (x, y, t) in items {
            let id = if single_whole {
                node.text
            } else {
                self.interner.get_or_intern(&t)
            };
            self.items.push(DisplayItem::Text(TextItem {
                origin: Point::new(x, y),
                text: id,
                size: fs,
                color: st.fg,
            }));
        }
        if let Some(r) = caret_rect {
            self.items.push(DisplayItem::Rect {
                rect: r,
                color: st.fg,
                radius: 0.0,
                border: None,
            });
        }
    }

    fn emit_node(&mut self, node: &Node, rect: Rect) {
        let (st, r, hex) = (&node.style, Rect::new, Color::from_hex);
        let ri = |rect, color, radius, border| DisplayItem::Rect {
            rect,
            color,
            radius,
            border,
        };
        let ti = |x, y, text| {
            DisplayItem::Text(TextItem {
                origin: Point::new(x, y),
                text,
                size: st.font_size,
                color: st.fg,
            })
        };
        match node.kind {
            Kind::Container => {
                if let Some(bg) = st.bg {
                    self.items.push(ri(rect, bg, st.radius, st.border));
                }
            }
            Kind::Label => {
                if let Some(c) = node.caret {
                    // A one-line label of `Ui::text_view`: selection behind,
                    // caret in front of the text.
                    let (fs, x0, y0) = (
                        st.font_size,
                        rect.x + st.padding.left,
                        rect.y + st.padding.top,
                    );
                    let line = self.interner.resolve(node.text);
                    let w = |b: usize| {
                        let b = line.floor_char_boundary(b);
                        self.text.measure_any(&line[..b], fs)
                    };
                    let (lo, hi) = (
                        c.cursor.min(c.anchor) as usize,
                        c.cursor.max(c.anchor) as usize,
                    );
                    let (xl, xc) = (x0 + w(lo), x0 + w(c.cursor as usize));
                    let xh = x0 + w(hi) + if c.select_eol { fs * 0.4 } else { 0.0 };
                    let caret_rect = (!c.hide_caret).then(|| r(xc, y0, 1.5, fs * 1.25));
                    if xh > xl {
                        self.items.push(ri(
                            r(xl, y0, xh - xl, fs * 1.25),
                            Color::rgba(46, 139, 255, 110),
                            0.0,
                            None,
                        ));
                    }
                    self.items.push(ti(x0, y0, node.text));
                    if let Some(cr) = caret_rect {
                        self.items.push(ri(cr, st.fg, 0.0, None));
                    }
                    return;
                }
                let max_w = (rect.w - st.padding.horizontal()).max(0.0);
                let sw = self
                    .text
                    .measure_size(self.interner, node.text, st.font_size)
                    .w;
                let (x, y0) = (rect.x + st.padding.left, rect.y + st.padding.top);
                if max_w <= 0.0 || sw <= max_w {
                    self.items.push(ti(x, y0, node.text));
                } else {
                    let full = self.interner.resolve(node.text).to_owned();
                    let lines =
                        wrap_lines(&full, max_w, |s| self.text.measure_any(s, st.font_size));
                    if lines.len() <= 1 {
                        self.items.push(ti(x, y0, node.text));
                    } else {
                        for (i, line) in lines.iter().enumerate() {
                            let id = self.interner.get_or_intern(line);
                            self.items
                                .push(ti(x, y0 + i as f32 * st.font_size * 1.25, id));
                        }
                    }
                }
            }
            Kind::Button => {
                let mut bg = st.bg.unwrap_or(hex(0x2e8bff));
                if !node.disabled && self.hover.is_some_and(|p| rect.contains(p)) {
                    bg = bg.lerp(Color::WHITE, 0.18);
                }
                self.items.push(ri(rect, bg, st.radius.max(6.0), st.border));
                let ts = self
                    .text
                    .measure_size(self.interner, node.text, st.font_size);
                self.items.push(ti(
                    rect.x + (rect.w - ts.w) / 2.0,
                    rect.y + (rect.h - ts.h) / 2.0,
                    node.text,
                ));
            }
            Kind::TextInput => {
                let border = if node.caret.is_some() {
                    hex(0x2e8bff)
                } else {
                    st.border.unwrap_or(hex(0x55555f))
                };
                self.items.push(ri(
                    rect,
                    st.bg.unwrap_or(hex(0x1b1b22)),
                    st.radius.max(4.0),
                    Some(border),
                ));
                self.emit_field_text(node, rect);
            }
            Kind::Checkbox => {
                let b = r(rect.x, rect.y + (rect.h - 18.0) / 2.0, 18.0, 18.0);
                let fill = if node.checked {
                    st.fg
                } else {
                    st.bg.unwrap_or(hex(0x2a2a33))
                };
                self.items.push(ri(b, fill, 4.0, Some(st.fg)));
                if node.checked {
                    self.items.push(ri(
                        r(b.x + 5.0, b.y + 5.0, 8.0, 8.0),
                        st.bg.unwrap_or(hex(0x111116)),
                        2.0,
                        None,
                    ));
                }
                let ts = self
                    .text
                    .measure_size(self.interner, node.text, st.font_size);
                self.items
                    .push(ti(rect.x + 24.0, rect.y + (rect.h - ts.h) / 2.0, node.text));
            }
            Kind::Progress => {
                self.items.push(ri(rect, hex(0x3c3c48), 2.0, None));
                let frac = node.value.clamp(0.0, 1.0) as f32;
                if frac > 0.0 {
                    self.items.push(ri(
                        r(rect.x, rect.y, rect.w * frac, rect.h),
                        st.bg.unwrap_or(hex(0x2e8bff)),
                        2.0,
                        None,
                    ));
                }
            }
            Kind::Slider => {
                let tr = r(rect.x, rect.y + (rect.h - 4.0) / 2.0, rect.w, 4.0);
                self.items.push(ri(tr, hex(0x3c3c48), 2.0, None));
                let fw = rect.w * node.value.clamp(0.0, 1.0) as f32;
                if fw > 0.0 {
                    self.items.push(ri(
                        r(rect.x, tr.y, fw, 4.0),
                        st.bg.unwrap_or(hex(0x2e8bff)),
                        2.0,
                        None,
                    ));
                }
                self.items.push(ri(
                    r(
                        rect.x + fw - 8.0,
                        rect.y + (rect.h - 16.0) / 2.0,
                        16.0,
                        16.0,
                    ),
                    Color::WHITE,
                    8.0,
                    Some(hex(0x888893)),
                ));
            }
            Kind::Image => {
                let (dw, dh) = (
                    st.width.map_or(rect.w, |w| w.min(rect.w)),
                    st.height.map_or(rect.h, |h| h.min(rect.h)),
                );
                self.items.push(DisplayItem::Image {
                    rect: r(
                        rect.x + (rect.w - dw) / 2.0,
                        rect.y + (rect.h - dh) / 2.0,
                        dw,
                        dh,
                    ),
                    path: node.text,
                    radius: st.radius,
                });
            }
            Kind::Custom => match self.customs.and_then(|reg| reg.get(&node.id)) {
                Some(w) => w.paint(rect, self.items),
                None => self
                    .items
                    .push(ri(rect, hex(0x55555f), st.radius, st.border)),
            },
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn run_scene(
    arena: &Arena<Node>,
    idx: usize,
    rects: &FastMap<NodeId, Rect>,
    interner: &mut Interner,
    text: &mut TextCache,
    hover: Option<Point>,
    items: &mut Vec<DisplayItem>,
    customs: Option<&WidgetRegistry>,
    prev: Option<&PrevScene<'_>>,
    record: Option<&mut FastMap<NodeId, (usize, usize)>>,
    viewport: Option<Rect>,
) {
    SceneCtx {
        arena,
        rects,
        interner,
        text,
        hover,
        items,
        customs,
        prev,
        viewport,
    }
    .walk(idx, record);
}

/// Walk the laid-out tree into the pooled scene buffer. `ui_state` carries the
/// pointer position so buttons can paint their hover variant.
pub fn build_scene(
    arena: &Arena<Node>,
    idx: usize,
    rects: &FastMap<NodeId, Rect>,
    interner: &mut Interner,
    text: &mut TextCache,
    hover: Option<Point>,
    items: &mut Vec<DisplayItem>,
) {
    run_scene(
        arena, idx, rects, interner, text, hover, items, None, None, None, None,
    );
}
/// `build_scene` with a custom-widget registry (for `Kind::Custom` subtrees).
#[allow(clippy::too_many_arguments)]
pub fn build_scene_ex(
    arena: &Arena<Node>,
    idx: usize,
    rects: &FastMap<NodeId, Rect>,
    interner: &mut Interner,
    text: &mut TextCache,
    hover: Option<Point>,
    items: &mut Vec<DisplayItem>,
    customs: Option<&WidgetRegistry>,
) {
    run_scene(
        arena, idx, rects, interner, text, hover, items, customs, None, None, None,
    );
}
/// `build_scene_ex` with viewport culling for nodes confined to their
/// layout rect. Children still recurse so overflowing descendants paint.
#[allow(clippy::too_many_arguments)]
pub fn build_scene_ex_vp(
    arena: &Arena<Node>,
    idx: usize,
    rects: &FastMap<NodeId, Rect>,
    interner: &mut Interner,
    text: &mut TextCache,
    hover: Option<Point>,
    items: &mut Vec<DisplayItem>,
    customs: Option<&WidgetRegistry>,
    viewport: Rect,
) {
    run_scene(
        arena,
        idx,
        rects,
        interner,
        text,
        hover,
        items,
        customs,
        None,
        None,
        Some(viewport),
    );
}
/// `build_scene_ex` with persistent-arena reuse (feature `persistent-arena`):
/// a subtree whose hash and rect match `prev` clones its recorded item range
/// instead of re-walking/re-measuring. `record` collects this frame's
/// per-node (start, len) ranges into `items` for the next frame. Buttons are
/// not skipped while hover is active (hover changes fill without changing
/// the hash) and `Custom` nodes are never skipped (paint may exceed the
/// `damage_key` contract).
#[allow(clippy::too_many_arguments)]
pub fn build_scene_persistent(
    arena: &Arena<Node>,
    idx: usize,
    rects: &FastMap<NodeId, Rect>,
    interner: &mut Interner,
    text: &mut TextCache,
    hover: Option<Point>,
    items: &mut Vec<DisplayItem>,
    customs: Option<&WidgetRegistry>,
    prev: Option<&PrevScene<'_>>,
    record: &mut FastMap<NodeId, (usize, usize)>,
    viewport: Option<Rect>,
) {
    run_scene(
        arena,
        idx,
        rects,
        interner,
        text,
        hover,
        items,
        customs,
        prev,
        Some(record),
        viewport,
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Cx {
        a: Arena<Node>,
        i: Interner,
        t: TextCache,
        c: LayoutCache,
    }
    impl Cx {
        fn new() -> Self {
            Self {
                a: Arena::default(),
                i: Interner::new(),
                t: TextCache::default(),
                c: LayoutCache::default(),
            }
        }
        fn add(&mut self, id: u64, kind: Kind, txt: &str, style: Style) -> usize {
            let mut n = Node::new(id, kind);
            (n.text, n.style) = (self.i.get_or_intern(txt), style);
            self.a.alloc(n)
        }
        fn push(&mut self, p: usize, c: usize) {
            if let Some(l) = self.a.get(p).last_child {
                self.a.get_mut(l).next_sibling = Some(c);
            } else {
                self.a.get_mut(p).first_child = Some(c);
            }
            let pn = self.a.get_mut(p);
            pn.last_child = Some(c);
            pn.child_count += 1;
        }
        fn arr(&mut self, root: usize, rect: Rect) -> FastMap<NodeId, Rect> {
            let (mut r, mut o) = (FastMap::default(), Vec::new());
            arrange(
                &self.a,
                &self.i,
                &mut self.t,
                &mut self.c,
                root,
                rect,
                &mut r,
                &mut o,
            );
            r
        }
    }

    #[test]
    fn layout_cache_damage_and_spatial_index() {
        let (mut cx, r) = (Cx::new(), Rect::new);
        let root = cx.add(
            1,
            Kind::Container,
            "",
            Style::default().row().gap(10.0).size(300.0, 50.0),
        );
        let a = cx.add(2, Kind::Container, "", Style::default().width(50.0));
        let b = cx.add(3, Kind::Container, "", Style::default().grow(1.0));
        cx.push(root, a);
        cx.push(root, b);
        hash_subtree(&mut cx.a, root);
        let rects = cx.arr(root, r(0.0, 0.0, 300.0, 50.0));
        assert_eq!(
            (rects[&2], rects[&3]),
            (r(0.0, 0.0, 50.0, 50.0), r(60.0, 0.0, 240.0, 50.0))
        );
        let hashes: FastMap<_, _> = rects.keys().map(|&id| (id, cx.a.get(root).hash)).collect();
        let old = Retained {
            rects: rects.clone(),
            hashes: hashes.clone(),
            ..Retained::default()
        };
        assert!(diff(&old, &rects, &hashes).is_empty());
        let hb = cx.c.hits;
        let _ = measure(
            &cx.a,
            &cx.i,
            &mut cx.t,
            &mut cx.c,
            root,
            Size::new(300.0, 50.0),
        );
        assert!(cx.c.hits > hb);

        let sr: FastMap<_, _> = [
            (1, r(0.0, 0.0, 100.0, 100.0)),
            (2, r(10.0, 10.0, 100.0, 100.0)),
            (3, r(500.0, 500.0, 20.0, 20.0)),
        ]
        .into_iter()
        .collect();
        let ix = SpatialIndex::build(&sr, &[1, 2, 3]);
        assert_eq!(
            (
                ix.query(Point::new(50.0, 50.0), &sr),
                ix.query(Point::new(505.0, 505.0), &sr)
            ),
            (vec![2, 1], vec![3])
        );
        assert!(ix.query(Point::new(300.0, 50.0), &sr).is_empty());
    }

    #[test]
    fn fixed_leaf_skips_text_not_custom() {
        use alloc::rc::Rc;
        use core::cell::Cell;
        struct W(Rc<Cell<u32>>);
        impl CustomWidget for W {
            fn measure(&self, _: Size) -> Size {
                self.0.set(self.0.get() + 1);
                Size::ZERO
            }
            fn paint(&self, _: Rect, _: &mut Vec<DisplayItem>) {}
        }
        let mut cx = Cx::new();
        let w = f32::from_bits(0x7fc0_0123);
        let lab = cx.add(1, Kind::Label, "", Style::default().size(w, -0.0));
        let cus = cx.add(2, Kind::Custom, "", Style::default().size(30.0, 40.0));
        hash_subtree(&mut cx.a, lab);
        hash_subtree(&mut cx.a, cus);
        let m = measure(
            &cx.a,
            &cx.i,
            &mut cx.t,
            &mut cx.c,
            lab,
            Size::new(100.0, 100.0),
        );
        assert_eq!(
            (m.w.to_bits(), m.h.to_bits(), cx.t.misses, cx.c.is_empty()),
            (w.to_bits(), (-0.0f32).to_bits(), 0, true)
        );
        let (calls, mut regs) = (Rc::new(Cell::new(0)), WidgetRegistry::default());
        regs.insert(2, Box::new(W(calls.clone())));
        assert_eq!(
            measure_ex(
                &cx.a,
                &cx.i,
                &mut cx.t,
                &mut cx.c,
                cus,
                Size::new(100.0, 100.0),
                Some(&regs)
            ),
            Size::new(30.0, 40.0)
        );
        assert_eq!(calls.get(), 1);
    }

    #[test]
    fn persistent_scene_and_viewport_pruning() {
        let (mut cx, r) = (Cx::new(), Rect::new);
        let root = cx.add(
            1,
            Kind::Container,
            "",
            Style::default()
                .bg(Color::from_hex(0x111111))
                .size(200.0, 100.0),
        );
        let labs: Vec<_> = ["aa", "bb", "cc"]
            .iter()
            .enumerate()
            .map(|(i, t)| {
                let c = cx.add(2 + i as u64, Kind::Label, t, Style::default());
                cx.push(root, c);
                c
            })
            .collect();
        hash_subtree(&mut cx.a, root);
        let vp1 = r(0.0, 0.0, 200.0, 100.0);
        let r1 = cx.arr(root, vp1);
        let h1: FastMap<_, _> = cx.a.iter_alive().map(|(_, n)| (n.id, n.hash)).collect();
        let (mut rec1, mut it1) = (FastMap::default(), Vec::new());
        build_scene_persistent(
            &cx.a,
            root,
            &r1,
            &mut cx.i,
            &mut cx.t,
            None,
            &mut it1,
            None,
            None,
            &mut rec1,
            Some(vp1),
        );
        cx.a.get_mut(labs[1]).text = cx.i.get_or_intern("zz");
        hash_subtree(&mut cx.a, root);
        let prev = PrevScene {
            subtree_hashes: &h1,
            rects: &r1,
            items_flat: &it1,
            ranges: &rec1,
            viewport: Some(vp1),
        };
        let (mut rec2, mut it2, mut fresh) = (FastMap::default(), Vec::new(), Vec::new());
        build_scene_persistent(
            &cx.a,
            root,
            &r1,
            &mut cx.i,
            &mut cx.t,
            None,
            &mut it2,
            None,
            Some(&prev),
            &mut rec2,
            Some(vp1),
        );
        build_scene_ex_vp(
            &cx.a, root, &r1, &mut cx.i, &mut cx.t, None, &mut fresh, None, vp1,
        );
        assert_eq!(format!("{it2:?}"), format!("{fresh:?}"));

        let sent = DisplayItem::Rect {
            rect: r(1.0, 2.0, 3.0, 4.0),
            color: Color::from_hex(0xff00ff),
            radius: 0.0,
            border: None,
        };
        it1[1] = sent.clone();
        let prev = PrevScene {
            subtree_hashes: &h1,
            rects: &r1,
            items_flat: &it1,
            ranges: &rec1,
            viewport: Some(vp1),
        };
        let (mut same, mut diff_vp, mut rec3) = (Vec::new(), Vec::new(), FastMap::default());
        build_scene_persistent(
            &cx.a,
            root,
            &r1,
            &mut cx.i,
            &mut cx.t,
            None,
            &mut same,
            None,
            Some(&prev),
            &mut rec3,
            Some(vp1),
        );
        build_scene_persistent(
            &cx.a,
            root,
            &r1,
            &mut cx.i,
            &mut cx.t,
            None,
            &mut diff_vp,
            None,
            Some(&prev),
            &mut rec3,
            Some(r(0.0, 0.0, 50.0, 50.0)),
        );
        assert_eq!(format!("{:?}", same.get(1)), format!("{:?}", Some(&sent)));
        assert_ne!(
            format!("{:?}", diff_vp.get(1)),
            format!("{:?}", Some(&sent))
        );

        let mut c2 = Cx::new();
        let bg = |c| Style::default().bg(Color::from_hex(c));
        let (rt, off, on) = (
            c2.add(1, Kind::Container, "", bg(0x111111)),
            c2.add(2, Kind::Container, "", bg(0x222222)),
            c2.add(3, Kind::Container, "", bg(0x333333)),
        );
        let lab = c2.add(4, Kind::Label, "overflow", Style::default());
        c2.push(rt, off);
        c2.push(rt, on);
        c2.push(off, lab);
        let rects: FastMap<_, _> = [
            (1, r(0.0, 0.0, 320.0, 200.0)),
            (2, r(500.0, 0.0, 50.0, 50.0)),
            (3, r(10.0, 10.0, 50.0, 50.0)),
            (4, r(-8.0, 0.0, 0.0, 20.0)),
        ]
        .into_iter()
        .collect();
        let mut out = Vec::new();
        build_scene_ex_vp(
            &c2.a,
            rt,
            &rects,
            &mut c2.i,
            &mut c2.t,
            None,
            &mut out,
            None,
            r(0.0, 0.0, 320.0, 200.0),
        );
        assert!(!out.iter().any(
            |i| matches!(i, DisplayItem::Rect { rect, .. } if *rect == r(500.0, 0.0, 50.0, 50.0))
        ));
        assert!(out.iter().any(|i| matches!(i, DisplayItem::Text(_))));
    }
}
