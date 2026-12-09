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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Container,
    Label,
    Button,
    TextInput,
    Checkbox,
    Slider,
    Progress,
    Image,
    /// User widget supplied through the `CustomWidget` trait (see `extend`).
    Custom,
}

/// A widget from another toolkit (Floem/Xilem-style custom view) hosted inside
/// IRUI's tree: it measures itself, paints into the shared scene, and
/// receives pointer events. Implementations are recreated by the view each
/// frame (immediate mode) and registered by node id for layout/paint.
pub trait CustomWidget: 'static {
    fn measure(&self, avail: Size) -> Size;
    fn paint(&self, rect: Rect, out: &mut Vec<DisplayItem>);
    /// Return true if consumed. `clicked` is a press edge inside `rect`
    /// (from last frame's layout, like every other widget). Once pressed,
    /// the widget captures the pointer: subsequent `dragging` events are
    /// delivered even outside `rect`, ending with `released`.
    fn on_event(&self, rect: Rect, ev: &WidgetEvent) -> bool {
        let _ = (rect, ev);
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

#[derive(Debug, Clone, PartialEq)]
pub struct AccessInfo {
    pub role: AccessRole,
    pub label: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AccessRole {
    Button,
    Slider,
    TextInput,
    ProgressBar,
    Text,
    Generic,
}

#[derive(Debug, Clone, Copy)]
pub struct WidgetEvent {
    pub mouse: Option<Point>,
    pub clicked: bool,
    pub dragging: bool,
    pub released: bool,
}

pub type WidgetRegistry = FastMap<NodeId, Box<dyn CustomWidget>>;

#[derive(Debug, Clone)]
pub struct Node {
    pub id: NodeId,
    pub kind: Kind,
    pub text: InternId,
    /// Slider position 0..1; otherwise unused.
    pub value: f64,
    pub checked: bool,
    #[doc(hidden)]
    pub disabled: bool,
    #[doc(hidden)]
    pub keyboard_button: bool,
    pub style: Style,
    pub first_child: Option<usize>,
    pub last_child: Option<usize>,
    pub next_sibling: Option<usize>,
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
}
impl Node {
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
        }
    }
}

/// One node of the live accessibility tree (`App::accessibility_tree`).
#[derive(Debug, Clone, PartialEq)]
pub struct AccessNode {
    pub id: NodeId,
    pub parent: Option<NodeId>,
    pub role: AccessRole,
    pub label: String,
    pub rect: Rect,
    pub focused: bool,
    pub disabled: bool,
    pub focusable: bool,
}

/// Snapshot a subtree as a standalone template (links remapped to template
/// indices, root's `next_sibling` cleared) for `Ui::memo` cloning.
pub fn capture_subtree(arena: &Arena<Node>, root: usize) -> Vec<Node> {
    fn visit(
        arena: &Arena<Node>,
        idx: usize,
        map: &mut FastMap<usize, usize>,
        out: &mut Vec<Node>,
    ) {
        let new_idx = out.len();
        map.insert(idx, new_idx);
        out.push(arena.get(idx).clone());
        let mut cur = arena.get(idx).first_child;
        while let Some(c) = cur {
            visit(arena, c, map, out);
            cur = arena.get(c).next_sibling;
        }
    }
    let mut map: FastMap<usize, usize> = FastMap::default();
    let mut out: Vec<Node> = Vec::new();
    visit(arena, root, &mut map, &mut out);
    for (&old, &new) in &map {
        let (fc, lc, ns) = {
            let n = arena.get(old);
            (n.first_child, n.last_child, n.next_sibling)
        };
        let node = &mut out[new];
        node.first_child = fc.and_then(|c| map.get(&c).copied());
        node.last_child = lc.and_then(|c| map.get(&c).copied());
        node.next_sibling = ns.and_then(|c| map.get(&c).copied());
    }
    if let Some(root_node) = out.first_mut() {
        root_node.next_sibling = None;
    }
    out
}

/// Children of `idx` in order, without mutating the arena.
pub fn children(arena: &Arena<Node>, idx: usize) -> Vec<usize> {
    let mut out = Vec::new();
    let mut cur = arena.get(idx).first_child;
    while let Some(i) = cur {
        out.push(i);
        cur = arena.get(i).next_sibling;
    }
    out
}

pub fn hash_subtree(arena: &mut Arena<Node>, idx: usize) -> u64 {
    fn rec(nodes: &mut [Node], idx: usize) -> (u64, u32) {
        let (own, first_child) = {
            let n = &mut nodes[idx];
            let mut h = mix_u64(0x2545_f491_4f6c_dd1d, n.id);
            h = mix_u64(
                h,
                (n.kind as u64)
                    | ((n.text.0 as u64) << 8)
                    | ((n.checked as u64) << 40)
                    | ((n.disabled as u64) << 41)
                    | ((n.child_count as u64) << 42),
            );
            if n.value != 0.0 {
                h = mix_u64(h, n.value.to_bits());
            }
            if n.custom_hash != 0 {
                h = mix_u64(h, n.custom_hash);
            }
            let own = mix_u64(h, n.style.hash());
            if n.first_child.is_none() {
                n.hash = own;
                n.own_hash = own;
                n.subtree_size = 1;
                return (own, 1);
            }
            (own, n.first_child)
        };
        let mut h = own;
        let mut size = 1u32;
        let mut cur = first_child;
        while let Some(c) = cur {
            let next = nodes[c].next_sibling;
            let (ch, csize) = rec(nodes, c);
            size += csize;
            h = mix_u64(h, ch);
            cur = next;
        }
        let node = &mut nodes[idx];
        node.hash = h;
        node.own_hash = own;
        node.subtree_size = size;
        (h, size)
    }
    rec(arena.as_mut_slice(), idx).0
}

// ---------------------------------------------------------------- layout

#[derive(Default)]
pub struct LayoutCache {
    map: FastMap<(u64, u32, u32), Size>,
    pub hits: u64,
    pub misses: u64,
}
impl LayoutCache {
    pub fn clear(&mut self) {
        self.map.clear();
    }
    pub fn len(&self) -> usize {
        self.map.len()
    }
    pub fn is_empty(&self) -> bool {
        self.map.is_empty()
    }
}

#[inline]
fn leaf_size(
    node: &Node,
    interner: &Interner,
    text: &mut TextCache,
    customs: Option<&WidgetRegistry>,
    avail: Size,
) -> Size {
    let pad = node.style.padding;
    let s = match node.kind {
        Kind::Label => {
            let text_size = text.measure_size(interner, node.text, node.style.font_size);
            // Wrap long labels to the available width (height grows).
            let avail_w = avail.w - pad.horizontal();
            let ts = if avail_w > 0.0 && text_size.w > avail_w {
                text.measure_wrapped_str(interner, node.text, node.style.font_size, avail_w)
            } else {
                text_size
            };
            Size::new(ts.w + pad.horizontal(), ts.h + pad.vertical())
        }
        Kind::Button => {
            let text_size = text.measure_size(interner, node.text, node.style.font_size);
            Size::new(
                (text_size.w + pad.horizontal()).max(64.0),
                (text_size.h + pad.vertical()).max(30.0),
            )
        }
        Kind::TextInput => {
            let text_size = text.measure_size(interner, node.text, node.style.font_size);
            Size::new(
                (text_size.w + pad.horizontal()).max(140.0),
                (text_size.h + pad.vertical()).max(30.0),
            )
        }
        Kind::Checkbox => {
            let text_size = text.measure_size(interner, node.text, node.style.font_size);
            Size::new(
                18.0 + 6.0 + text_size.w + pad.horizontal(),
                (18.0f32).max(text_size.h) + pad.vertical(),
            )
        }
        Kind::Slider => Size::new(node.style.width.unwrap_or(160.0), 24.0),
        Kind::Progress => Size::new(
            node.style.width.unwrap_or(200.0),
            node.style.height.unwrap_or(12.0),
        ),
        Kind::Image => Size::new(
            node.style.width.unwrap_or(48.0),
            node.style.height.unwrap_or(48.0),
        ),
        Kind::Custom => customs
            .and_then(|r| r.get(&node.id))
            .map(|w| w.measure(avail))
            .unwrap_or(Size::new(48.0, 48.0)),
        Kind::Container => Size::ZERO,
    };
    Size::new(
        node.style.width.unwrap_or(s.w),
        node.style.height.unwrap_or(s.h),
    )
}

// Only use this for a column calculation that discards intrinsic width.
fn fixed_text_input_height(node: &Node) -> Option<Size> {
    if node.kind == Kind::TextInput {
        node.style.height.map(|height| Size::new(0.0, height))
    } else {
        None
    }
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
    let node = arena.get(idx);
    // Built-in leaf_size returns explicit width and height unchanged. Avoid
    // measuring or caching by the paint hash when neither axis is intrinsic.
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
    if let Some(&s) = cache.map.get(&key) {
        cache.hits += 1;
        return s;
    }
    cache.misses += 1;
    let size = if node.kind != Kind::Container {
        leaf_size(node, interner, text, customs, avail)
    } else if let Some(cols) = node.style.grid_cols.filter(|&c| c > 0) {
        // Equal-track grid measure: width from widest cell, height from rows.
        let pad = node.style.padding;
        let n = node.child_count as usize;
        let rows = n.div_ceil(cols);
        let mut col_w = 0.0f32;
        let mut row_hs = vec![0.0f32; rows];
        let mut cur = node.first_child;
        let mut i = 0usize;
        while let Some(c) = cur {
            cur = arena.get(c).next_sibling;
            let cs = measure_ex(arena, interner, text, cache, c, avail, customs);
            let m = arena.get(c).style.margin;
            col_w = col_w.max(cs.w + m.horizontal());
            let r = i / cols;
            row_hs[r] = row_hs[r].max(cs.h + m.vertical());
            i += 1;
        }
        let gap = node.style.gap;
        let w = cols as f32 * col_w + (cols.saturating_sub(1) as f32) * gap + pad.horizontal();
        let h = row_hs.iter().sum::<f32>() + (rows.saturating_sub(1) as f32) * gap + pad.vertical();
        Size::new(
            node.style.width.unwrap_or(w),
            node.style.height.unwrap_or(h),
        )
    } else {
        let pad = node.style.padding;
        let n = node.child_count as usize;
        let gap_total = if n > 1 {
            node.style.gap * (n as f32 - 1.0)
        } else {
            0.0
        };
        let mut main = 0.0f32;
        let mut cross = 0.0f32;
        let mut cur = node.first_child;
        while let Some(c) = cur {
            cur = arena.get(c).next_sibling;
            let child = arena.get(c);
            let known = if node.style.direction == Direction::Column && node.style.width.is_some() {
                fixed_text_input_height(child)
            } else {
                None
            };
            let cs = known
                .unwrap_or_else(|| measure_ex(arena, interner, text, cache, c, avail, customs));
            let m = child.style.margin;
            let (cm, cc) = match node.style.direction {
                Direction::Row => (cs.w + m.horizontal(), cs.h + m.vertical()),
                Direction::Column => (cs.h + m.vertical(), cs.w + m.horizontal()),
            };
            main += cm;
            cross = cross.max(cc);
        }
        let (w, h) = match node.style.direction {
            Direction::Row => (main + gap_total + pad.horizontal(), cross + pad.vertical()),
            Direction::Column => (cross + pad.horizontal(), main + gap_total + pad.vertical()),
        };
        Size::new(
            node.style.width.unwrap_or(w),
            node.style.height.unwrap_or(h),
        )
    };
    cache.map.insert(key, size);
    size
}

/// Per-slot retained layout/hash snapshot for fast O(1) subtree skipping when
/// the tree's slot layout matches the previous frame.
#[derive(Debug, Clone, Copy)]
#[doc(hidden)]
pub struct PrevSlot {
    pub id: NodeId,
    pub own_hash: u64,
    pub sub_hash: u64,
    pub sub_size: u32,
    pub rect: Rect,
    pub avail: Size,
    pub measured: Size,
}

/// Top-down arrangement. `rects`/`order` (DFS paint order) are rebuilt each
/// non-skipped frame; measuring is what the cache saves.
#[allow(clippy::too_many_arguments)] // one arena-view struct would just mirror these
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
    arrange_ex(arena, interner, text, cache, idx, rect, rects, order, None)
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
    let mut scratch = Vec::new();
    arrange_ex_scratch(
        arena,
        interner,
        text,
        cache,
        idx,
        rect,
        rects,
        order,
        customs,
        &mut scratch,
    );
}

#[allow(clippy::too_many_arguments)]
fn arrange_ex_scratch(
    arena: &Arena<Node>,
    interner: &Interner,
    text: &mut TextCache,
    cache: &mut LayoutCache,
    idx: usize,
    rect: Rect,
    rects: &mut FastMap<NodeId, Rect>,
    order: &mut Vec<NodeId>,
    customs: Option<&WidgetRegistry>,
    scratch: &mut Vec<Size>,
) {
    let node = arena.get(idx);
    rects.insert(node.id, rect);
    order.push(node.id);
    if node.kind != Kind::Container {
        return;
    }
    let pad = node.style.padding;
    let content = Rect::new(
        rect.x + pad.left,
        rect.y + pad.top,
        (rect.w - pad.horizontal()).max(0.0),
        (rect.h - pad.vertical()).max(0.0),
    );
    let n_kids = node.child_count as usize;
    if n_kids == 0 {
        return;
    }
    if let Some(cols) = node.style.grid_cols.filter(|&c| c > 0) {
        let gap = node.style.gap;
        let cell_w = ((content.w - (cols - 1) as f32 * gap) / cols as f32).max(0.0);
        let kids = children(arena, idx);
        let base = scratch.len();
        scratch.reserve(kids.len());
        for &c in &kids {
            let cs = measure_ex(
                arena,
                interner,
                text,
                cache,
                c,
                Size::new(cell_w, content.h),
                customs,
            );
            scratch.push(cs);
        }
        let mut y = content.y;
        let mut row = 0usize;
        while row * cols < kids.len() {
            let end = ((row + 1) * cols).min(kids.len());
            let mut row_h = 0.0f32;
            for k in (row * cols)..end {
                row_h = row_h.max(scratch[base + k].h);
            }
            for col in 0..(end - row * cols) {
                let k = row * cols + col;
                let cc = kids[k];
                let cs = scratch[base + k];
                let m = arena.get(cc).style.margin;
                let w = match node.style.align {
                    Align::Stretch => (cell_w - m.horizontal()).max(0.0),
                    _ => cs.w.min(cell_w),
                };
                let child_rect = Rect::new(
                    content.x + col as f32 * (cell_w + gap) + m.left,
                    y + m.top,
                    w,
                    cs.h,
                );
                arrange_ex_scratch(
                    arena, interner, text, cache, cc, child_rect, rects, order, customs, scratch,
                );
            }
            y += row_h + gap;
            row += 1;
        }
        scratch.truncate(base);
        return;
    }
    let is_row = node.style.direction == Direction::Row;
    let content_main = if is_row { content.w } else { content.h };
    let content_cross = if is_row { content.h } else { content.w };
    let gap_total = if n_kids > 1 {
        node.style.gap * (n_kids as f32 - 1.0)
    } else {
        0.0
    };

    // Measure children, distribute leftover main-axis space to `grow`.
    let base = scratch.len();
    scratch.reserve(n_kids);
    let mut fixed_main = 0.0f32;
    let mut total_grow = 0.0f32;
    let avail = content_main.size(content_cross);
    let mut cur = node.first_child;
    while let Some(c) = cur {
        let child = arena.get(c);
        cur = child.next_sibling;
        let known = if !is_row && node.style.align == Align::Stretch {
            fixed_text_input_height(child)
        } else {
            None
        };
        let cs =
            known.unwrap_or_else(|| measure_ex(arena, interner, text, cache, c, avail, customs));
        scratch.push(cs);
        let m = child.style.margin;
        fixed_main += if is_row {
            cs.w + m.horizontal()
        } else {
            cs.h + m.vertical()
        };
        total_grow += child.style.grow.max(0.0);
    }
    let leftover = (content_main - fixed_main - gap_total).max(0.0);
    let mut used_main = fixed_main + gap_total;
    if total_grow > 0.0 {
        let mut i = 0usize;
        let mut cur = node.first_child;
        while let Some(c) = cur {
            let child = arena.get(c);
            cur = child.next_sibling;
            let g = child.style.grow.max(0.0);
            if g > 0.0 {
                let extra = leftover * g / total_grow;
                if is_row {
                    scratch[base + i].w += extra
                } else {
                    scratch[base + i].h += extra
                }
            }
            i += 1;
        }
        used_main = content_main;
    }
    let free = (content_main - used_main).max(0.0);
    let (mut cursor, spread_gap) = match node.style.justify {
        Justify::Start => (0.0f32, 0.0f32),
        Justify::Center => (free / 2.0, 0.0),
        Justify::End => (free, 0.0),
        Justify::SpaceBetween => {
            let g = if n_kids > 1 {
                free / (n_kids as f32 - 1.0)
            } else {
                0.0
            };
            (0.0, g)
        }
    };

    let mut i = 0usize;
    let mut cur = node.first_child;
    while let Some(c) = cur {
        let child = arena.get(c);
        cur = child.next_sibling;
        let m = child.style.margin;
        let mut cs = scratch[base + i];
        let (m_main_start, m_cross_start, m_main, m_cross) = if is_row {
            (m.left, m.top, m.horizontal(), m.vertical())
        } else {
            (m.top, m.left, m.vertical(), m.horizontal())
        };
        // Cross axis: stretch fills unless an explicit cross size is set
        // (CSS semantics, matching the taffy backend); otherwise measured.
        let cross_avail = (content_cross - m_cross).max(0.0);
        let explicit_cross = if is_row {
            child.style.height
        } else {
            child.style.width
        };
        let child_cross = match node.style.align {
            Align::Stretch => explicit_cross.map_or(cross_avail, |v| v.min(cross_avail)),
            _ => {
                let measured = if is_row { cs.h } else { cs.w };
                measured.min(cross_avail)
            }
        };
        if is_row {
            cs.h = child_cross
        } else {
            cs.w = child_cross
        }
        let cross_off = match node.style.align {
            Align::Start | Align::Stretch => 0.0,
            Align::Center => (cross_avail - child_cross) / 2.0,
            Align::End => cross_avail - child_cross,
        };
        let main_pos = cursor + m_main_start;
        let child_rect = if is_row {
            Rect::new(
                content.x + main_pos,
                content.y + m_cross_start + cross_off,
                cs.w,
                cs.h,
            )
        } else {
            Rect::new(
                content.x + m_cross_start + cross_off,
                content.y + main_pos,
                cs.w,
                cs.h,
            )
        };
        arrange_ex_scratch(
            arena, interner, text, cache, c, child_rect, rects, order, customs, scratch,
        );
        let child_main = if is_row { cs.w + m_main } else { cs.h + m_main };
        cursor += child_main + node.style.gap + spread_gap;
        i += 1;
    }
    scratch.truncate(base);
}

/// Incremental in-place arrange + diff against `prev_slots` and `retained`.
/// Returns `true` when the tree structure matched `prev_slots` 1-to-1 (so
/// `retained`, `prev_slots`, and `damage` are already completely up to date
/// without rebuilding HashMaps or visiting unchanged subtrees).
/// Returns `false` if structure diverged (caller falls back to full arrange+diff).
#[allow(clippy::too_many_arguments)]
#[doc(hidden)]
pub fn arrange_incremental(
    arena: &Arena<Node>,
    interner: &Interner,
    text: &mut TextCache,
    cache: &mut LayoutCache,
    root: usize,
    rect: Rect,
    retained: &mut Retained,
    prev_slots: &mut [PrevSlot],
    damage: &mut Damage,
    dirty_slots: &mut Vec<usize>,
    scratch: &mut Vec<Size>,
) -> bool {
    if prev_slots.len() != arena.alive() || prev_slots.len() != retained.rects.len() {
        return false;
    }
    // Verify slot-to-id alignment before mutating retained in place.
    // Fast sequential scan over contiguous slices (L1/L2 friendly).
    let nodes = arena.as_slice();
    for (n, ps) in nodes.iter().zip(prev_slots.iter()) {
        if n.id != ps.id {
            return false;
        }
    }
    dirty_slots.clear();
    arrange_inc_rec(
        arena,
        interner,
        text,
        cache,
        root,
        rect,
        retained,
        prev_slots,
        damage,
        dirty_slots,
        scratch,
    );
    true
}

#[allow(clippy::too_many_arguments)]
fn arrange_inc_rec(
    arena: &Arena<Node>,
    interner: &Interner,
    text: &mut TextCache,
    cache: &mut LayoutCache,
    idx: usize,
    rect: Rect,
    retained: &mut Retained,
    prev_slots: &mut [PrevSlot],
    damage: &mut Damage,
    dirty_slots: &mut Vec<usize>,
    scratch: &mut Vec<Size>,
) {
    let node = arena.get(idx);
    let ps = prev_slots[idx];
    // Fast subtree skip: identical subtree hash + identical rect => every
    // descendant has identical rect, own_hash, and info in `retained`/`prev_slots`.
    if ps.sub_hash == node.hash && ps.sub_size == node.subtree_size && ps.rect == rect {
        return;
    }
    let rect_changed = ps.rect != rect;
    let own_changed = ps.own_hash != node.own_hash;
    if rect_changed || own_changed {
        damage.add(ps.rect.union(rect));
        dirty_slots.push(idx);
        if rect_changed {
            retained.rects.insert(node.id, rect);
        }
        if own_changed {
            retained.hashes.insert(node.id, node.own_hash);
            retained.info.insert(node.id, (node.kind, node.text));
        }
    }
    prev_slots[idx] = PrevSlot {
        id: node.id,
        own_hash: node.own_hash,
        sub_hash: node.hash,
        sub_size: node.subtree_size,
        rect,
        avail: ps.avail,
        measured: ps.measured,
    };
    if node.kind != Kind::Container {
        return;
    }
    let pad = node.style.padding;
    let content = Rect::new(
        rect.x + pad.left,
        rect.y + pad.top,
        (rect.w - pad.horizontal()).max(0.0),
        (rect.h - pad.vertical()).max(0.0),
    );
    let n_kids = node.child_count as usize;
    if n_kids == 0 {
        return;
    }
    if let Some(cols) = node.style.grid_cols.filter(|&c| c > 0) {
        let gap = node.style.gap;
        let cell_w = ((content.w - (cols - 1) as f32 * gap) / cols as f32).max(0.0);
        let kids = children(arena, idx);
        let base = scratch.len();
        scratch.reserve(kids.len());
        for &c in &kids {
            let cs = measure_ex(
                arena,
                interner,
                text,
                cache,
                c,
                Size::new(cell_w, content.h),
                None,
            );
            scratch.push(cs);
        }
        let mut y = content.y;
        let mut row = 0usize;
        while row * cols < kids.len() {
            let end = ((row + 1) * cols).min(kids.len());
            let mut row_h = 0.0f32;
            for k in (row * cols)..end {
                row_h = row_h.max(scratch[base + k].h);
            }
            for col in 0..(end - row * cols) {
                let k = row * cols + col;
                let cc = kids[k];
                let cs = scratch[base + k];
                let m = arena.get(cc).style.margin;
                let w = match node.style.align {
                    Align::Stretch => (cell_w - m.horizontal()).max(0.0),
                    _ => cs.w.min(cell_w),
                };
                let child_rect = Rect::new(
                    content.x + col as f32 * (cell_w + gap) + m.left,
                    y + m.top,
                    w,
                    cs.h,
                );
                arrange_inc_rec(
                    arena,
                    interner,
                    text,
                    cache,
                    cc,
                    child_rect,
                    retained,
                    prev_slots,
                    damage,
                    dirty_slots,
                    scratch,
                );
            }
            y += row_h + gap;
            row += 1;
        }
        scratch.truncate(base);
        return;
    }
    let is_row = node.style.direction == Direction::Row;
    let content_main = if is_row { content.w } else { content.h };
    let content_cross = if is_row { content.h } else { content.w };
    let gap_total = if n_kids > 1 {
        node.style.gap * (n_kids as f32 - 1.0)
    } else {
        0.0
    };
    let base = scratch.len();
    scratch.reserve(n_kids);
    let mut fixed_main = 0.0f32;
    let mut total_grow = 0.0f32;
    let avail = content_main.size(content_cross);
    let mut cur = node.first_child;
    while let Some(c) = cur {
        let child = arena.get(c);
        cur = child.next_sibling;
        let ps_c = prev_slots[c];
        let known = if !is_row && node.style.align == Align::Stretch {
            fixed_text_input_height(child)
        } else {
            None
        };
        // Do not store a partial size: a later non-stretch frame may need its width.
        let cs = if let Some(size) = known {
            prev_slots[c].avail = Size::new(f32::NAN, f32::NAN);
            size
        } else if ps_c.sub_hash == child.hash && ps_c.avail == avail {
            cache.hits += 1;
            ps_c.measured
        } else {
            let s = measure_ex(arena, interner, text, cache, c, avail, None);
            prev_slots[c].avail = avail;
            prev_slots[c].measured = s;
            s
        };
        scratch.push(cs);
        let m = child.style.margin;
        fixed_main += if is_row {
            cs.w + m.horizontal()
        } else {
            cs.h + m.vertical()
        };
        total_grow += child.style.grow.max(0.0);
    }
    let leftover = (content_main - fixed_main - gap_total).max(0.0);
    let mut used_main = fixed_main + gap_total;
    if total_grow > 0.0 {
        let mut i = 0usize;
        let mut cur = node.first_child;
        while let Some(c) = cur {
            let child = arena.get(c);
            cur = child.next_sibling;
            let g = child.style.grow.max(0.0);
            if g > 0.0 {
                let extra = leftover * g / total_grow;
                if is_row {
                    scratch[base + i].w += extra
                } else {
                    scratch[base + i].h += extra
                }
            }
            i += 1;
        }
        used_main = content_main;
    }
    let free = (content_main - used_main).max(0.0);
    let (mut cursor, spread_gap) = match node.style.justify {
        Justify::Start => (0.0f32, 0.0f32),
        Justify::Center => (free / 2.0, 0.0),
        Justify::End => (free, 0.0),
        Justify::SpaceBetween => {
            let g = if n_kids > 1 {
                free / (n_kids as f32 - 1.0)
            } else {
                0.0
            };
            (0.0, g)
        }
    };
    let mut i = 0usize;
    let mut cur = node.first_child;
    while let Some(c) = cur {
        let child = arena.get(c);
        cur = child.next_sibling;
        let m = child.style.margin;
        let mut cs = scratch[base + i];
        let (m_main_start, m_cross_start, m_main, m_cross) = if is_row {
            (m.left, m.top, m.horizontal(), m.vertical())
        } else {
            (m.top, m.left, m.vertical(), m.horizontal())
        };
        let cross_avail = (content_cross - m_cross).max(0.0);
        let explicit_cross = if is_row {
            child.style.height
        } else {
            child.style.width
        };
        let child_cross = match node.style.align {
            Align::Stretch => explicit_cross.map_or(cross_avail, |v| v.min(cross_avail)),
            _ => {
                let measured = if is_row { cs.h } else { cs.w };
                measured.min(cross_avail)
            }
        };
        if is_row {
            cs.h = child_cross
        } else {
            cs.w = child_cross
        }
        let cross_off = match node.style.align {
            Align::Start | Align::Stretch => 0.0,
            Align::Center => (cross_avail - child_cross) / 2.0,
            Align::End => cross_avail - child_cross,
        };
        let main_pos = cursor + m_main_start;
        let child_rect = if is_row {
            Rect::new(
                content.x + main_pos,
                content.y + m_cross_start + cross_off,
                cs.w,
                cs.h,
            )
        } else {
            Rect::new(
                content.x + m_cross_start + cross_off,
                content.y + main_pos,
                cs.w,
                cs.h,
            )
        };
        let ps_c = prev_slots[c];
        if !(ps_c.sub_hash == child.hash
            && ps_c.sub_size == child.subtree_size
            && ps_c.rect == child_rect)
        {
            arrange_inc_rec(
                arena,
                interner,
                text,
                cache,
                c,
                child_rect,
                retained,
                prev_slots,
                damage,
                dirty_slots,
                scratch,
            );
        }
        let child_main = if is_row { cs.w + m_main } else { cs.h + m_main };
        cursor += child_main + node.style.gap + spread_gap;
        i += 1;
    }
    scratch.truncate(base);
}

trait SizeExt {
    fn size(self, cross: f32) -> Size;
}
impl SizeExt for f32 {
    fn size(self, cross: f32) -> Size {
        Size::new(self, cross)
    }
}

// ---------------------------------------------------------------- retained diff / damage

#[derive(Default, Clone)]
pub struct Damage {
    pub rects: Vec<Rect>,
}
impl Damage {
    pub fn add(&mut self, r: Rect) {
        if r.is_empty() {
            return;
        }
        // Coalesce overlapping rects or nearby rects whose union adds minimal
        // wasted gap area (e.g. consecutive rows in a column) without merging
        // unrelated regions into a full-screen bounding box.
        for existing in self.rects.iter_mut() {
            if existing.intersect(r.inflate(1.0)).area() > 0.0 || existing.intersect(r).area() > 0.0
            {
                *existing = existing.union(r);
                return;
            }
            let u = existing.union(r);
            if u.area() <= existing.area() + r.area() + 4096.0 {
                *existing = u;
                return;
            }
        }
        self.rects.push(r);
        if self.rects.len() > 8 {
            let all = self.rects.iter().fold(Rect::EMPTY, |a, r| a.union(*r));
            self.rects.clear();
            self.rects.push(all);
        }
    }
    pub fn is_empty(&self) -> bool {
        self.rects.iter().all(|r| r.is_empty())
    }
    pub fn bounds(&self) -> Rect {
        self.rects.iter().fold(Rect::EMPTY, |a, r| a.union(*r))
    }
    pub fn clear(&mut self) {
        self.rects.clear();
    }
}

#[derive(Default)]
pub struct Retained {
    pub rects: FastMap<NodeId, Rect>,
    pub hashes: FastMap<NodeId, u64>,
    pub info: FastMap<NodeId, (Kind, InternId)>,
    pub order: Vec<NodeId>,
}

/// Wire-ready snapshot of one arena node for the patch protocol.
/// identity, parent link, kind, resolved text, laid-out rect and the
/// node's own style. Produced by `App::arena_snapshot()` in the
/// front-ends; diffed/encoded by `irui-backend-web`.
#[derive(Debug, Clone, PartialEq)]
pub struct NodeSnapshot {
    /// Zero-based paint order among children of the same parent.
    pub sibling_index: usize,
    pub id: NodeId,
    pub parent: Option<NodeId>,
    pub kind: Kind,
    pub text: String,
    pub rect: Rect,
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
    pub fn build(rects: &FastMap<NodeId, Rect>, order: &[NodeId]) -> Self {
        let cell = 128.0f32;
        let mut ix = Self {
            cell,
            map: FastMap::default(),
            large: Vec::new(),
        };
        for (pos, &id) in order.iter().enumerate() {
            let Some(r) = rects.get(&id) else { continue };
            if r.is_empty() {
                continue;
            }
            let x0 = floorf(r.x / cell) as i32;
            let x1 = floorf((r.right() - 0.01) / cell) as i32;
            let y0 = floorf(r.y / cell) as i32;
            let y1 = floorf((r.bottom() - 0.01) / cell) as i32;
            let ncells = ((x1 - x0 + 1) * (y1 - y0 + 1)).max(0);
            if ncells > 64 {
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
        let mut cand: Vec<(usize, NodeId)> = Vec::new();
        if let Some(v) = self.map.get(&key) {
            cand.extend(v.iter().copied());
        }
        cand.extend(self.large.iter().copied());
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
            Some(&or) => {
                if old.hashes.get(id) != new_hashes.get(id) || or != nr {
                    d.add(or.union(nr));
                }
            }
        }
    }
    for (id, &or) in &old.rects {
        if !new_rects.contains_key(id) {
            d.add(or); // removed node: repaint what was under it
        }
    }
    d
}

// ---------------------------------------------------------------- scene building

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
    build_scene_ex(arena, idx, rects, interner, text, hover, items, None)
}

/// Previous frame's scene data for `build_scene_persistent` (experimental,
/// feature `persistent-arena`): per-node subtree hashes and rects, plus the
/// previous frame's flat item buffer with per-node (start, len) ranges into
/// it — recording ranges (not per-node item vecs) keeps reuse allocation-free
/// on the record side.
pub struct PrevScene<'a> {
    pub subtree_hashes: &'a FastMap<NodeId, u64>,
    pub rects: &'a FastMap<NodeId, Rect>,
    pub items_flat: &'a [DisplayItem],
    pub ranges: &'a FastMap<NodeId, (usize, usize)>,
    /// Viewport the previous build pruned against; reuse is only valid
    /// when the current build uses the same one (`None` = unpruned).
    pub viewport: Option<Rect>,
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
    build_scene_inner(
        arena, idx, rects, interner, text, hover, items, customs, None, None, None,
    )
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
    build_scene_inner(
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
    )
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
    build_scene_inner(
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
    )
}

#[allow(clippy::too_many_arguments)]
fn build_scene_inner(
    arena: &Arena<Node>,
    idx: usize,
    rects: &FastMap<NodeId, Rect>,
    interner: &mut Interner,
    text: &mut TextCache,
    hover: Option<Point>,
    items: &mut Vec<DisplayItem>,
    customs: Option<&WidgetRegistry>,
    prev: Option<&PrevScene<'_>>,
    mut record: Option<&mut FastMap<NodeId, (usize, usize)>>,
    viewport: Option<Rect>,
) {
    let node = arena.get(idx);
    let rect = rects[&node.id];
    let mark = items.len();
    if let Some(prev) = prev {
        if node.kind != Kind::Custom
            && !(node.kind == Kind::Button && hover.is_some())
            && prev.viewport == viewport
            && prev.subtree_hashes.get(&node.id) == Some(&node.hash)
            && prev.rects.get(&node.id) == Some(&rect)
        {
            if let Some(&(start, len)) = prev.ranges.get(&node.id) {
                items.extend(prev.items_flat[start..start + len].iter().cloned());
                if let Some(rec) = record.as_deref_mut() {
                    rec.insert(node.id, (mark, items.len() - mark));
                }
                return;
            }
        }
    }
    if emit_visible(node.kind, rect, viewport) {
        emit_node_items(node, rect, interner, text, hover, items, customs);
    }
    let mut cur = node.first_child;
    while let Some(c) = cur {
        cur = arena.get(c).next_sibling;
        build_scene_inner(
            arena,
            c,
            rects,
            interner,
            text,
            hover,
            items,
            customs,
            prev,
            record.as_deref_mut(),
            viewport,
        );
    }
    if let Some(rec) = record {
        rec.insert(node.id, (mark, items.len() - mark));
    }
}

/// Fast slot-indexed scene builder: reads rects directly from `slots[idx]`
/// (zero HashMap lookups), records each slot's `(start, len)` in `ranges` for
/// future in-place patching, and avoids cloning `Node` or allocating `String`s
/// for non-wrapped labels.
#[allow(clippy::too_many_arguments)]
#[doc(hidden)]
pub fn build_scene_slots(
    arena: &Arena<Node>,
    idx: usize,
    slots: &[PrevSlot],
    interner: &mut Interner,
    text: &mut TextCache,
    hover: Option<Point>,
    items: &mut Vec<DisplayItem>,
    ranges: &mut [(u32, u32)],
    customs: Option<&WidgetRegistry>,
    viewport: Rect,
) {
    let node = arena.get(idx);
    let rect = slots[idx].rect;
    let start = items.len() as u32;
    if emit_visible(node.kind, rect, Some(viewport)) {
        emit_node_items(node, rect, interner, text, hover, items, customs);
    }
    let len = items.len() as u32 - start;
    ranges[idx] = (start, len);
    let mut cur = node.first_child;
    while let Some(c) = cur {
        cur = arena.get(c).next_sibling;
        build_scene_slots(
            arena, c, slots, interner, text, hover, items, ranges, customs, viewport,
        );
    }
}

/// Patch only `dirty_slots` into the existing `items` buffer in place.
/// Returns `Some(batches_still_valid)` on success, or `None` if any dirty slot
/// changed item count (caller falls back to `build_scene_slots`).
#[allow(clippy::too_many_arguments)]
#[doc(hidden)]
pub fn patch_scene_slots(
    arena: &Arena<Node>,
    slots: &[PrevSlot],
    dirty_slots: &[usize],
    interner: &mut Interner,
    text: &mut TextCache,
    hover: Option<Point>,
    items: &mut [DisplayItem],
    ranges: &[(u32, u32)],
    customs: Option<&WidgetRegistry>,
    scratch: &mut Vec<DisplayItem>,
    viewport: Rect,
) -> Option<bool> {
    let mut batches_valid = true;
    for &idx in dirty_slots {
        let (start, old_len) = ranges[idx];
        scratch.clear();
        let slot_rect = slots[idx].rect;
        if emit_visible(arena.get(idx).kind, slot_rect, Some(viewport)) {
            emit_node_items(
                arena.get(idx),
                slot_rect,
                interner,
                text,
                hover,
                scratch,
                customs,
            );
        }
        if scratch.len() != old_len as usize {
            return None;
        }
        let s = start as usize;
        for (i, new_item) in scratch.drain(..).enumerate() {
            if batches_valid
                && crate::render::batch_key(&items[s + i]) != crate::render::batch_key(&new_item)
            {
                batches_valid = false;
            }
            items[s + i] = new_item;
        }
    }
    Some(batches_valid)
}

/// Text, slider thumbs and custom paint may extend beyond the layout rect.
fn emit_visible(kind: Kind, rect: Rect, viewport: Option<Rect>) -> bool {
    !matches!(kind, Kind::Container | Kind::Progress | Kind::Image)
        || viewport.is_none_or(|vp| !rect.intersect(vp).is_empty())
}

#[inline]
fn emit_node_items(
    node: &Node,
    rect: Rect,
    interner: &mut Interner,
    text: &mut TextCache,
    hover: Option<Point>,
    items: &mut Vec<DisplayItem>,
    customs: Option<&WidgetRegistry>,
) {
    let st = &node.style;

    match node.kind {
        Kind::Container => {
            if let Some(bg) = st.bg {
                items.push(DisplayItem::Rect {
                    rect,
                    color: bg,
                    radius: st.radius,
                    border: st.border,
                });
            }
        }
        Kind::Label => {
            let max_w = (rect.w - st.padding.horizontal()).max(0.0);
            // Fast path: cached single-line measurement avoids String/Vec allocations.
            let single_w = text.measure_size(interner, node.text, st.font_size).w;
            if max_w <= 0.0 || single_w <= max_w {
                items.push(DisplayItem::Text(TextItem {
                    origin: Point::new(rect.x + st.padding.left, rect.y + st.padding.top),
                    text: node.text,
                    size: st.font_size,
                    color: st.fg,
                }));
            } else {
                let full = interner.resolve(node.text).to_owned();
                let lines = wrap_lines(&full, max_w, |s| text.measure_any(s, st.font_size));
                if lines.len() <= 1 {
                    items.push(DisplayItem::Text(TextItem {
                        origin: Point::new(rect.x + st.padding.left, rect.y + st.padding.top),
                        text: node.text,
                        size: st.font_size,
                        color: st.fg,
                    }));
                } else {
                    let line_h = st.font_size * 1.25;
                    for (i, line) in lines.iter().enumerate() {
                        let id = interner.get_or_intern(line);
                        items.push(DisplayItem::Text(TextItem {
                            origin: Point::new(
                                rect.x + st.padding.left,
                                rect.y + st.padding.top + i as f32 * line_h,
                            ),
                            text: id,
                            size: st.font_size,
                            color: st.fg,
                        }));
                    }
                }
            }
        }
        Kind::Button => {
            let is_hover = !node.disabled && hover.is_some_and(|p| rect.contains(p));
            let bg = st.bg.unwrap_or(Color::from_hex(0x2e8bff));
            let bg = if is_hover {
                bg.lerp(Color::WHITE, 0.18)
            } else {
                bg
            };
            items.push(DisplayItem::Rect {
                rect,
                color: bg,
                radius: st.radius.max(6.0),
                border: st.border,
            });
            let ts = text.measure_size(interner, node.text, st.font_size);
            items.push(DisplayItem::Text(TextItem {
                origin: Point::new(
                    rect.x + (rect.w - ts.w) / 2.0,
                    rect.y + (rect.h - ts.h) / 2.0,
                ),
                text: node.text,
                size: st.font_size,
                color: st.fg,
            }));
        }
        Kind::TextInput => {
            let bg = st.bg.unwrap_or(Color::from_hex(0x1b1b22));
            items.push(DisplayItem::Rect {
                rect,
                color: bg,
                radius: st.radius.max(4.0),
                border: st.border.or(Some(Color::from_hex(0x55555f))),
            });
            let has_nl = interner.resolve(node.text).contains('\n');
            if has_nl {
                let full = interner.resolve(node.text).to_owned();
                let line_h = st.font_size * 1.25;
                let x = rect.x + st.padding.left.max(8.0);
                let y0 = rect.y + st.padding.top.max(6.0);
                for (i, line) in full.split('\n').enumerate() {
                    let id = interner.get_or_intern(line);
                    items.push(DisplayItem::Text(TextItem {
                        origin: Point::new(x, y0 + i as f32 * line_h),
                        text: id,
                        size: st.font_size,
                        color: st.fg,
                    }));
                }
            } else {
                let ts = text.measure_size(interner, node.text, st.font_size);
                items.push(DisplayItem::Text(TextItem {
                    origin: Point::new(
                        rect.x + st.padding.left.max(8.0),
                        rect.y + (rect.h - ts.h) / 2.0,
                    ),
                    text: node.text,
                    size: st.font_size,
                    color: st.fg,
                }));
            }
        }
        Kind::Checkbox => {
            let box_rect = Rect::new(rect.x, rect.y + (rect.h - 18.0) / 2.0, 18.0, 18.0);
            let fill = if node.checked {
                st.fg
            } else {
                st.bg.unwrap_or(Color::from_hex(0x2a2a33))
            };
            items.push(DisplayItem::Rect {
                rect: box_rect,
                color: fill,
                radius: 4.0,
                border: Some(st.fg),
            });
            if node.checked {
                let inner = Rect::new(box_rect.x + 5.0, box_rect.y + 5.0, 8.0, 8.0);
                items.push(DisplayItem::Rect {
                    rect: inner,
                    color: st.bg.unwrap_or(Color::from_hex(0x111116)),
                    radius: 2.0,
                    border: None,
                });
            }
            let ts = text.measure_size(interner, node.text, st.font_size);
            items.push(DisplayItem::Text(TextItem {
                origin: Point::new(rect.x + 24.0, rect.y + (rect.h - ts.h) / 2.0),
                text: node.text,
                size: st.font_size,
                color: st.fg,
            }));
        }
        Kind::Progress => {
            items.push(DisplayItem::Rect {
                rect,
                color: Color::from_hex(0x3c3c48),
                radius: 2.0,
                border: None,
            });
            let frac = node.value.clamp(0.0, 1.0) as f32;
            if frac > 0.0 {
                items.push(DisplayItem::Rect {
                    rect: Rect::new(rect.x, rect.y, rect.w * frac, rect.h),
                    color: st.bg.unwrap_or(Color::from_hex(0x2e8bff)),
                    radius: 2.0,
                    border: None,
                });
            }
        }
        Kind::Slider => {
            let track_h = 4.0;
            let track = Rect::new(rect.x, rect.y + (rect.h - track_h) / 2.0, rect.w, track_h);
            items.push(DisplayItem::Rect {
                rect: track,
                color: Color::from_hex(0x3c3c48),
                radius: 2.0,
                border: None,
            });
            let frac = node.value.clamp(0.0, 1.0) as f32;
            let filled_w = rect.w * frac;
            if filled_w > 0.0 {
                items.push(DisplayItem::Rect {
                    rect: Rect::new(rect.x, track.y, filled_w, track_h),
                    color: st.bg.unwrap_or(Color::from_hex(0x2e8bff)),
                    radius: 2.0,
                    border: None,
                });
            }
            let thumb_r = 8.0;
            let thumb = Rect::new(
                rect.x + filled_w - thumb_r,
                rect.y + (rect.h - thumb_r * 2.0) / 2.0,
                thumb_r * 2.0,
                thumb_r * 2.0,
            );
            items.push(DisplayItem::Rect {
                rect: thumb,
                color: Color::WHITE,
                radius: thumb_r,
                border: Some(Color::from_hex(0x888893)),
            });
        }
        Kind::Image => {
            // Draw at the styled size centred in the laid-out rect (a stretch
            // parent must not silently enlarge the image).
            let dw = st.width.map_or(rect.w, |w| w.min(rect.w));
            let dh = st.height.map_or(rect.h, |h| h.min(rect.h));
            let draw = Rect::new(
                rect.x + (rect.w - dw) / 2.0,
                rect.y + (rect.h - dh) / 2.0,
                dw,
                dh,
            );
            items.push(DisplayItem::Image {
                rect: draw,
                path: node.text,
                radius: st.radius,
            });
        }
        Kind::Custom => match customs.and_then(|r| r.get(&node.id)) {
            Some(w) => w.paint(rect, items),
            None => items.push(DisplayItem::Rect {
                rect,
                color: Color::from_hex(0x55555f),
                radius: st.radius,
                border: st.border,
            }),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn build_row() -> (Arena<Node>, Interner, usize) {
        let mut arena = Arena::default();
        let mut inr = Interner::new();
        let add = |arena: &mut Arena<Node>,
                   inr: &mut Interner,
                   id: u64,
                   kind: Kind,
                   txt: &str,
                   style: Style| {
            let mut n = Node::new(id, kind);
            n.text = inr.get_or_intern(txt);
            n.style = style;
            arena.alloc(n)
        };
        let root = add(
            &mut arena,
            &mut inr,
            1,
            Kind::Container,
            "",
            Style::default().row().gap(10.0).size(300.0, 50.0),
        );
        let a = add(
            &mut arena,
            &mut inr,
            2,
            Kind::Container,
            "",
            Style::default().width(50.0),
        );
        let b = add(
            &mut arena,
            &mut inr,
            3,
            Kind::Container,
            "",
            Style::default().grow(1.0),
        );
        for c in [a, b] {
            let last = arena.get(root).last_child;
            arena.get_mut(c).next_sibling = None;
            if let Some(l) = last {
                arena.get_mut(l).next_sibling = Some(c);
            } else {
                arena.get_mut(root).first_child = Some(c);
            }
            arena.get_mut(root).last_child = Some(c);
            arena.get_mut(root).child_count += 1;
        }
        (arena, inr, root)
    }

    #[test]
    fn fixed_leaf_dimensions_skip_text_but_not_custom_measurement() {
        use alloc::rc::Rc;
        use core::cell::Cell;

        struct Widget(Rc<Cell<u32>>);
        impl CustomWidget for Widget {
            fn measure(&self, _: Size) -> Size {
                self.0.set(self.0.get() + 1);
                Size::ZERO
            }
            fn paint(&self, _: Rect, _: &mut Vec<DisplayItem>) {}
        }

        let mut arena = Arena::default();
        let mut text = TextCache::default();
        let mut cache = LayoutCache::default();
        let strings = Interner::new();
        let mut node = Node::new(1, Kind::Label);
        let width = f32::from_bits(0x7fc0_0123);
        node.style = Style::default().size(width, -0.0);
        let label = arena.alloc(node);
        let mut custom = Node::new(2, Kind::Custom);
        custom.style = Style::default().size(30.0, 40.0);
        let custom = arena.alloc(custom);
        hash_subtree(&mut arena, label);
        hash_subtree(&mut arena, custom);
        let avail = Size::new(100.0, 100.0);

        let measured = measure(&arena, &strings, &mut text, &mut cache, label, avail);
        assert_eq!(measured.w.to_bits(), width.to_bits());
        assert_eq!(measured.h.to_bits(), (-0.0f32).to_bits());
        assert_eq!(text.misses, 0);
        assert!(cache.is_empty());

        let calls = Rc::new(Cell::new(0));
        let mut widgets = WidgetRegistry::default();
        widgets.insert(2, Box::new(Widget(calls.clone())));
        let measured = measure_ex(
            &arena,
            &strings,
            &mut text,
            &mut cache,
            custom,
            avail,
            Some(&widgets),
        );
        assert_eq!(measured, Size::new(30.0, 40.0));
        assert_eq!(calls.get(), 1);
    }

    #[test]
    fn spatial_index_query_topmost_first() {
        let mut rects = FastMap::default();
        rects.insert(1, Rect::new(0.0, 0.0, 100.0, 100.0));
        rects.insert(2, Rect::new(10.0, 10.0, 100.0, 100.0));
        rects.insert(3, Rect::new(500.0, 500.0, 20.0, 20.0));
        let ix = SpatialIndex::build(&rects, &[1, 2, 3]);
        assert_eq!(ix.query(Point::new(50.0, 50.0), &rects), vec![2, 1]);
        assert_eq!(ix.query(Point::new(505.0, 505.0), &rects), vec![3]);
        assert!(ix.query(Point::new(300.0, 50.0), &rects).is_empty());
    }

    #[test]
    fn row_layout_grow_and_gap() {
        let (mut arena, inr, root) = build_row();
        hash_subtree(&mut arena, root);
        let mut text = TextCache::default();
        let mut cache = LayoutCache::default();
        let mut rects = FastMap::default();
        let mut order = Vec::new();
        arrange(
            &arena,
            &inr,
            &mut text,
            &mut cache,
            root,
            Rect::new(0.0, 0.0, 300.0, 50.0),
            &mut rects,
            &mut order,
        );
        assert_eq!(rects[&2], Rect::new(0.0, 0.0, 50.0, 50.0));
        // b grows: 300 - 50 - gap10 = 240
        assert_eq!(rects[&3], Rect::new(60.0, 0.0, 240.0, 50.0));
    }

    #[test]
    fn damage_empty_when_identical() {
        let (mut arena, inr, root) = build_row();
        hash_subtree(&mut arena, root);
        let mut text = TextCache::default();
        let mut cache = LayoutCache::default();
        let mut rects = FastMap::default();
        let mut order = Vec::new();
        arrange(
            &arena,
            &inr,
            &mut text,
            &mut cache,
            root,
            Rect::new(0.0, 0.0, 300.0, 50.0),
            &mut rects,
            &mut order,
        );
        let mut hashes = FastMap::default();
        for id in rects.keys() {
            hashes.insert(*id, arena.get(root).hash);
        }
        // simpler: build retained from same rects/hashes twice
        let old = Retained {
            rects: rects.clone(),
            hashes: hashes.clone(),
            info: FastMap::default(),
            order: Vec::new(),
        };
        let d = diff(&old, &rects, &hashes);
        assert!(
            d.is_empty(),
            "identical frame must produce no damage: {:?}",
            d.rects
        );
        // second measure pass must hit the layout cache
        let hits_before = cache.hits;
        let _ = measure(
            &arena,
            &inr,
            &mut text,
            &mut cache,
            root,
            Size::new(300.0, 50.0),
        );
        assert!(cache.hits > hits_before);
    }

    #[test]
    fn persistent_scene_matches_fresh_build_after_leaf_change() {
        let mut arena = Arena::default();
        let mut inr = Interner::new();
        let add = |arena: &mut Arena<Node>,
                   inr: &mut Interner,
                   id: u64,
                   kind: Kind,
                   txt: &str,
                   style: Style| {
            let mut n = Node::new(id, kind);
            n.text = inr.get_or_intern(txt);
            n.style = style;
            arena.alloc(n)
        };
        let root = add(
            &mut arena,
            &mut inr,
            1,
            Kind::Container,
            "",
            Style::default().size(200.0, 100.0),
        );
        let mut labels = Vec::new();
        for (i, txt) in ["aa", "bb", "cc"].iter().enumerate() {
            let c = add(
                &mut arena,
                &mut inr,
                2 + i as u64,
                Kind::Label,
                txt,
                Style::default(),
            );
            let last = arena.get(root).last_child;
            arena.get_mut(c).next_sibling = None;
            if let Some(l) = last {
                arena.get_mut(l).next_sibling = Some(c);
            } else {
                arena.get_mut(root).first_child = Some(c);
            }
            arena.get_mut(root).last_child = Some(c);
            arena.get_mut(root).child_count += 1;
            labels.push(c);
        }
        let layout =
            |arena: &Arena<Node>, inr: &Interner, text: &mut TextCache, cache: &mut LayoutCache| {
                let mut rects = FastMap::default();
                let mut order = Vec::new();
                arrange_ex(
                    arena,
                    inr,
                    text,
                    cache,
                    root,
                    Rect::new(0.0, 0.0, 200.0, 100.0),
                    &mut rects,
                    &mut order,
                    None,
                );
                rects
            };
        let mut text = TextCache::default();
        let mut cache = LayoutCache::default();
        hash_subtree(&mut arena, root);
        let rects1 = layout(&arena, &inr, &mut text, &mut cache);
        let mut hashes1 = FastMap::default();
        for (_, n) in arena.iter_alive() {
            hashes1.insert(n.id, n.hash);
        }
        let mut rec1 = FastMap::default();
        let mut items1 = Vec::new();
        build_scene_persistent(
            &arena,
            root,
            &rects1,
            &mut inr,
            &mut text,
            None,
            &mut items1,
            None,
            None,
            &mut rec1,
            None,
        );
        assert_eq!(items1.len(), 3);

        // Frame 2: middle label changes text (same length, same layout).
        arena.get_mut(labels[1]).text = inr.get_or_intern("zz");
        hash_subtree(&mut arena, root);
        let rects2 = layout(&arena, &inr, &mut text, &mut cache);
        let prev = PrevScene {
            subtree_hashes: &hashes1,
            rects: &rects1,
            items_flat: &items1,
            ranges: &rec1,
            viewport: None,
        };
        let mut rec2 = FastMap::default();
        let mut items2 = Vec::new();
        build_scene_persistent(
            &arena,
            root,
            &rects2,
            &mut inr,
            &mut text,
            None,
            &mut items2,
            None,
            Some(&prev),
            &mut rec2,
            None,
        );
        let mut items_fresh = Vec::new();
        build_scene_ex(
            &arena,
            root,
            &rects2,
            &mut inr,
            &mut text,
            None,
            &mut items_fresh,
            None,
        );
        let dbg = |v: &[DisplayItem]| v.iter().map(|i| format!("{i:?}")).collect::<Vec<_>>();
        assert_eq!(
            dbg(&items2),
            dbg(&items_fresh),
            "persistent build must produce the fresh scene"
        );

        // Reuse proof: poison label 0's recorded items; an unchanged subtree
        // must surface the poison instead of regenerating its text.
        let sentinel = DisplayItem::Rect {
            rect: Rect::new(1.0, 2.0, 3.0, 4.0),
            color: Color::from_hex(0xff00ff),
            radius: 0.0,
            border: None,
        };
        items1[0] = sentinel.clone();
        let prev = PrevScene {
            subtree_hashes: &hashes1,
            rects: &rects1,
            items_flat: &items1,
            ranges: &rec1,
            viewport: None,
        };
        let mut items3 = Vec::new();
        let mut rec3 = FastMap::default();
        build_scene_persistent(
            &arena,
            root,
            &rects2,
            &mut inr,
            &mut text,
            None,
            &mut items3,
            None,
            Some(&prev),
            &mut rec3,
            None,
        );
        assert_eq!(
            format!("{:?}", items3.first()),
            format!("{:?}", Some(&sentinel)),
            "unchanged subtree must be reused"
        );
    }

    #[test]
    fn viewport_pruning_skips_offscreen_but_recurses_to_visible_overflow() {
        let mut arena: Arena<Node> = Arena::default();
        let mut inr = Interner::new();
        let bg = |c: u32| Style::default().bg(Color::from_hex(c));
        let mut mk = |id: u64, kind: Kind, style: Style| {
            let mut n = Node::new(id, kind);
            n.style = style;
            arena.alloc(n)
        };
        let root = mk(1, Kind::Container, bg(0x111111));
        let off = mk(2, Kind::Container, bg(0x222222));
        let on = mk(3, Kind::Container, bg(0x333333));
        let mut label = Node::new(4, Kind::Label);
        label.text = inr.get_or_intern("overflow");
        let lab = arena.alloc(label);
        arena.get_mut(root).first_child = Some(off);
        arena.get_mut(root).last_child = Some(on);
        arena.get_mut(off).next_sibling = Some(on);
        arena.get_mut(off).first_child = Some(lab);
        arena.get_mut(off).last_child = Some(lab);

        let mut rects: FastMap<NodeId, Rect> = FastMap::default();
        rects.insert(1, Rect::new(0.0, 0.0, 320.0, 200.0));
        rects.insert(2, Rect::new(500.0, 0.0, 50.0, 50.0));
        rects.insert(3, Rect::new(10.0, 10.0, 50.0, 50.0));
        rects.insert(4, Rect::new(20.0, 20.0, 80.0, 20.0));

        let mut text = TextCache::default();
        let mut items = Vec::new();
        build_scene_ex_vp(
            &arena,
            root,
            &rects,
            &mut inr,
            &mut text,
            None,
            &mut items,
            None,
            Rect::new(0.0, 0.0, 320.0, 200.0),
        );
        let rects_emitted: Vec<Rect> = items
            .iter()
            .filter_map(|i| match i {
                DisplayItem::Rect { rect, .. } => Some(*rect),
                _ => None,
            })
            .collect();
        assert!(
            rects_emitted.contains(&Rect::new(0.0, 0.0, 320.0, 200.0)),
            "root kept: {rects_emitted:?}"
        );
        assert!(
            rects_emitted.contains(&Rect::new(10.0, 10.0, 50.0, 50.0)),
            "visible child kept"
        );
        assert!(
            !rects_emitted.contains(&Rect::new(500.0, 0.0, 50.0, 50.0)),
            "offscreen child pruned: {rects_emitted:?}"
        );
        assert!(
            items.iter().any(|i| matches!(i, DisplayItem::Text(_))),
            "visible overflow descendant of pruned parent still emits"
        );
    }

    #[test]
    fn viewport_pruning_preserves_ink_from_a_label_outside_its_rect() {
        let mut arena = Arena::default();
        let mut interner = Interner::new();
        let mut label = Node::new(1, Kind::Label);
        label.text = interner.get_or_intern("overflow");
        let root = arena.alloc(label);
        let rects = [(1, Rect::new(-8.0, 0.0, 0.0, 20.0))].into_iter().collect();
        let mut items = Vec::new();
        build_scene_ex_vp(
            &arena,
            root,
            &rects,
            &mut interner,
            &mut TextCache::default(),
            None,
            &mut items,
            None,
            Rect::new(0.0, 0.0, 40.0, 20.0),
        );
        assert!(matches!(&items[..], [DisplayItem::Text(_)]));
    }

    #[test]
    fn persistent_reuse_requires_matching_viewport() {
        let mut arena: Arena<Node> = Arena::default();
        let mut inr = Interner::new();
        let mut root_node = Node::new(1, Kind::Container);
        root_node.style = Style::default().bg(Color::from_hex(0x111111));
        let root = arena.alloc(root_node);
        let mut lab = Node::new(2, Kind::Label);
        lab.text = inr.get_or_intern("hello");
        let child = arena.alloc(lab);
        arena.get_mut(root).first_child = Some(child);
        arena.get_mut(root).last_child = Some(child);

        let rects: FastMap<NodeId, Rect> = FastMap::default();
        let mut rects = rects;
        rects.insert(1, Rect::new(0.0, 0.0, 320.0, 200.0));
        rects.insert(2, Rect::new(0.0, 0.0, 100.0, 20.0));
        let mut text = TextCache::default();
        hash_subtree(&mut arena, root);
        let hashes: FastMap<NodeId, u64> =
            arena.iter_alive().map(|(_, n)| (n.id, n.hash)).collect();
        let vp1 = Rect::new(0.0, 0.0, 320.0, 200.0);

        let mut rec1 = FastMap::default();
        let mut items1 = Vec::new();
        build_scene_persistent(
            &arena,
            root,
            &rects,
            &mut inr,
            &mut text,
            None,
            &mut items1,
            None,
            None,
            &mut rec1,
            Some(vp1),
        );
        let sentinel = DisplayItem::Rect {
            rect: Rect::new(1.0, 2.0, 3.0, 4.0),
            color: Color::from_hex(0xff00ff),
            radius: 0.0,
            border: None,
        };
        items1[0] = sentinel.clone();
        let prev = PrevScene {
            subtree_hashes: &hashes,
            rects: &rects,
            items_flat: &items1,
            ranges: &rec1,
            viewport: Some(vp1),
        };
        // Same viewport: poisoned range is reused.
        let mut rec2 = FastMap::default();
        let mut items_same = Vec::new();
        build_scene_persistent(
            &arena,
            root,
            &rects,
            &mut inr,
            &mut text,
            None,
            &mut items_same,
            None,
            Some(&prev),
            &mut rec2,
            Some(vp1),
        );
        assert_eq!(
            format!("{:?}", items_same.first()),
            format!("{:?}", Some(&sentinel)),
            "same viewport reuses"
        );
        // Different viewport: no reuse, scene regenerated.
        let mut rec3 = FastMap::default();
        let mut items_diff = Vec::new();
        build_scene_persistent(
            &arena,
            root,
            &rects,
            &mut inr,
            &mut text,
            None,
            &mut items_diff,
            None,
            Some(&prev),
            &mut rec3,
            Some(Rect::new(0.0, 0.0, 100.0, 100.0)),
        );
        assert_ne!(
            format!("{:?}", items_diff.first()),
            format!("{:?}", Some(&sentinel)),
            "changed viewport rebuilds"
        );
    }
}
