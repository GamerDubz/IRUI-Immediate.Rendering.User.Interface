//! Immediate-mode `Ui` (egui) on top of a retained arena tree (GPUI), Elm
//! `Program` loop (Iced), reactive-signal dependency tracking (Slint), and the
//! frame pipeline: view -> hash -> cached layout -> diff -> damage -> pooled
//! scene -> batched GPU calls + CPU rasterizer.

use irui_core::core::*;
use irui_core::render::*;
use irui_core::tree::*;

pub const ROOT_ID: NodeId = 0xffff_ffff_ffff_fffe;

/// Persistent position and focus for one fixed-height [virtual scroll list](Ui::virtual_scroll).
#[derive(Debug)]
pub struct ScrollController {
    row_height: f32,
    offset: f64,
    pending_delta: f64,
    pending_row: Option<usize>,
    focused_row: Option<(NodeId, u64, usize)>,
}

impl ScrollController {
    /// Creates a controller for rows of a fixed height in pixels.
    ///
    /// Panics if the row height is not finite and positive.
    pub fn new(row_height: f32) -> Self {
        assert!(row_height.is_finite() && row_height > 0.0);
        Self {
            row_height,
            offset: 0.0,
            pending_delta: 0.0,
            pending_row: None,
            focused_row: None,
        }
    }

    /// Requests that the next view reveal a row by index.
    pub fn scroll_to_row(&mut self, index: usize) {
        self.pending_row = Some(index);
    }

    /// Scrolls by a pixel delta on the next view. Positive moves down.
    pub fn scroll_by(&mut self, pixels: f32) {
        if pixels.is_finite() {
            self.pending_delta += f64::from(pixels) / f64::from(self.row_height);
        }
    }

    /// Index of the first row on the last view, or zero when empty.
    pub fn first_visible_row(&self) -> usize {
        self.offset as usize
    }

    fn reveal(&mut self, index: usize, page: usize) {
        let first = self.first_visible_row();
        if index < first {
            self.offset = index as f64;
        } else if index - first >= page {
            self.offset = (index + 1 - page) as f64;
        }
    }
}

fn visible_rows(total: usize, start: f64, end: f64) -> std::ops::Range<usize> {
    (start.floor() as usize)..((end.ceil() as usize).min(total))
}

#[derive(Debug, Clone, Default)]
pub struct FrameInput {
    pub mouse: Option<Point>,
    /// Pointer pressed this frame (edge, not held). Hit-testing uses last
    /// frame's laid-out rects, available before the view runs.
    pub click_edge: bool,
    /// Pointer currently held down (slider drags, etc.).
    pub mouse_down: bool,
    /// Vertical wheel movement in physical pixels; positive scrolls down.
    pub scroll_y: f32,
    pub text: String,
    pub backspace: bool,
    /// Clipboard paste payload for this frame (platform-filled, e.g. Ctrl+V).
    pub paste: Option<String>,
    /// IME pre-edit composition string (display only until commit).
    pub ime_composition: Option<String>,
    /// IME committed string to insert at the cursor.
    pub ime_commit: Option<String>,
    /// Discrete key for this frame.
    pub key: Option<KeyAction>,
    /// An assistive-technology Click action directed to a node by identity.
    pub access_click: Option<NodeId>,
}
impl FrameInput {
    pub fn has_events(&self) -> bool {
        self.click_edge
            || self.mouse_down
            || self.scroll_y != 0.0
            || !self.text.is_empty()
            || self.backspace
            || self.paste.is_some()
            || self.ime_composition.is_some()
            || self.ime_commit.is_some()
            || self.key.is_some()
            || self.access_click.is_some()
    }
}

/// Elm architecture (from Iced). `view` may both return widget responses for
/// direct mutation (egui style) and queue messages via `*_msg` widgets which
/// the app drains into `update` after the view (Iced style).
///
/// Ordering contract (important when mixing both styles in one view):
/// all queued `Msg`s execute **after the entire view closure completes**, in
/// queue order. Inline mutations made during the view (e.g.
/// `ui.text_input(&mut model.name, ...)`) are therefore already visible to
/// `update` in the same frame. Don't queue a message expecting state from
/// *before* an inline mutation that precedes it in the same view — or record
/// the value you need inside the message itself.
///
/// Widget responses (`button().clicked()` etc.) hit-test against **last
/// frame's laid-out rects**, which are known before the view runs: a click
/// on a widget that first appears this frame registers next frame
/// (one-frame latency for newly-created widgets only).
pub trait Program {
    type Model;
    type Msg: Clone;
    fn update(model: &mut Self::Model, msg: Self::Msg);
    fn view(model: &mut Self::Model, ui: &mut Ui<'_, Self::Msg>);

    /// Observe the completed frame, including skipped frames. Model changes
    /// made here can be shown on the next frame with `App::wake_in`.
    fn after_frame(_app: &mut App<Self>, _input: &FrameInput)
    where
        Self: Sized,
    {
    }
}

// ---------------------------------------------------------------- Ui

/// A signal bound to a retained node: the fine-grained reactivity path.
/// Unlike `signal.get()` reads in the view, bindings mutate the node in
/// place after the view (before hashing), so a signal change alone —
/// with an otherwise identical view — still produces correct damage.
pub enum BoundValue {
    Text(Signal<String>),
    Number(Signal<f64>),
    Bool(Signal<bool>),
    /// Derived text recomputed each frame from captured state (Teksilo
    /// `Signal::map`-style): applied pre-hash like other bindings.
    DerivedText(std::rc::Rc<dyn Fn() -> String>),
}

/// One open container frame on `Ui`'s stack. Stores an inline small-table of
/// `(loc_hash, kind, count)` for the first 8 distinct call sites inside this
/// container so normal containers never touch the overflow HashMap.
#[derive(Clone, Copy)]
pub(crate) struct UiFrame {
    arena_idx: usize,
    parent_id: NodeId,
    inline: [(u64, u8, u32); 8],
    inline_len: u8,
}
impl UiFrame {
    #[inline(always)]
    fn new(arena_idx: usize, parent_id: NodeId) -> Self {
        Self {
            arena_idx,
            parent_id,
            inline: [(0, 0, 0); 8],
            inline_len: 0,
        }
    }
}

pub struct Ui<'a, M> {
    arena: &'a mut Arena<Node>,
    interner: &'a mut Interner,
    prev_rects: &'a FastMap<NodeId, Rect>,
    input: &'a FrameInput,
    viewport: Option<Size>,
    customs: &'a mut WidgetRegistry,
    access: &'a mut FastMap<NodeId, AccessInfo>,
    capture: &'a mut Option<NodeId>,
    bindings: &'a mut Vec<(NodeId, BoundValue)>,
    motions: &'a mut Vec<(u64, irui_core::anim::Spring)>,
    focus: &'a mut Option<NodeId>,
    focus_target: Option<NodeId>,
    focusables: &'a mut Vec<NodeId>,
    focused_button: Option<usize>,
    memo_templates: &'a mut FastMap<u64, (u64, Vec<Node>)>,
    loc_counts: FastMap<(NodeId, u64, u8), u32>,
    fmt_buf: String,
    memo_hits: &'a mut u64,
    memo_misses: &'a mut u64,
    stack: Vec<UiFrame>,
    next_key: Option<u64>,
    next_motion: Option<(u64, irui_core::anim::Spring)>,
    context: &'a Option<Box<dyn std::any::Any + Send>>,
    pub pending: Vec<M>,
    /// Node ids whose paint must be damaged this frame even if their
    /// structural hash is unchanged (custom-widget internal state changes).
    pub force_damage: Vec<NodeId>,
}

#[inline(always)]
fn location_hash(loc: &'static std::panic::Location<'static>) -> u64 {
    let ptr = loc.file().as_ptr() as usize as u64;
    let lc = ((loc.line() as u64) << 32) | (loc.column() as u64);
    mix_u64(ptr, lc)
}

impl<'a, M> Ui<'a, M> {
    /// Builds one view. Pass the last view's focusable IDs in `focusables`
    /// alongside its rectangles. The constructor resolves focus from them and
    /// clears the list for this view to repopulate.
    #[allow(clippy::too_many_arguments)] // one context bundle per collaborator; mirrors App fields
    pub fn new(
        arena: &'a mut Arena<Node>,
        interner: &'a mut Interner,
        prev_rects: &'a FastMap<NodeId, Rect>,
        input: &'a FrameInput,
        customs: &'a mut WidgetRegistry,
        access: &'a mut FastMap<NodeId, AccessInfo>,
        capture: &'a mut Option<NodeId>,
        bindings: &'a mut Vec<(NodeId, BoundValue)>,
        motions: &'a mut Vec<(u64, irui_core::anim::Spring)>,
        context: &'a Option<Box<dyn std::any::Any + Send>>,
        focus: &'a mut Option<NodeId>,
        focusables: &'a mut Vec<NodeId>,
        memo_templates: &'a mut FastMap<u64, (u64, Vec<Node>)>,
        memo_hits: &'a mut u64,
        memo_misses: &'a mut u64,
        root: usize,
    ) -> Self {
        Self::new_pooled(
            arena,
            interner,
            prev_rects,
            input,
            customs,
            access,
            capture,
            bindings,
            motions,
            context,
            focus,
            focusables,
            memo_templates,
            FastMap::default(),
            String::new(),
            Vec::new(),
            memo_hits,
            memo_misses,
            root,
        )
    }

    #[allow(clippy::too_many_arguments)] // one context bundle per collaborator; mirrors App fields
    pub(crate) fn new_pooled(
        arena: &'a mut Arena<Node>,
        interner: &'a mut Interner,
        prev_rects: &'a FastMap<NodeId, Rect>,
        input: &'a FrameInput,
        customs: &'a mut WidgetRegistry,
        access: &'a mut FastMap<NodeId, AccessInfo>,
        capture: &'a mut Option<NodeId>,
        bindings: &'a mut Vec<(NodeId, BoundValue)>,
        motions: &'a mut Vec<(u64, irui_core::anim::Spring)>,
        context: &'a Option<Box<dyn std::any::Any + Send>>,
        focus: &'a mut Option<NodeId>,
        focusables: &'a mut Vec<NodeId>,
        memo_templates: &'a mut FastMap<u64, (u64, Vec<Node>)>,
        mut loc_counts: FastMap<(NodeId, u64, u8), u32>,
        fmt_buf: String,
        mut stack: Vec<UiFrame>,
        memo_hits: &'a mut u64,
        memo_misses: &'a mut u64,
        root: usize,
    ) -> Self {
        // Route input to the candidate immediately, but keep the previous
        // focus until the candidate registers as focusable in this view.
        let clicked = input
            .mouse
            .filter(|_| input.click_edge)
            .and_then(|pointer| {
                focusables.iter().rev().copied().find(|id| {
                    prev_rects
                        .get(id)
                        .is_some_and(|rect| rect.contains(pointer))
                })
            });
        let focus_target = if let Some(id) = clicked {
            Some(id)
        } else if matches!(input.key, Some(KeyAction::Tab | KeyAction::BackTab))
            && !focusables.is_empty()
        {
            let count = focusables.len();
            let current = focus.and_then(|id| focusables.iter().position(|&entry| entry == id));
            let next = match (input.key, current) {
                (Some(KeyAction::Tab), Some(index)) => (index + 1) % count,
                (Some(KeyAction::Tab), None) => 0,
                (Some(KeyAction::BackTab), Some(index)) => (index + count - 1) % count,
                _ => count - 1,
            };
            Some(focusables[next])
        } else {
            *focus
        };
        focusables.clear();
        if !loc_counts.is_empty() {
            loc_counts.clear();
        }
        let root_id = arena.get(root).id;
        stack.clear();
        stack.push(UiFrame::new(root, root_id));
        Self {
            arena,
            interner,
            prev_rects,
            input,
            viewport: None,
            customs,
            access,
            capture,
            bindings,
            motions,
            next_motion: None,
            context,
            focus,
            focus_target,
            focusables,
            focused_button: None,
            memo_templates,
            loc_counts,
            fmt_buf,
            memo_hits,
            memo_misses,
            stack,
            next_key: None,
            pending: Vec::new(),
            force_damage: Vec::new(),
        }
    }

    #[inline(always)]
    fn push_frame(&mut self, idx: usize) {
        let id = self.arena.get(idx).id;
        self.stack.push(UiFrame::new(idx, id));
    }

    /// Scope all widget identities created inside `f` under `name` by
    /// wrapping them in a transparent container whose identity is keyed by
    /// the scope name *instead of* sibling position. Sibling insertions
    /// outside the scope (e.g. a toggling banner) then cannot shift the
    /// subtree's ids, preserving focus/hover/capture identity.
    #[track_caller]
    pub fn scope(&mut self, name: &str, f: impl FnOnce(&mut Self)) {
        self.next_key = Some(fnv1a(0x2545_f491_4f6c_dd1d, name.as_bytes()) ^ 0x5c09_e700);
        let idx = self.push_node(Kind::Container, "", Style::default(), 0.0, false);
        self.push_frame(idx);
        f(self);
        self.stack.pop();
    }

    /// Give the *next* widget created an explicit identity key: its node id
    /// is derived from the key instead of sibling position, so it stays
    /// stable when siblings are inserted/removed around it (dynamic lists).
    pub fn key(&mut self, key: u64) {
        self.next_key = Some(key);
    }

    /// Animate the *next* widget's rect toward its layout target with a
    /// spring (blit-style motion): layout still solves the target rect each
    /// frame; the springs (fixed 1/60 step per frame) interpolate the
    /// rendered rect from last frame's. The app schedules frames while a
    /// spring is moving. A new or reintroduced key snaps to its target.
    pub fn motion(&mut self, key: u64, spring: irui_core::anim::Spring) {
        self.next_motion = Some((key, spring));
    }

    /// Current viewport when the view is driven by an `App`.
    pub fn viewport(&self) -> Option<Size> {
        self.viewport
    }

    /// Typed ambient context set via `App::set_context` (blit-style `C`
    /// context, without the generic threading): theme/services lookup.
    pub fn context<T: std::any::Any>(&self) -> Option<&T> {
        self.context.as_deref().and_then(|b| b.downcast_ref::<T>())
    }

    /// The first focusable widget takes focus when there is no previous owner.
    fn focus_register(&mut self, id: NodeId) -> bool {
        let focused = *self.focus_target.get_or_insert(id) == id;
        if focused {
            *self.focus = Some(id);
        }
        self.focusables.push(id);
        focused
    }

    /// Memoized subtree: when `inputs` is unchanged since the last build
    /// under `key`, the closure is **not run at all** — the previously built
    /// subtree is cloned from template into this frame's arena. This lifts
    /// the per-wake view-build ceiling for large static regions (headers,
    /// sidebars, list rows that repeat). The container is keyed by `key`,
    /// so identity is position-independent.
    #[track_caller]
    pub fn memo(&mut self, key: u64, inputs: u64, f: impl FnOnce(&mut Self)) {
        if let Some((inp, template)) = self.memo_templates.get(&key) {
            if *inp == inputs {
                let template = template.clone();
                *self.memo_hits += 1;
                self.append_template(&template);
                return;
            }
        }
        *self.memo_misses += 1;
        self.next_key = Some(key ^ 0x4d45_4d4f);
        let idx = self.push_node(Kind::Container, "", Style::default(), 0.0, false);
        self.push_frame(idx);
        f(self);
        self.stack.pop();
        let template = capture_subtree(self.arena, idx);
        self.memo_templates.insert(key, (inputs, template));
    }

    fn append_template(&mut self, template: &[Node]) {
        if template.is_empty() {
            return;
        }
        let mut map: FastMap<usize, usize> = FastMap::default();
        for (ti, tn) in template.iter().enumerate() {
            let idx = self.arena.alloc(tn.clone());
            map.insert(ti, idx);
        }
        for (ti, tn) in template.iter().enumerate() {
            let idx = map[&ti];
            let node = self.arena.get_mut(idx);
            node.first_child = tn.first_child.and_then(|c| map.get(&c).copied());
            node.last_child = tn.last_child.and_then(|c| map.get(&c).copied());
            node.next_sibling = tn.next_sibling.and_then(|c| map.get(&c).copied());
        }
        let root_new = map[&0];
        let parent = self.stack.last().unwrap().arena_idx;
        let last = self.arena.get(parent).last_child;
        if let Some(l) = last {
            self.arena.get_mut(l).next_sibling = Some(root_new);
        } else {
            self.arena.get_mut(parent).first_child = Some(root_new);
        }
        self.arena.get_mut(parent).last_child = Some(root_new);
        self.arena.get_mut(parent).child_count += 1;
    }

    #[track_caller]
    #[inline]
    fn push_node(
        &mut self,
        kind: Kind,
        text: &str,
        style: Style,
        value: f64,
        checked: bool,
    ) -> usize {
        let text_id = self.interner.get_or_intern(text);
        self.push_node_interned(kind, text_id, style, value, checked)
    }

    #[track_caller]
    #[inline]
    fn push_node_interned(
        &mut self,
        kind: Kind,
        text_id: InternId,
        mut style: Style,
        value: f64,
        checked: bool,
    ) -> usize {
        let top = self.stack.last_mut().unwrap();
        let parent = top.arena_idx;
        let parent_id = top.parent_id;
        let mut id = mix_u64(parent_id, kind as u64 + 1);
        match self.next_key.take() {
            // Keyed identity replaces location/ordinal entirely.
            Some(k) => id = mix_u64(id, k ^ 0x4b45_795f),
            None => {
                let loc_hash = location_hash(std::panic::Location::caller());
                let kind_u8 = kind as u8;
                let len = top.inline_len as usize;
                let mut found = None;
                for slot in &mut top.inline[..len] {
                    if slot.0 == loc_hash && slot.1 == kind_u8 {
                        let o = slot.2;
                        slot.2 = o + 1;
                        found = Some(o);
                        break;
                    }
                }
                let ordinal = match found {
                    Some(o) => o,
                    None if len < 8 => {
                        top.inline[len] = (loc_hash, kind_u8, 1);
                        top.inline_len = (len + 1) as u8;
                        0
                    }
                    None => {
                        let e = self
                            .loc_counts
                            .entry((parent_id, loc_hash, kind_u8))
                            .or_insert(0);
                        let o = *e;
                        *e = o + 1;
                        o
                    }
                };
                id = mix_u64(id, loc_hash);
                id = mix_u64(id, ordinal as u64);
            }
        }
        if style.width.is_none() && kind == Kind::Slider {
            style.width = Some(160.0);
        }
        let mut node = Node::new(id, kind);
        node.text = text_id;
        node.style = style;
        node.value = value;
        node.checked = checked;
        if let Some((mk, tmpl)) = self.next_motion.take() {
            node.motion_key = mk;
            self.motions.push((mk, tmpl));
        }
        let idx = self.arena.alloc(node);
        // link into parent's child/sibling list (no allocation)
        let last = self.arena.get(parent).last_child;
        if let Some(l) = last {
            self.arena.get_mut(l).next_sibling = Some(idx);
        } else {
            self.arena.get_mut(parent).first_child = Some(idx);
        }
        let p = self.arena.get_mut(parent);
        p.last_child = Some(idx);
        p.child_count += 1;
        idx
    }

    #[track_caller]
    #[inline]
    fn node_id_peek(&self, kind: Kind) -> NodeId {
        // Must mirror push_node's id computation for the *next* child.
        let top = self.stack.last().unwrap();
        let parent_id = top.parent_id;
        let id = mix_u64(parent_id, kind as u64 + 1);
        match self.next_key {
            Some(k) => mix_u64(id, k ^ 0x4b45_795f),
            None => {
                let loc_hash = location_hash(std::panic::Location::caller());
                let kind_u8 = kind as u8;
                let len = top.inline_len as usize;
                for slot in &top.inline[..len] {
                    if slot.0 == loc_hash && slot.1 == kind_u8 {
                        return mix_u64(mix_u64(id, loc_hash), slot.2 as u64);
                    }
                }
                let ordinal = if len < 8 {
                    0
                } else {
                    self.loc_counts
                        .get(&(parent_id, loc_hash, kind_u8))
                        .copied()
                        .unwrap_or(0)
                };
                mix_u64(mix_u64(id, loc_hash), ordinal as u64)
            }
        }
    }

    fn prev_rect(&self, id: NodeId) -> Option<Rect> {
        self.prev_rects.get(&id).copied()
    }
    fn clicked_rect(&self, rect: Rect) -> bool {
        self.input.click_edge && self.input.mouse.is_some_and(|m| rect.contains(m))
    }

    // -- containers
    #[track_caller]
    #[inline]
    pub fn container(&mut self, style: Style, f: impl FnOnce(&mut Self)) {
        let idx = self.push_node(Kind::Container, "", style, 0.0, false);
        self.push_frame(idx);
        f(self);
        self.stack.pop();
    }
    #[track_caller]
    pub fn column(&mut self, style: Style, f: impl FnOnce(&mut Self)) {
        self.container(style.direction(Direction::Column), f)
    }
    #[track_caller]
    pub fn row(&mut self, style: Style, f: impl FnOnce(&mut Self)) {
        self.container(style.direction(Direction::Row), f)
    }
    /// Equal-track grid container (Taffy/Flexbox parity, simplified):
    /// children flow row-major into `cols` tracks of equal width.
    #[track_caller]
    pub fn grid(&mut self, cols: usize, style: Style, f: impl FnOnce(&mut Self)) {
        self.container(style.grid_cols(cols), f)
    }
    /// Titled window panel (microui `begin_window` analogue): a bordered
    /// container with a title label; body widgets go inside `f`.
    #[track_caller]
    pub fn window(&mut self, title: &str, style: Style, f: impl FnOnce(&mut Self)) {
        let pad = if style.padding == Edges::ZERO {
            Edges::all(12.0)
        } else {
            style.padding
        };
        let gap = if style.gap == 0.0 { 8.0 } else { style.gap };
        let radius = style.radius.max(8.0);
        let st = style
            .direction(Direction::Column)
            .padding(pad)
            .gap(gap)
            .radius(radius);
        let st = if st.bg.is_none() {
            st.bg(Color::from_hex(0x1e1e28))
        } else {
            st
        };
        let st = if st.border.is_none() {
            st.border(Color::from_hex(0x3c3c48))
        } else {
            st
        };
        self.container(st, |ui| {
            ui.label_styled(title, Style::default().fg(Color::WHITE).font_size(16.0));
            f(ui);
        });
    }

    /// Set the root container's style (call first in view).
    pub fn root_style(&mut self, style: Style) {
        let r = self.stack[0].arena_idx;
        self.arena.get_mut(r).style = style;
    }

    // -- widgets
    #[track_caller]
    pub fn label(&mut self, text: &str) {
        self.push_node(Kind::Label, text, Style::default(), 0.0, false);
    }
    #[track_caller]
    pub fn label_styled(&mut self, text: &str, style: Style) {
        self.push_node(Kind::Label, text, style, 0.0, false);
    }
    /// Zero-allocation formatted label: writes into a pooled scratch buffer
    /// instead of allocating a temporary `String` via `format!`.
    #[track_caller]
    #[inline]
    pub fn label_fmt(&mut self, args: std::fmt::Arguments<'_>) {
        self.label_fmt_styled(args, Style::default());
    }
    #[track_caller]
    #[inline]
    pub fn label_fmt_styled(&mut self, args: std::fmt::Arguments<'_>, style: Style) {
        self.fmt_buf.clear();
        std::fmt::write(&mut self.fmt_buf, args).expect("formatting a label into a String failed");
        let text_id = self.interner.get_or_intern(&self.fmt_buf);
        self.push_node_interned(Kind::Label, text_id, style, 0.0, false);
    }
    #[track_caller]
    pub fn spacer(&mut self, style: Style) {
        self.push_node(Kind::Container, "", style, 0.0, false);
    }
    #[track_caller]
    pub fn image(&mut self, path: &str, style: Style) {
        self.push_node(Kind::Image, path, style, 0.0, false);
    }

    /// Pointer button. Use [`Self::button_enabled`] for keyboard focus.
    #[track_caller]
    pub fn button(&mut self, text: &str) -> bool {
        self.button_styled(text, Style::default())
    }
    #[track_caller]
    #[inline]
    pub fn button_styled(&mut self, text: &str, style: Style) -> bool {
        self.button_impl(text, true, false, style)
    }

    /// A button with keyboard focus (Tab, Enter/Space) and a stable identity
    /// whether enabled or disabled. Disabled buttons cannot take focus or
    /// activate, but remain in the accessibility tree.
    #[track_caller]
    pub fn button_enabled(&mut self, text: &str, enabled: bool) -> bool {
        self.button_enabled_styled(text, enabled, Style::default())
    }

    /// Styled variant of [`Self::button_enabled`].
    #[track_caller]
    pub fn button_enabled_styled(&mut self, text: &str, enabled: bool, style: Style) -> bool {
        self.button_impl(text, enabled, true, style)
    }

    #[track_caller]
    fn button_impl(&mut self, text: &str, enabled: bool, keyboard: bool, style: Style) -> bool {
        let pad = if style.padding == Edges::ZERO {
            Edges::symmetric(14.0, 7.0)
        } else {
            style.padding
        };
        let style = style.fg(Color::WHITE).padding(pad).radius(6.0);
        let bg = style.bg.unwrap_or(Color::from_hex(0x2e8bff));
        let style = if enabled {
            style.bg(bg)
        } else {
            style.bg(bg.lerp(Color::from_hex(0x4a4a4a), 0.85))
        };
        let idx = self.push_node(Kind::Button, text, style, 0.0, false);
        let node = self.arena.get_mut(idx);
        node.disabled = !enabled;
        node.keyboard_button = enabled && keyboard;
        let id = node.id;
        if !enabled {
            return false;
        }
        let key_target = self.focus_target == Some(id);
        let focused = keyboard && self.focus_register(id);
        if keyboard && *self.focus == Some(id) {
            self.focused_button = Some(idx);
        }
        self.activated(id)
            || (focused
                && key_target
                && matches!(self.input.key, Some(KeyAction::Enter | KeyAction::Space)))
    }
    fn activated(&self, id: NodeId) -> bool {
        self.input.access_click == Some(id)
            || (self.input.click_edge && self.prev_rect(id).is_some_and(|r| self.clicked_rect(r)))
    }

    #[track_caller]
    pub fn button_msg(&mut self, text: &str, msg: M) -> bool
    where
        M: Clone,
    {
        let hit = self.button(text);
        if hit {
            self.pending.push(msg);
        }
        hit
    }
    #[track_caller]
    pub fn button_msg_styled(&mut self, text: &str, style: Style, msg: M) -> bool
    where
        M: Clone,
    {
        let hit = self.button_styled(text, style);
        if hit {
            self.pending.push(msg);
        }
        hit
    }

    #[track_caller]
    pub fn checkbox(&mut self, text: &str, value: &mut bool) -> bool {
        self.checkbox_styled(text, value, Style::default())
    }

    /// The foreground colors the label and outline. The background contrasts with the checked mark.
    #[track_caller]
    pub fn checkbox_styled(&mut self, text: &str, value: &mut bool, style: Style) -> bool {
        let hit = (self.input.click_edge || self.input.access_click.is_some())
            && self.activated(self.node_id_peek(Kind::Checkbox));
        if hit {
            *value = !*value;
        }
        let v = *value;
        self.push_node(Kind::Checkbox, text, style, 0.0, v);
        hit
    }

    /// Returns (changed, new_value 0..1).
    #[track_caller]
    pub fn slider(&mut self, value: f64, style: Style) -> (bool, f64) {
        let mut v = value.clamp(0.0, 1.0);
        let mut changed = false;
        if self.input.mouse_down {
            let id = self.node_id_peek(Kind::Slider);
            if let Some(r) = self.prev_rect(id) {
                if let Some(m) = self.input.mouse {
                    if r.inflate(6.0).contains(m) {
                        let nv = ((m.x - r.x) / r.w.max(1.0)).clamp(0.0, 1.0) as f64;
                        if (nv - v).abs() > f64::EPSILON {
                            v = nv;
                            changed = true;
                        }
                    }
                }
            }
        }
        let style = if style.bg.is_none() {
            style.bg(Color::from_hex(0x2e8bff))
        } else {
            style
        };
        self.push_node(Kind::Slider, "", style, v, false);
        (changed, v)
    }

    /// Signal-bound label: the retained node is mutated in place from the
    /// signal after the view (no `get()` tracking needed in the view).
    #[track_caller]
    pub fn label_signal(&mut self, sig: &Signal<String>) {
        self.label_signal_styled(sig, Style::default());
    }
    #[track_caller]
    pub fn label_signal_styled(&mut self, sig: &Signal<String>, style: Style) {
        let id = self.node_id_peek(Kind::Label);
        let initial = sig.peek();
        self.push_node(Kind::Label, &initial, style, 0.0, false);
        self.bindings.push((id, BoundValue::Text(sig.clone())));
    }

    /// Derived label: `compute` runs once per frame during binding
    /// application (pre-hash); the node is mutated in place like other
    /// bindings. Capture signals/state by reference or clone as needed.
    pub fn label_derived(&mut self, compute: impl Fn() -> String + 'static) {
        self.label_derived_styled(compute, Style::default());
    }
    pub fn label_derived_styled(&mut self, compute: impl Fn() -> String + 'static, style: Style) {
        let id = self.node_id_peek(Kind::Label);
        let initial = compute();
        self.push_node(Kind::Label, &initial, style, 0.0, false);
        self.bindings
            .push((id, BoundValue::DerivedText(std::rc::Rc::new(compute))));
    }

    /// Signal-bound checkbox: writes back to the signal on click.
    #[track_caller]
    pub fn checkbox_signal(&mut self, text: &str, sig: &Signal<bool>) -> bool {
        let id = self.node_id_peek(Kind::Checkbox);
        let hit = self.activated(id);
        if hit {
            sig.set(!sig.peek());
        }
        self.push_node(Kind::Checkbox, text, Style::default(), 0.0, sig.peek());
        self.bindings.push((id, BoundValue::Bool(sig.clone())));
        hit
    }

    /// Signal-bound slider: drags write back to the signal.
    #[track_caller]
    pub fn slider_signal(&mut self, sig: &Signal<f64>, style: Style) -> bool {
        let (changed, v) = self.slider(sig.peek(), style);
        if changed {
            sig.set(v);
        }
        // slider() already pushed a node with the pre-write value; register
        // the binding against that node's id (peek recomputes the same id
        // only before push — instead, bind by the id slider() used: it is
        // the last node created under the current parent).
        let last = self
            .arena
            .get(self.stack.last().unwrap().arena_idx)
            .last_child
            .unwrap();
        let id = self.arena.get(last).id;
        self.bindings.push((id, BoundValue::Number(sig.clone())));
        changed
    }

    /// Determinate progress bar: `fraction` is clamped to 0..1 and fed
    /// through the node value, so changes damage exactly the bar.
    pub fn progress(&mut self, fraction: f64, style: Style) {
        self.push_node(Kind::Progress, "", style, fraction.clamp(0.0, 1.0), false);
    }

    fn apply_edit(&self, buf: &mut String) -> bool {
        let mut changed = false;
        if self.input.backspace {
            #[cfg(feature = "grapheme")]
            {
                // Cursor is pinned at the end here: pop one whole cluster.
                let prev = irui_layout::grapheme::prev_grapheme_boundary(buf, buf.len());
                changed = prev < buf.len();
                buf.truncate(prev);
            }
            #[cfg(not(feature = "grapheme"))]
            {
                changed = buf.pop().is_some();
            }
        }
        if let Some(p) = &self.input.paste {
            if !p.is_empty() {
                buf.push_str(p);
                changed = true;
            }
        }
        if let Some(c) = &self.input.ime_commit {
            if !c.is_empty() {
                buf.push_str(c);
                changed = true;
            }
        }
        if !self.input.text.is_empty() {
            buf.push_str(&self.input.text);
            changed = true;
        }
        changed
    }

    /// Multi-line editor widget over a cursor-based `TextEditor`:
    /// discrete keys (arrows/home/end/delete), paste and IME commit insert
    /// at the cursor; IME composition is displayed at the cursor without
    /// mutating the buffer until commit.
    #[track_caller]
    pub fn text_editor(&mut self, ed: &mut TextEditor, placeholder: &str, style: Style) -> bool {
        let id = self.node_id_peek(Kind::TextInput);
        let focused = self.focus_register(id);
        let before = ed.clone();
        if focused {
            if let Some(k) = self.input.key {
                #[cfg(feature = "grapheme")]
                {
                    use irui_layout::grapheme::GraphemeEdit;
                    match k {
                        KeyAction::Left => ed.move_left_grapheme(),
                        KeyAction::Right => ed.move_right_grapheme(),
                        KeyAction::Delete => ed.delete_grapheme(),
                        _ => ed.apply_key(k),
                    }
                }
                #[cfg(not(feature = "grapheme"))]
                ed.apply_key(k);
            }
            if self.input.backspace {
                #[cfg(feature = "grapheme")]
                <TextEditor as irui_layout::grapheme::GraphemeEdit>::backspace_grapheme(ed);
                #[cfg(not(feature = "grapheme"))]
                ed.backspace();
            }
            if let Some(p) = &self.input.paste {
                let p = p.clone();
                ed.insert_str(&p);
            }
            if let Some(c) = &self.input.ime_commit {
                let c = c.clone();
                ed.insert_str(&c);
            }
            if !self.input.text.is_empty() {
                let t = self.input.text.clone();
                ed.insert_str(&t);
            }
        }
        let changed = *ed != before;
        self.push_text_field(&ed.text, ed.cursor, placeholder, style, focused);
        changed
    }

    /// Single-line text input. Keyboard editing applies only while this
    /// widget has focus (click-to-focus, Tab cycling, first focusable
    /// auto-focuses — see `focus_register`).
    #[track_caller]
    pub fn text_input(&mut self, buf: &mut String, placeholder: &str, style: Style) -> bool {
        let id = self.node_id_peek(Kind::TextInput);
        let focused = self.focus_register(id);
        let changed = if focused { self.apply_edit(buf) } else { false };
        self.push_text_field(buf, buf.len(), placeholder, style, focused);
        changed
    }

    /// Multi-line editor over a rope-backed buffer (feature `rope`):
    /// same focus/editing semantics as `text_editor`.
    #[cfg(feature = "rope")]
    #[track_caller]
    pub fn text_rope_editor(
        &mut self,
        ed: &mut irui_layout::rope_editor::RopeEditor,
        placeholder: &str,
        style: Style,
    ) -> bool {
        let id = self.node_id_peek(Kind::TextInput);
        let focused = self.focus_register(id);
        let before = ed.text();
        if focused {
            if let Some(k) = self.input.key {
                #[cfg(feature = "grapheme")]
                {
                    use irui_layout::grapheme::GraphemeEdit;
                    match k {
                        KeyAction::Left => ed.move_left_grapheme(),
                        KeyAction::Right => ed.move_right_grapheme(),
                        KeyAction::Delete => ed.delete_grapheme(),
                        _ => ed.apply_key(k),
                    }
                }
                #[cfg(not(feature = "grapheme"))]
                ed.apply_key(k);
            }
            if self.input.backspace {
                #[cfg(feature = "grapheme")]
                <irui_layout::rope_editor::RopeEditor as irui_layout::grapheme::GraphemeEdit>::backspace_grapheme(ed);
                #[cfg(not(feature = "grapheme"))]
                ed.backspace();
            }
            if let Some(p) = &self.input.paste {
                let p = p.clone();
                ed.insert_str(&p);
            }
            if let Some(c) = &self.input.ime_commit {
                let c = c.clone();
                ed.insert_str(&c);
            }
            if !self.input.text.is_empty() {
                let t = self.input.text.clone();
                ed.insert_str(&t);
            }
        }
        let text = ed.text();
        let changed = text != before;
        self.push_text_field(&text, ed.cursor, placeholder, style, focused);
        changed
    }

    /// Multi-line text area backed by a plain `String` (a rope-backed editor
    /// widget can replace this via `CustomWidget`). Same editing/shortcut
    /// semantics as `text_input`; `\n` in typed/pasted text breaks lines.
    #[track_caller]
    pub fn text_area(&mut self, buf: &mut String, placeholder: &str, style: Style) -> bool {
        let id = self.node_id_peek(Kind::TextInput);
        let focused = self.focus_register(id);
        let changed = if focused { self.apply_edit(buf) } else { false };
        self.push_text_field(buf, buf.len(), placeholder, style, focused);
        changed
    }

    #[track_caller]
    fn push_text_field(
        &mut self,
        text: &str,
        cursor: usize,
        placeholder: &str,
        style: Style,
        focused: bool,
    ) {
        let composition = self.input.ime_composition.as_deref().unwrap_or("");
        if focused && !composition.is_empty() {
            let cursor = text.floor_char_boundary(cursor);
            let preview = format!("{}{composition}{}", &text[..cursor], &text[cursor..]);
            self.push_node(Kind::TextInput, &preview, style, 0.0, false);
        } else if text.is_empty() {
            self.push_node(
                Kind::TextInput,
                placeholder,
                style.fg(Color::from_hex(0x8a8a95)),
                0.0,
                false,
            );
        } else {
            self.push_node(Kind::TextInput, text, style, 0.0, false);
        }
    }

    /// Host a foreign/custom widget (measured, painted, evented through the
    /// `CustomWidget` trait). Returns true if it consumed an event this frame.
    /// Pressing the widget captures the pointer: drag events keep arriving
    /// (with `dragging=true`) even outside its rect, until release.
    /// Repaints are driven by the widget's `damage_key()` (mixed into its
    /// node hash) plus forced damage when an event is handled.
    #[track_caller]
    pub fn custom(&mut self, widget: Box<dyn CustomWidget>, style: Style) -> bool {
        let id = self.node_id_peek(Kind::Custom);
        let prev = self.prev_rect(id);
        let clicked = prev.is_some_and(|r| self.clicked_rect(r));
        let was_captured = *self.capture == Some(id);
        if clicked {
            *self.capture = Some(id);
        }
        let released = was_captured && !self.input.mouse_down;
        let dragging = self.input.mouse_down && (clicked || was_captured);
        let ev = WidgetEvent {
            mouse: self.input.mouse,
            clicked,
            dragging,
            released,
        };
        let handled = if self.input.access_click == Some(id)
            && widget
                .accessibility()
                .is_some_and(|info| info.role == AccessRole::Button)
        {
            prev.is_some_and(|r| {
                widget.on_event(
                    r,
                    &WidgetEvent {
                        mouse: Some(Point::new(r.x + r.w / 2.0, r.y + r.h / 2.0)),
                        clicked: true,
                        dragging: false,
                        released: false,
                    },
                )
            })
        } else if clicked || was_captured {
            prev.is_some_and(|r| widget.on_event(r, &ev))
        } else {
            false
        };
        if released {
            *self.capture = None;
        }
        if widget.focusable() {
            self.focus_register(id);
        }
        let damage_key = widget.damage_key();
        let idx = self.push_node(Kind::Custom, "", style, 0.0, false);
        debug_assert_eq!(self.arena.get(idx).id, id);
        self.arena.get_mut(idx).custom_hash = damage_key;
        if handled {
            self.force_damage.push(id);
        }
        if let Some(info) = widget.accessibility() {
            self.access.insert(id, info);
        }
        self.customs.insert(id, widget);
        handled
    }

    /// Wheel movement over the current container's previous bounds.
    /// Pointer presses take precedence because hit tests use those same bounds.
    pub fn scroll_y(&self) -> f32 {
        let id = self.stack.last().expect("ui has a root").parent_id;
        if !self.input.click_edge
            && self.input.scroll_y.is_finite()
            && self
                .prev_rect(id)
                .is_some_and(|r| self.input.mouse.is_some_and(|p| r.contains(p)))
        {
            self.input.scroll_y
        } else {
            0.0
        }
    }

    /// Virtualised list (CPUI's headline case): renders only the rows inside
    /// `[scroll, scroll + viewport_h)`, with spacer heights standing in for
    /// the skipped ranges, so a 100,000-row list costs one viewport of nodes.
    /// `render_row` must produce rows of exactly `row_h` height.
    #[track_caller]
    pub fn virtual_list(
        &mut self,
        total: usize,
        row_h: f32,
        scroll: f32,
        viewport_h: f32,
        mut render_row: impl FnMut(&mut Self, usize),
    ) {
        if row_h <= 0.0 || total == 0 {
            return;
        }
        let max_scroll = (total as f32 * row_h - viewport_h).max(0.0);
        let scroll = scroll.clamp(0.0, max_scroll);
        let rows = visible_rows(
            total,
            f64::from(scroll / row_h),
            f64::from((scroll + viewport_h) / row_h),
        );
        if rows.start > 0 {
            self.spacer(Style::default().height(rows.start as f32 * row_h));
        }
        let remaining = total - rows.end;
        for i in rows {
            render_row(self, i);
        }
        if remaining > 0 {
            self.spacer(Style::default().height(remaining as f32 * row_h));
        }
    }

    /// Renders complete rows in a fixed-height viewport. Wheel steps accumulate
    /// in pixels and snap to row boundaries; Page Up/Down works while the list
    /// or a row control has keyboard focus. Rows must fit the controller's height.
    ///
    /// `row_key` returns a unique, stable item ID. `index_of` resolves a focused
    /// item after a reorder or deletion, and is called only when its old index
    /// no longer holds that ID. Render each row's controls in stable positions
    /// within the row to preserve their focus when the item moves.
    #[track_caller]
    pub fn virtual_scroll(
        &mut self,
        state: &mut ScrollController,
        total: usize,
        viewport_h: f32,
        row_key: impl Fn(usize) -> u64,
        index_of: impl Fn(u64) -> Option<usize>,
        mut render_row: impl FnMut(&mut Self, usize, u64),
    ) {
        let viewport_h = if viewport_h.is_finite() {
            viewport_h.max(0.0)
        } else {
            0.0
        };
        let page = ((f64::from(viewport_h) / f64::from(state.row_height)) as usize).min(total);
        let idx = self.push_node(
            Kind::Container,
            "",
            Style::default().height(viewport_h),
            0.0,
            false,
        );
        let list_id = self.arena.get(idx).id;
        let focused_row = state
            .focused_row
            .take()
            .filter(|&(id, _, _)| self.focus_target == Some(id));
        let delta = std::mem::take(&mut state.pending_delta);
        let requested = state.pending_row.take();
        if page == 0 {
            state.offset = 0.0;
            return;
        }
        self.push_frame(idx);
        state.scroll_by(self.scroll_y());
        let delta = delta + std::mem::take(&mut state.pending_delta);
        let max_offset = (total - page) as f64;
        state.offset = (state.offset + delta).clamp(0.0, max_offset);

        let page_delta = if self.focus_target == Some(list_id) || focused_row.is_some() {
            match self.input.key {
                Some(KeyAction::PageUp) => -(page as f64),
                Some(KeyAction::PageDown) => page as f64,
                _ => 0.0,
            }
        } else {
            0.0
        };
        if let Some(index) = requested {
            state.reveal(index.min(total - 1), page);
        } else if page_delta != 0.0 {
            state.offset = (state.offset + page_delta).clamp(0.0, max_offset).floor();
        } else if delta == 0.0 {
            if let Some((_, key, old_index)) = focused_row {
                let index = if old_index < total && row_key(old_index) == key {
                    Some(old_index)
                } else {
                    index_of(key).filter(|&i| i < total && row_key(i) == key)
                };
                if let Some(index) = index {
                    state.reveal(index, page);
                }
            }
        }

        self.focus_register(list_id);
        self.access.insert(
            list_id,
            AccessInfo {
                role: AccessRole::Generic,
                label: "Scrollable list".into(),
            },
        );
        let first = state.offset.floor();
        for i in visible_rows(total, first, first + page as f64) {
            let key = row_key(i);
            let focus_start = self.focusables.len();
            self.key(key);
            self.column(Style::default().height(state.row_height), |ui| {
                render_row(ui, i, key)
            });
            if let Some(id) = self
                .focus
                .filter(|id| self.focusables[focus_start..].contains(id))
            {
                state.focused_row = Some((id, key, i));
            }
        }
        // A page/wheel move or deletion can remove the active row. Keep the
        // viewport focused so subsequent Page Up/Down still works.
        if focused_row.is_some() && state.focused_row.is_none() {
            *self.focus = Some(list_id);
        }
        if *self.focus == Some(list_id) {
            let style = &mut self.arena.get_mut(idx).style;
            style.bg = Some(Color::TRANSPARENT);
            style.border = Some(Color::from_hex(0xffe080));
        }
        self.stack.pop();
    }
}

// ---------------------------------------------------------------- App

#[derive(Debug, Clone, Copy, Default)]
pub struct FrameStats {
    pub skipped: bool,
    pub nodes: usize,
    pub items: usize,
    pub batches: usize,
    pub damage_rects: usize,
    pub damage_area: f32,
    pub layout_hits: u64,
    pub layout_misses: u64,
}

/// One entry in the flight recorder: a frame's stats plus its wall-clock
/// duration. The recorder keeps the last 256 frames (oldest evicted), so a
/// bug report can attach `App::flight_recorder()` and show exactly what
/// the frame pipeline did frame by frame.
#[derive(Debug, Clone, Copy)]
pub struct FlightRecord {
    pub frame: u64,
    pub skipped: bool,
    pub nodes: usize,
    pub items: usize,
    pub batches: usize,
    pub damage_rects: usize,
    pub damage_area: f32,
    pub layout_hits: u64,
    pub layout_misses: u64,
    pub duration_us: u64,
}

const FLIGHT_CAPACITY: usize = 256;

#[derive(Debug, Default)]
pub struct Stats {
    pub frames: u64,
    pub skipped_frames: u64,
    pub paint_skipped_frames: u64,
    pub nodes_total: u64,
    pub items_total: u64,
    pub batches_total: u64,
    pub damage_rects_total: u64,
    pub memo_hits: u64,
    pub memo_misses: u64,
}

pub struct App<P: Program> {
    pub model: P::Model,
    pub viewport: Size,
    arena: Arena<Node>,
    interner: Interner,
    text_cache: TextCache,
    layout_cache: LayoutCache,
    retained: Retained,
    scene: Vec<DisplayItem>, // pooled: capacity retained across frames
    customs: WidgetRegistry, // rebuilt by the view each frame; cleared at frame start
    access_info: FastMap<NodeId, AccessInfo>, // ditto (custom-widget accessibility)
    hit_index: SpatialIndex, // rebuilt when retained swaps; used for hover on large trees
    hit_index_valid: bool,
    clipboard: Option<Box<dyn Clipboard>>, // set via set_clipboard (feature `clipboard` impls)
    file_dialog: Option<Box<dyn FileDialog>>, // set via set_file_dialog (feature `file-dialog` impl)
    perfetto: Option<crate::perfetto::Trace>,
    flight: std::collections::VecDeque<FlightRecord>, // ring, capped at FLIGHT_CAPACITY
    bindings: Vec<(NodeId, BoundValue)>, // rebuilt by view each frame; applied before hashing
    motions_pending: Vec<(u64, irui_core::anim::Spring)>,
    executor: irui_core::executor::Executor,
    motion_states: FastMap<u64, [irui_core::anim::Spring; 4]>,
    pending_force: Vec<NodeId>,
    last_damage: Vec<Rect>,
    ink_damage: InkDamage,
    context: Option<Box<dyn std::any::Any + Send>>,
    focus: Option<NodeId>,
    focusables: Vec<NodeId>, // previous frame's list at frame start (tab cycling), rebuilt by view
    memo_templates: FastMap<u64, (u64, Vec<Node>)>,
    loc_counts: FastMap<(NodeId, u64, u8), u32>,
    fmt_buf: String,
    ui_stack: Vec<UiFrame>,
    memo_hits: u64,
    memo_misses: u64,
    capture: Option<NodeId>, // pointer-captured custom widget
    pub renderer: CpuRenderer,
    pub gpu: NullGpu,
    pub stats: Stats,
    deps: Vec<(u64, u64)>,
    last_root_hash: Option<u64>,
    wake_at: Option<std::time::Instant>,
    motion_wake_at: Option<std::time::Instant>,
    last_root: usize,
    last_hover: Option<NodeId>,
    new_rects: FastMap<NodeId, Rect>,
    new_hashes: FastMap<NodeId, u64>,
    new_info: FastMap<NodeId, (Kind, InternId)>,
    new_order: Vec<NodeId>,
    prev_slots: Vec<PrevSlot>,
    #[cfg(not(feature = "persistent-arena"))]
    scene_ranges: Vec<(u32, u32)>,
    dirty_slots: Vec<usize>,
    #[cfg(not(feature = "persistent-arena"))]
    patch_scratch: Vec<DisplayItem>,
    arrange_scratch: Vec<Size>,
    batches: Vec<Batch>,
    scene_chunk_y: Vec<(f32, f32)>,
    // Persistent-arena prototype (feature `persistent-arena`): last
    // frame's per-node subtree items + subtree hashes, reused by
    // `build_scene_persistent` when hash+rect are unchanged.
    #[cfg(feature = "persistent-arena")]
    prev_flat: Vec<DisplayItem>,
    #[cfg(feature = "persistent-arena")]
    prev_ranges: FastMap<NodeId, (usize, usize)>,
    #[cfg(feature = "persistent-arena")]
    rec_ranges: FastMap<NodeId, (usize, usize)>,
    #[cfg(feature = "persistent-arena")]
    prev_subtree: FastMap<NodeId, u64>,
    prev_viewport: Option<Rect>,
    _program: std::marker::PhantomData<P>,
}

impl<P: Program> App<P> {
    pub fn new(model: P::Model, viewport: Size) -> Self {
        Self {
            model,
            viewport,
            arena: Arena::default(),
            interner: Interner::new(),
            text_cache: TextCache::default(),
            layout_cache: LayoutCache::default(),
            retained: Retained::default(),
            scene: Vec::new(),
            customs: FastMap::default(),
            access_info: FastMap::default(),
            hit_index: SpatialIndex::default(),
            hit_index_valid: false,
            clipboard: None,
            file_dialog: None,
            perfetto: None,
            flight: std::collections::VecDeque::new(),
            bindings: Vec::new(),
            motions_pending: Vec::new(),
            executor: irui_core::executor::Executor::new(),
            motion_states: FastMap::default(),
            pending_force: Vec::new(),
            last_damage: Vec::new(),
            ink_damage: InkDamage::default(),
            context: None,
            focus: None,
            focusables: Vec::new(),
            memo_templates: FastMap::default(),
            loc_counts: FastMap::default(),
            fmt_buf: String::with_capacity(64),
            ui_stack: Vec::with_capacity(32),
            memo_hits: 0,
            memo_misses: 0,
            capture: None,
            renderer: CpuRenderer::new(
                viewport.w as u32,
                viewport.h as u32,
                Color::from_hex(0x14141a),
            ),
            gpu: NullGpu::default(),
            stats: Stats::default(),
            deps: Vec::new(),
            last_root_hash: None,
            wake_at: None,
            motion_wake_at: None,
            last_root: 0,
            last_hover: None,
            new_rects: FastMap::default(),
            new_hashes: FastMap::default(),
            new_info: FastMap::default(),
            new_order: Vec::new(),
            prev_slots: Vec::new(),
            #[cfg(not(feature = "persistent-arena"))]
            scene_ranges: Vec::new(),
            dirty_slots: Vec::new(),
            #[cfg(not(feature = "persistent-arena"))]
            patch_scratch: Vec::new(),
            arrange_scratch: Vec::new(),
            batches: Vec::new(),
            scene_chunk_y: Vec::new(),
            #[cfg(feature = "persistent-arena")]
            prev_flat: Vec::new(),
            #[cfg(feature = "persistent-arena")]
            prev_ranges: FastMap::default(),
            #[cfg(feature = "persistent-arena")]
            rec_ranges: FastMap::default(),
            #[cfg(feature = "persistent-arena")]
            prev_subtree: FastMap::default(),
            prev_viewport: None,
            _program: std::marker::PhantomData,
        }
    }

    /// Install a shaping backend (e.g. cosmic-text); forces a full relayout.
    pub fn set_text_system(&mut self, sys: std::rc::Rc<dyn TextSystem>) {
        self.text_cache.set_system(sys);
        self.ink_damage = InkDamage::default();
        self.layout_cache.clear();
        self.retained = Retained::default();
        self.prev_slots.clear();
        #[cfg(not(feature = "persistent-arena"))]
        self.scene_ranges.clear();
        #[cfg(feature = "persistent-arena")]
        {
            self.prev_ranges.clear();
            self.prev_subtree.clear();
        }
        self.prev_viewport = None;
        self.last_root_hash = None;
        self.deps.clear();
    }

    /// Schedule a wakeup after `dur` (animation/timer): the platform loop
    /// sleeps until then (`WaitUntil`) instead of spinning. The frame at or
    /// after the deadline clears it.
    pub fn wake_in(&mut self, dur: std::time::Duration) {
        self.wake_at = Some(std::time::Instant::now() + dur);
    }
    /// Cancel the wake scheduled by [`Self::wake_in`], if any.
    /// Other sources of redraws are unaffected.
    pub fn cancel_wake(&mut self) {
        self.wake_at = None;
    }
    pub fn wake_deadline(&self) -> Option<std::time::Instant> {
        self.wake_at.into_iter().chain(self.motion_wake_at).min()
    }
    /// Spawn a cooperative task stepped once per frame (before the view).
    pub fn spawn_task(
        &mut self,
        name: impl Into<String>,
        f: impl FnMut() -> bool + 'static,
    ) -> irui_core::executor::TaskId {
        self.executor.spawn(name, f)
    }
    pub fn executor(&self) -> &irui_core::executor::Executor {
        &self.executor
    }
    /// Set keyboard focus by node id (platform adapters / assistive tech).
    pub fn set_focus_by_id(&mut self, id: Option<NodeId>) {
        if id.is_none_or(|id| self.focusables.contains(&id)) {
            self.focus = id;
        }
    }
    /// Store a typed ambient context readable via `Ui::context::<T>()`.
    pub fn set_context<T: std::any::Any + Send + 'static>(&mut self, ctx: T) {
        self.context = Some(Box::new(ctx));
    }
    /// Request a repaint of a node next frame (external invalidation).
    pub fn request_repaint(&mut self, id: NodeId) {
        self.pending_force.push(id);
    }
    /// Damage rects from the most recent non-skipped frame (empty if the
    /// last frame was skipped). Used by present-with-damage backends.
    pub fn last_damage_rects(&self) -> &[Rect] {
        &self.last_damage
    }

    fn record_flight(
        &mut self,
        s: &FrameStats,
        started: std::time::Instant,
        marks: crate::perfetto::Marks,
    ) {
        if self.flight.len() >= FLIGHT_CAPACITY {
            self.flight.pop_front();
        }
        let record = FlightRecord {
            frame: self.stats.frames,
            skipped: s.skipped,
            nodes: s.nodes,
            items: s.items,
            batches: s.batches,
            damage_rects: s.damage_rects,
            damage_area: s.damage_area,
            layout_hits: s.layout_hits,
            layout_misses: s.layout_misses,
            duration_us: started.elapsed().as_micros() as u64,
        };
        self.flight.push_back(record);
        if let Some(trace) = &mut self.perfetto {
            trace.push(started, record, marks, FLIGHT_CAPACITY);
        }
    }

    /// Recent frame records, oldest first. Attach these to bug reports to
    /// show frame skipping, layout, and repaint activity.
    pub fn flight_recorder(&self) -> &std::collections::VecDeque<FlightRecord> {
        &self.flight
    }

    /// Start a fresh, bounded capture of CPU frame phases. Disabled by default.
    pub fn enable_perfetto_trace(&mut self) {
        self.perfetto = Some(crate::perfetto::Trace::new(FLIGHT_CAPACITY));
    }

    /// Write the latest captured frames in Perfetto/Chrome Trace JSON format.
    /// Device spans time the caller, not GPU completion or display presentation.
    pub fn write_perfetto_trace(&self, out: impl std::io::Write) -> std::io::Result<()> {
        self.perfetto
            .as_ref()
            .ok_or_else(|| {
                std::io::Error::new(
                    std::io::ErrorKind::InvalidInput,
                    "Perfetto tracing was not enabled",
                )
            })?
            .write(out)
    }

    pub fn set_clipboard(&mut self, cb: Box<dyn Clipboard>) {
        self.clipboard = Some(cb);
    }
    pub fn paste_from_clipboard(&mut self) -> Option<String> {
        self.clipboard.as_mut().and_then(|c| c.get_text())
    }
    pub fn copy_to_clipboard(&mut self, text: &str) -> bool {
        self.clipboard.as_mut().is_some_and(|c| c.set_text(text))
    }

    pub fn set_file_dialog(&mut self, fd: Box<dyn FileDialog>) {
        self.file_dialog = Some(fd);
    }
    /// Blocking platform open-file dialog; `None` if unset or cancelled.
    pub fn pick_open_file(&self, title: &str) -> Option<std::path::PathBuf> {
        self.file_dialog.as_ref().and_then(|d| d.open_file(title))
    }
    /// Blocking platform save-file dialog; `None` if unset or cancelled.
    pub fn pick_save_file(&self, title: &str) -> Option<std::path::PathBuf> {
        self.file_dialog.as_ref().and_then(|d| d.save_file(title))
    }
    /// Blocking platform open-folder dialog; `None` if unset or cancelled.
    pub fn pick_folder(&self, title: &str) -> Option<std::path::PathBuf> {
        self.file_dialog.as_ref().and_then(|d| d.open_folder(title))
    }

    pub fn resize(&mut self, viewport: Size) {
        self.viewport = viewport;
        self.renderer.resize(viewport.w as u32, viewport.h as u32);
        self.layout_cache.clear();
        self.retained = Retained::default();
        self.prev_slots.clear();
        #[cfg(not(feature = "persistent-arena"))]
        self.scene_ranges.clear();
        self.last_root_hash = None;
        self.hit_index_valid = false;
        self.deps.clear();
    }

    pub fn frame(&mut self, input: &FrameInput) -> FrameStats {
        // Default device is the counting NullGpu (CPU renderer still paints).
        let mut dev = std::mem::take(&mut self.gpu);
        let s = self.render_frame(input, &mut dev);
        self.gpu = dev;
        self.finish_frame(input);
        s
    }

    /// Frame with an explicit GPU device (e.g. the wgpu backend). The device
    /// receives the batched scene exactly when damage exists.
    pub fn frame_with(&mut self, input: &FrameInput, device: &mut dyn GpuDevice) -> FrameStats {
        let stats = self.render_frame(input, device);
        self.finish_frame(input);
        stats
    }

    fn finish_frame(&mut self, input: &FrameInput) {
        self.motion_wake_at = self
            .has_active_motion()
            .then(|| std::time::Instant::now() + std::time::Duration::from_millis(16));
        P::after_frame(self, input);
    }

    fn has_active_motion(&self) -> bool {
        self.motion_states
            .values()
            .any(|springs| springs.iter().any(|spring| !spring.is_settled()))
    }

    fn render_frame(&mut self, input: &FrameInput, device: &mut dyn GpuDevice) -> FrameStats {
        let started = std::time::Instant::now();
        let mut marks = [None; 4];
        let trace_enabled = self.perfetto.is_some();
        let timestamp = || trace_enabled.then(|| started.elapsed().as_micros() as u64);
        self.stats.frames += 1;
        if self.wake_at.is_some_and(|t| std::time::Instant::now() >= t) {
            self.wake_at = None;
        }
        self.executor.step_all();
        self.arena.reset();
        let mut root_node = Node::new(ROOT_ID, Kind::Container);
        root_node.style = Style::default();
        let root = self.arena.alloc(root_node);
        self.last_root = root;

        self.customs.clear();
        self.access_info.clear();
        self.bindings.clear();
        self.motions_pending.clear();
        self.last_damage.clear();
        let prev_rects = std::mem::take(&mut self.retained.rects);
        let (pending, forced) = {
            let mut ui = Ui::new_pooled(
                &mut self.arena,
                &mut self.interner,
                &prev_rects,
                input,
                &mut self.customs,
                &mut self.access_info,
                &mut self.capture,
                &mut self.bindings,
                &mut self.motions_pending,
                &self.context,
                &mut self.focus,
                &mut self.focusables,
                &mut self.memo_templates,
                std::mem::take(&mut self.loc_counts),
                std::mem::take(&mut self.fmt_buf),
                std::mem::take(&mut self.ui_stack),
                &mut self.memo_hits,
                &mut self.memo_misses,
                root,
            );
            ui.viewport = Some(self.viewport);
            track_into(&mut self.deps, || P::view(&mut self.model, &mut ui));
            if let Some(idx) = ui.focused_button {
                let node = ui.arena.get_mut(idx);
                if *ui.focus == Some(node.id) {
                    node.style.border = Some(Color::from_hex(0xffe080));
                }
            }
            if ui.focus.is_some_and(|id| !ui.focusables.contains(&id)) {
                *ui.focus = None;
            }
            self.loc_counts = ui.loc_counts;
            self.fmt_buf = ui.fmt_buf;
            self.ui_stack = ui.stack;
            (
                std::mem::take(&mut ui.pending),
                std::mem::take(&mut ui.force_damage),
            )
        };
        self.retained.rects = prev_rects;

        let had_msgs = !pending.is_empty();
        for m in pending {
            P::update(&mut self.model, m);
        }

        // Apply signal bindings: mutate retained nodes in place from their
        // signals (fine-grained path). Runs before hashing so a signal-only
        // change changes the structural hash and damages correctly.
        if !self.bindings.is_empty() {
            let bindings = std::mem::take(&mut self.bindings);
            let by_id: FastMap<NodeId, usize> =
                self.arena.iter_alive().map(|(i, n)| (n.id, i)).collect();
            for (id, bound) in &bindings {
                let Some(&idx) = by_id.get(id) else { continue };
                match bound {
                    BoundValue::Text(sig) => {
                        let t = sig.peek();
                        let interned = self.interner.get_or_intern(&t);
                        self.arena.get_mut(idx).text = interned;
                    }
                    BoundValue::Number(sig) => {
                        self.arena.get_mut(idx).value = sig.peek();
                    }
                    BoundValue::Bool(sig) => {
                        self.arena.get_mut(idx).checked = sig.peek();
                    }
                    BoundValue::DerivedText(compute) => {
                        let t = compute();
                        let interned = self.interner.get_or_intern(&t);
                        self.arena.get_mut(idx).text = interned;
                    }
                }
            }
        }

        self.stats.memo_hits = self.memo_hits;
        self.stats.memo_misses = self.memo_misses;

        // Hash the view output (O(n) integer ops over the arena). A frame is
        // skipped only when the new tree is structurally identical to the
        // retained one, no events arrived, and hover did not move — layout,
        // scene building and painting (the expensive parts) are then all
        // avoided. The hash covers untracked model reads; signal deps are
        // still recorded for diagnostics.
        let root_hash = hash_subtree(&mut self.arena, root);
        let hover_now = self.hover_at(input.mouse);
        let hover_changed = hover_now != self.last_hover;
        let identical = self.last_root_hash == Some(root_hash);
        // Active motion springs and externally requested repaints must also
        // block skipping: view output can be identical while rendered rects
        // are still moving (or an external invalidation is pending).
        let previous_motions = self.motion_states.len();
        if previous_motions != 0 {
            let live: std::collections::HashSet<_, BuildFastHasher> = self
                .arena
                .iter_alive()
                .map(|(_, node)| node.motion_key)
                .filter(|&key| key != 0)
                .collect();
            self.motion_states.retain(|key, _| live.contains(key));
        }
        let motion_removed = previous_motions != self.motion_states.len();
        if !had_msgs
            && !input.has_events()
            && !hover_changed
            && identical
            && !motion_removed
            && !self.has_active_motion()
            && self.pending_force.is_empty()
            && forced.is_empty()
        {
            self.stats.skipped_frames += 1;
            let out = FrameStats {
                skipped: true,
                nodes: self.arena.alive(),
                items: self.scene.len(),
                ..Default::default()
            };
            self.record_flight(&out, started, marks);
            return out;
        }
        self.last_root_hash = Some(root_hash);
        marks[0] = timestamp();
        let hits0 = self.layout_cache.hits;
        let misses0 = self.layout_cache.misses;
        let viewport_rect = Rect::new(0.0, 0.0, self.viewport.w, self.viewport.h);
        let mut damage = Damage::default();
        // Persistent scene reuse compares last frame's rects with the current layout.
        const INCREMENTAL_LAYOUT: bool =
            irui_layout::USES_BUILT_IN_LAYOUT && !cfg!(feature = "persistent-arena");
        let used_incremental = if INCREMENTAL_LAYOUT
            && self.customs.is_empty()
            && !motion_removed
            && self.motion_states.is_empty()
            && self.motions_pending.is_empty()
            && !self.prev_slots.is_empty()
        {
            arrange_incremental(
                &self.arena,
                &self.interner,
                &mut self.text_cache,
                &mut self.layout_cache,
                root,
                viewport_rect,
                &mut self.retained,
                &mut self.prev_slots,
                &mut damage,
                &mut self.dirty_slots,
                &mut self.arrange_scratch,
            )
        } else {
            false
        };

        if !used_incremental {
            self.new_rects.clear();
            self.new_order.clear();
            self.new_hashes.clear();
            self.new_info.clear();
            irui_layout::arrange(
                &self.arena,
                &self.interner,
                &mut self.text_cache,
                &mut self.layout_cache,
                root,
                viewport_rect,
                &mut self.new_rects,
                &mut self.new_order,
                Some(&self.customs),
            );
            collect_info(&self.arena, root, &mut self.new_hashes, &mut self.new_info);

            // Motion: spring animated rects from last frame toward layout targets.
            if !self.motion_states.is_empty() || !self.motions_pending.is_empty() {
                let mut targets: Vec<(NodeId, u64, Rect)> = Vec::new();
                for (_, n) in self.arena.iter_alive() {
                    if n.motion_key != 0 {
                        if let Some(r) = self.new_rects.get(&n.id) {
                            targets.push((n.id, n.motion_key, *r));
                        }
                    }
                }
                let pending = std::mem::take(&mut self.motions_pending);
                for (id, key, target) in targets {
                    let springs = self.motion_states.entry(key).or_insert_with(|| {
                        let mk = |v: f64| irui_core::anim::Spring {
                            x: v,
                            v: 0.0,
                            target: v,
                            stiffness: 90.0,
                            damping: 14.0,
                        };
                        [
                            mk(target.x as f64),
                            mk(target.y as f64),
                            mk(target.w as f64),
                            mk(target.h as f64),
                        ]
                    });
                    // Adopt template stiffness/damping for newly-seen keys.
                    if let Some((_, tmpl)) = pending.iter().find(|(k, _)| *k == key) {
                        for s in springs.iter_mut() {
                            s.stiffness = tmpl.stiffness;
                            s.damping = tmpl.damping;
                        }
                    }
                    let vals = [
                        target.x as f64,
                        target.y as f64,
                        target.w as f64,
                        target.h as f64,
                    ];
                    for (s, t) in springs.iter_mut().zip(vals) {
                        s.target = t;
                        // Exact integrator: agrees with Euler at steady
                        // 1/60 (measured in irui-core anim tests) and
                        // stays stable if dt ever becomes wall-clock.
                        s.step_exact(1.0 / 60.0);
                    }
                    self.new_rects.insert(
                        id,
                        Rect::new(
                            springs[0].x as f32,
                            springs[1].x as f32,
                            springs[2].x.max(0.0) as f32,
                            springs[3].x.max(0.0) as f32,
                        ),
                    );
                }
            }

            damage = diff(&self.retained, &self.new_rects, &self.new_hashes);
        }

        let mut forced_all = forced;
        forced_all.append(&mut self.pending_force);
        for id in &forced_all {
            if !used_incremental {
                if let Some(r) = self.new_rects.get(id) {
                    damage.add(*r);
                }
            }
            if let Some(r) = self.retained.rects.get(id) {
                damage.add(*r);
            }
        }
        if hover_changed {
            if let Some(id) = self.last_hover {
                if let Some(r) = self.retained.rects.get(&id) {
                    damage.add(*r);
                }
            }
            let new_hover = if used_incremental {
                Self::hover_in_order(
                    input.mouse,
                    &self.retained.order,
                    &self.retained.rects,
                    &self.retained.info,
                )
            } else {
                Self::hover_in_order(
                    input.mouse,
                    &self.new_order,
                    &self.new_rects,
                    &self.new_info,
                )
            };
            if let Some(id) = new_hover {
                let r = if used_incremental {
                    self.retained.rects.get(&id)
                } else {
                    self.new_rects.get(&id)
                };
                if let Some(r) = r {
                    damage.add(*r);
                }
            }
            self.last_hover = hover_now.or(new_hover);
        } else {
            self.last_hover = hover_now;
        }

        let mut stats = FrameStats {
            skipped: false,
            nodes: self.arena.alive(),
            items: 0,
            batches: 0,
            damage_rects: 0,
            damage_area: 0.0,
            layout_hits: self.layout_cache.hits - hits0,
            layout_misses: self.layout_cache.misses - misses0,
        };

        let track_ink = !self.renderer.fb.is_empty() && self.text_cache.system().is_some();
        if damage.is_empty() && (!track_ink || identical) {
            self.stats.paint_skipped_frames += 1;
            // Identical structure: retained remains valid.
            let out = FrameStats {
                items: self.scene.len(),
                ..stats
            };
            self.record_flight(&out, started, marks);
            return out;
        }

        // Content viewport for build-time pruning: root rect ∪ damage
        // bounds. Items outside both cannot paint this frame; overflow
        // content inside damage (e.g. virtual-list rows) survives, and
        // anything entering visibility dirties layout and is rebuilt.
        marks[1] = timestamp();
        let content_viewport = viewport_rect.union(damage.bounds());

        #[cfg(not(feature = "persistent-arena"))]
        let (batches_valid, patched_scene) = {
            let can_patch = used_incremental
                && input.mouse.is_none()
                && !hover_changed
                && self.last_hover.is_none()
                && self.prev_viewport == Some(content_viewport)
                && self.scene_ranges.len() == self.arena.alive()
                && forced_all.is_empty();
            if can_patch {
                if let Some(bv) = patch_scene_slots(
                    &self.arena,
                    &self.prev_slots,
                    &self.dirty_slots,
                    &mut self.interner,
                    &mut self.text_cache,
                    input.mouse,
                    &mut self.scene,
                    &self.scene_ranges,
                    Some(&self.customs),
                    &mut self.patch_scratch,
                    content_viewport,
                ) {
                    // Expand touched chunk Y bounds conservatively so culling stays exact.
                    if !self.scene_chunk_y.is_empty() {
                        for &idx in &self.dirty_slots {
                            let (start, len) = self.scene_ranges[idx];
                            let s = start as usize;
                            for i in s..s + len as usize {
                                let (y0, y1) = item_y_span(&self.scene[i]);
                                let c = &mut self.scene_chunk_y[i / SCENE_CHUNK_SIZE];
                                c.0 = c.0.min(y0);
                                c.1 = c.1.max(y1);
                            }
                        }
                    }
                    (bv, true)
                } else {
                    self.scene.clear();
                    self.scene_ranges.resize(self.arena.alive(), (0, 0));
                    build_scene_slots(
                        &self.arena,
                        root,
                        &self.prev_slots,
                        &mut self.interner,
                        &mut self.text_cache,
                        input.mouse,
                        &mut self.scene,
                        &mut self.scene_ranges,
                        Some(&self.customs),
                        content_viewport,
                    );
                    (false, false)
                }
            } else if used_incremental {
                self.scene.clear();
                self.scene_ranges.resize(self.arena.alive(), (0, 0));
                build_scene_slots(
                    &self.arena,
                    root,
                    &self.prev_slots,
                    &mut self.interner,
                    &mut self.text_cache,
                    input.mouse,
                    &mut self.scene,
                    &mut self.scene_ranges,
                    Some(&self.customs),
                    content_viewport,
                );
                (false, false)
            } else {
                self.scene.clear();
                self.scene_ranges.clear();
                build_scene_ex_vp(
                    &self.arena,
                    root,
                    &self.new_rects,
                    &mut self.interner,
                    &mut self.text_cache,
                    input.mouse,
                    &mut self.scene,
                    Some(&self.customs),
                    content_viewport,
                );
                (false, false)
            }
        };
        #[cfg(feature = "persistent-arena")]
        let (batches_valid, patched_scene) = {
            std::mem::swap(&mut self.scene, &mut self.prev_flat);
            std::mem::swap(&mut self.prev_ranges, &mut self.rec_ranges);
            self.scene.clear();
            self.rec_ranges.clear();
            let prev = irui_core::tree::PrevScene {
                subtree_hashes: &self.prev_subtree,
                rects: &self.retained.rects,
                items_flat: &self.prev_flat,
                ranges: &self.prev_ranges,
                viewport: self.prev_viewport,
            };
            let prev = if self.prev_subtree.is_empty() {
                None
            } else {
                Some(&prev)
            };
            irui_core::tree::build_scene_persistent(
                &self.arena,
                root,
                &self.new_rects,
                &mut self.interner,
                &mut self.text_cache,
                input.mouse,
                &mut self.scene,
                Some(&self.customs),
                prev,
                &mut self.rec_ranges,
                Some(content_viewport),
            );
            (false, false)
        };
        self.prev_viewport = Some(content_viewport);
        if let Some(sys) = self.text_cache.system().filter(|_| track_ink) {
            self.ink_damage
                .update(&self.scene, &self.interner, sys, &mut damage);
            // CPU paint and presentation target whole pixels; carry that
            // coverage through even for fractional glyph origins and layout.
            for r in &mut damage.rects {
                let (x, y) = (r.x.floor(), r.y.floor());
                *r = Rect::new(x, y, r.right().ceil() - x, r.bottom().ceil() - y)
                    .intersect(viewport_rect);
            }
        }
        self.last_damage.extend_from_slice(&damage.rects);
        stats.damage_rects = damage.rects.len();
        stats.damage_area = damage.bounds().area();

        if !batches_valid {
            batch_into(&self.scene, &mut self.batches);
        }
        if !patched_scene {
            if self.scene.len() > SCENE_CHUNK_SIZE * 4 {
                build_scene_chunk_y(&self.scene, &mut self.scene_chunk_y);
            } else {
                self.scene_chunk_y.clear();
            }
        }
        marks[2] = timestamp();
        device.draw(&self.batches, &self.scene, &self.interner);
        marks[3] = timestamp();
        let chunk_y = if self.scene_chunk_y.is_empty() {
            None
        } else {
            Some(self.scene_chunk_y.as_slice())
        };
        let sys = self.text_cache.system();
        if let Some(sys) = sys.filter(|_| track_ink) {
            self.renderer.render_with_ink(
                &self.scene,
                &self.interner,
                &damage,
                sys,
                &self.ink_damage,
            );
        } else {
            self.renderer
                .render_with_chunks(&self.scene, &self.interner, &damage, sys, chunk_y);
        }

        if !used_incremental {
            std::mem::swap(&mut self.retained.rects, &mut self.new_rects);
            std::mem::swap(&mut self.retained.hashes, &mut self.new_hashes);
            std::mem::swap(&mut self.retained.info, &mut self.new_info);
            std::mem::swap(&mut self.retained.order, &mut self.new_order);
        }
        if INCREMENTAL_LAYOUT && !used_incremental {
            self.prev_slots.clear();
            let nodes = self.arena.as_slice();
            self.prev_slots.reserve(nodes.len());
            for n in nodes {
                let rect = self
                    .retained
                    .rects
                    .get(&n.id)
                    .copied()
                    .unwrap_or(Rect::EMPTY);
                self.prev_slots.push(PrevSlot {
                    id: n.id,
                    own_hash: n.own_hash,
                    sub_hash: n.hash,
                    sub_size: n.subtree_size,
                    rect,
                    avail: Size::new(-1.0, -1.0),
                    measured: Size::ZERO,
                });
            }
        }
        #[cfg(feature = "persistent-arena")]
        {
            self.prev_subtree.clear();
            for (_, n) in self.arena.iter_alive() {
                let (id, h) = (n.id, n.hash);
                self.prev_subtree.insert(id, h);
            }
        }
        // Spatial index is only needed for hover queries (mouse present).
        self.hit_index_valid = input.mouse.is_some();
        if self.hit_index_valid {
            self.hit_index = SpatialIndex::build(&self.retained.rects, &self.retained.order);
        }

        self.stats.nodes_total += stats.nodes as u64;
        self.stats.items_total += self.scene.len() as u64;
        self.stats.batches_total += self.batches.len() as u64;
        self.stats.damage_rects_total += damage.rects.len() as u64;

        let out = FrameStats {
            items: self.scene.len(),
            batches: self.batches.len(),
            ..stats
        };
        self.record_flight(&out, started, marks);
        out
    }

    fn hover_at(&self, mouse: Option<Point>) -> Option<NodeId> {
        let m = mouse?;
        let retained = &self.retained;
        if self.hit_index_valid && retained.order.len() > 256 {
            return self
                .hit_index
                .query(m, &retained.rects)
                .into_iter()
                .find(|id| retained.info.get(id).map(|(k, _)| *k) == Some(Kind::Button));
        }
        Self::hover_in_order(mouse, &retained.order, &retained.rects, &retained.info)
    }

    fn hover_in_order(
        mouse: Option<Point>,
        order: &[NodeId],
        rects: &FastMap<NodeId, Rect>,
        info: &FastMap<NodeId, (Kind, InternId)>,
    ) -> Option<NodeId> {
        let m = mouse?;
        order.iter().rev().copied().find(|id| {
            info.get(id).is_some_and(|(kind, _)| *kind == Kind::Button)
                && rects.get(id).is_some_and(|rect| rect.contains(m))
        })
    }

    // -- queries (hit-testing, automation, tests, screenshots)
    /// All retained nodes containing `p`, topmost (latest paint order) first.
    pub fn hit_test(&self, p: Point) -> Vec<NodeId> {
        if self.hit_index_valid {
            return self.hit_index.query(p, &self.retained.rects);
        }
        self.retained
            .order
            .iter()
            .rev()
            .copied()
            .filter(|id| self.retained.rects.get(id).is_some_and(|r| r.contains(p)))
            .collect()
    }
    pub fn find_rect(&self, text: &str) -> Option<Rect> {
        for &id in self.retained.order.iter().rev() {
            if let Some(&(_, t)) = self.retained.info.get(&id) {
                if self.interner.resolve(t) == text {
                    return self.retained.rects.get(&id).copied();
                }
            }
        }
        None
    }
    pub fn rect_of(&self, id: NodeId) -> Option<Rect> {
        self.retained.rects.get(&id).copied()
    }
    pub fn scene(&self) -> &[DisplayItem] {
        &self.scene
    }
    pub fn scene_texts(&self) -> Vec<String> {
        self.scene
            .iter()
            .filter_map(|i| match i {
                DisplayItem::Text(t) => Some(self.interner.resolve(t.text).to_owned()),
                _ => None,
            })
            .collect()
    }
    pub fn interner(&self) -> &Interner {
        &self.interner
    }
    pub fn text_cache(&self) -> &TextCache {
        &self.text_cache
    }
    pub fn layout_cache(&self) -> &LayoutCache {
        &self.layout_cache
    }
    /// Accessibility descriptions collected from custom widgets this frame,
    /// keyed by node id (see `CustomWidget::accessibility`).
    pub fn accessibility(&self) -> &FastMap<NodeId, AccessInfo> {
        &self.access_info
    }
    /// Live accessibility tree data for this frame: built-in widgets get
    /// roles/labels from their kind+text; custom widgets override via
    /// `CustomWidget::accessibility`. Platform adapters (e.g.
    /// `to_accesskit_node`, feature `accesskit`) consume this list.
    pub fn accessibility_tree(&self) -> Vec<AccessNode> {
        fn walk(
            app: &App<impl Program>,
            idx: usize,
            parent: Option<NodeId>,
            out: &mut Vec<AccessNode>,
        ) {
            let node = app.arena.get(idx);
            let id = node.id;
            let here_parent = parent;
            if let Some(&rect) = app.retained.rects.get(&id) {
                let custom = app.access_info.get(&id);
                let mapped = match custom {
                    Some(info) => Some((info.role, info.label.clone())),
                    None => match node.kind {
                        Kind::Button | Kind::Checkbox => Some((
                            AccessRole::Button,
                            app.interner.resolve(node.text).to_owned(),
                        )),
                        Kind::Slider => Some((
                            AccessRole::Slider,
                            app.interner.resolve(node.text).to_owned(),
                        )),
                        Kind::Progress => Some((
                            AccessRole::ProgressBar,
                            format!("{:.0}%", (node.value.clamp(0.0, 1.0) * 100.0)),
                        )),
                        Kind::TextInput => Some((
                            AccessRole::TextInput,
                            app.interner.resolve(node.text).to_owned(),
                        )),
                        Kind::Label => {
                            Some((AccessRole::Text, app.interner.resolve(node.text).to_owned()))
                        }
                        _ => None,
                    },
                };
                if let Some((role, label)) = mapped {
                    out.push(AccessNode {
                        id,
                        parent: here_parent,
                        role,
                        label,
                        rect,
                        focused: app.focus == Some(id),
                        disabled: node.disabled,
                        focusable: node.keyboard_button
                            || node.kind == Kind::TextInput
                            || (node.kind == Kind::Container && app.focusables.contains(&id))
                            || app
                                .customs
                                .get(&id)
                                .is_some_and(|widget| widget.focusable()),
                    });
                    // Children of an included node parent to it.
                    for c in children(&app.arena, idx) {
                        walk(app, c, Some(id), out);
                    }
                    return;
                }
            }
            for c in children(&app.arena, idx) {
                walk(app, c, here_parent, out);
            }
        }
        let mut out = Vec::new();
        if self.arena.alive() > 0 {
            walk(self, self.last_root, None, &mut out);
        }
        out
    }
    /// Wire-ready snapshot of the whole arena tree for the patch protocol: every node with parent link, kind, resolved
    /// text, laid-out rect and style, in DFS order. Empty before the
    /// first frame.
    pub fn arena_snapshot(&self) -> Vec<NodeSnapshot> {
        fn walk(
            app: &App<impl Program>,
            idx: usize,
            parent: Option<NodeId>,
            sibling_index: usize,
            out: &mut Vec<NodeSnapshot>,
        ) {
            let node = app.arena.get(idx);
            out.push(NodeSnapshot {
                id: node.id,
                parent,
                sibling_index,
                kind: node.kind,
                text: app.interner.resolve(node.text).to_owned(),
                rect: app
                    .retained
                    .rects
                    .get(&node.id)
                    .copied()
                    .unwrap_or_else(|| Rect::new(0.0, 0.0, 0.0, 0.0)),
                style: node.style.clone(),
                value: node.value,
                checked: node.checked,
            });
            for (index, child) in children(&app.arena, idx).into_iter().enumerate() {
                walk(app, child, Some(node.id), index, out);
            }
        }
        let mut out = Vec::new();
        if self.arena.alive() > 0 {
            walk(self, self.last_root, None, 0, &mut out);
        }
        out
    }
    pub fn retained(&self) -> &Retained {
        &self.retained
    }
    pub fn write_ppm(&self, path: &str) -> std::io::Result<()> {
        self.renderer.write_ppm(path)
    }
    /// Dispatch a message outside a frame (Elm loop entry point).
    pub fn dispatch(&mut self, msg: P::Msg) {
        P::update(&mut self.model, msg);
    }
    /// Indented inspector dump of the last frame's tree (kind, rect, text) —
    /// Floem-inspector-style debugging for tests and tooling.
    pub fn debug_tree(&self) -> String {
        if self.arena.alive() == 0 {
            return "(no frame yet)".to_owned();
        }
        fn walk(app: &App<impl Program>, idx: usize, depth: usize, out: &mut String) {
            let node = app.arena.get(idx);
            let rect = app.retained.rects.get(&node.id);
            let text = app.interner.resolve(node.text);
            let short: String = text.chars().take(28).collect();
            out.push_str(&format!(
                "{}{:?} {:?} {:?}\n",
                "  ".repeat(depth),
                node.kind,
                rect,
                if short.is_empty() { "" } else { &short }
            ));
            for c in children(&app.arena, idx) {
                walk(app, c, depth + 1, out);
            }
        }
        let mut s = String::new();
        walk(self, self.last_root, 0, &mut s);
        s
    }
}

/// Headless test harness (Masonry `TestHarness` pattern): drive a `Program`
/// with simulated input and assert on model, scene texts, accessibility
/// tree and pixels — no window involved.
pub struct TestHarness<P: Program> {
    pub app: App<P>,
}
impl<P: Program> TestHarness<P> {
    pub fn new(model: P::Model, viewport: Size) -> Self {
        let mut h = Self {
            app: App::new(model, viewport),
        };
        h.frame(&FrameInput::default());
        h
    }
    pub fn frame(&mut self, input: &FrameInput) -> FrameStats {
        self.app.frame(input)
    }
    pub fn click_text(&mut self, text: &str) -> bool {
        let Some(r) = self.app.find_rect(text) else {
            return false;
        };
        self.app.frame(&FrameInput {
            mouse: Some(Point::new(r.x + r.w / 2.0, r.y + r.h / 2.0)),
            click_edge: true,
            mouse_down: true,
            ..Default::default()
        });
        self.app.frame(&FrameInput::default());
        true
    }
    pub fn click_at(&mut self, p: Point) {
        self.app.frame(&FrameInput {
            mouse: Some(p),
            click_edge: true,
            mouse_down: true,
            ..Default::default()
        });
    }
    /// Press at `from`, move to `to` while held, then release — the
    /// gesture slider-style drags consume (kittest-style). Frame
    /// sequence mirrors the real runners: press carries the click
    /// edge, move frames carry `mouse_down` only.
    pub fn drag(&mut self, from: Point, to: Point) {
        self.app.frame(&FrameInput {
            mouse: Some(from),
            click_edge: true,
            mouse_down: true,
            ..Default::default()
        });
        self.app.frame(&FrameInput {
            mouse: Some(to),
            mouse_down: true,
            ..Default::default()
        });
        self.app.frame(&FrameInput {
            mouse: Some(to),
            ..Default::default()
        });
    }
    /// Move the pointer without pressing (hover state).
    pub fn hover(&mut self, p: Point) {
        self.app.frame(&FrameInput {
            mouse: Some(p),
            ..Default::default()
        });
    }
    pub fn type_text(&mut self, s: &str) {
        self.app.frame(&FrameInput {
            text: s.to_owned(),
            ..Default::default()
        });
    }
    pub fn press(&mut self, key: KeyAction) {
        self.app.frame(&FrameInput {
            key: Some(key),
            ..Default::default()
        });
    }
    pub fn texts(&self) -> Vec<String> {
        self.app.scene_texts()
    }
    /// kittest-style access to the live accessibility tree: find a node by
    /// role+label, click it by id, and snapshot the tree as text for
    /// assertions. (The external `kittest` crate targets wgpu/winit apps;
    /// this harness is the same ergonomics over IRUI's own tree.)
    pub fn access_nodes(&self) -> Vec<AccessNode> {
        self.app.accessibility_tree()
    }
    pub fn find_access(&self, role: AccessRole, label: &str) -> Option<AccessNode> {
        self.access_nodes()
            .into_iter()
            .find(|n| n.role == role && n.label == label)
    }
    /// Every access node with `role` (count assertions, role queries
    /// without a known label).
    pub fn find_all_access(&self, role: AccessRole) -> Vec<AccessNode> {
        self.access_nodes()
            .into_iter()
            .filter(|n| n.role == role)
            .collect()
    }
    /// The access node currently holding focus, if any.
    pub fn focused_access(&self) -> Option<AccessNode> {
        self.access_nodes().into_iter().find(|n| n.focused)
    }
    /// Layout debug tree (same rendering as `App::debug_tree`), for
    /// snapshot assertions over structure + rects.
    pub fn layout_snapshot(&self) -> String {
        self.app.debug_tree()
    }
    pub fn click_access(&mut self, id: NodeId) -> bool {
        let node = self.access_nodes().into_iter().find(|node| node.id == id);
        match node {
            Some(node) if node.disabled => return false,
            // Built-in buttons have a direct action; other widgets still use
            // the harness's original pointer path (e.g. sliders need a position).
            Some(node)
                if node.role == AccessRole::Button && !self.app.customs.contains_key(&id) =>
            {
                self.app.frame(&FrameInput {
                    access_click: Some(id),
                    ..FrameInput::default()
                });
            }
            node => {
                let Some(r) = node.map(|n| n.rect).or_else(|| self.app.rect_of(id)) else {
                    return false;
                };
                self.click_at(Point::new(r.x + r.w / 2.0, r.y + r.h / 2.0));
            }
        }
        self.app.frame(&FrameInput::default());
        true
    }
    pub fn click_role(&mut self, role: AccessRole, label: &str) -> bool {
        match self.find_access(role, label) {
            Some(n) => self.click_access(n.id),
            None => false,
        }
    }
    /// Deterministic indented rendering of the accessibility tree
    /// (parent-link depth), suitable for snapshot assertions.
    pub fn a11y_snapshot(&self) -> String {
        let nodes = self.access_nodes();
        let mut s = String::new();
        for n in &nodes {
            let mut depth = 0usize;
            let mut cur = n.parent;
            while let Some(pid) = cur {
                depth += 1;
                cur = nodes.iter().find(|m| m.id == pid).and_then(|m| m.parent);
            }
            s.push_str(&"  ".repeat(depth));
            s.push_str(&format!("{:?} {:?}", n.role, n.label));
            if n.focused {
                s.push_str(" [focused]");
            }
            if n.disabled {
                s.push_str(" [disabled]");
            }
            s.push('\n');
        }
        s
    }
}

fn collect_info(
    arena: &Arena<Node>,
    idx: usize,
    hashes: &mut FastMap<NodeId, u64>,
    info: &mut FastMap<NodeId, (Kind, InternId)>,
) {
    let n = arena.get(idx);
    hashes.insert(n.id, n.own_hash); // diffing uses own-field hashes
    info.insert(n.id, (n.kind, n.text));
    let mut cur = n.first_child;
    while let Some(c) = cur {
        cur = arena.get(c).next_sibling;
        collect_info(arena, c, hashes, info);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[cfg(not(feature = "persistent-arena"))]
    #[test]
    fn incremental_scene_rebuilds_after_the_damage_viewport_shrinks() {
        if !irui_layout::USES_BUILT_IN_LAYOUT {
            return;
        }
        struct Swatches;
        impl Program for Swatches {
            type Model = [Color; 2];
            type Msg = ();

            fn update(_: &mut Self::Model, _: ()) {}

            fn view(colors: &mut Self::Model, ui: &mut Ui<'_, ()>) {
                let swatch = Style::default().width(20.0).height(16.0);
                ui.column(swatch.clone().bg(colors[0]), |_| {});
                ui.spacer(Style::default().height(120.0));
                ui.column(swatch.bg(colors[1]), |_| {});
            }
        }

        let overflow = Color::from_hex(0x293af1);
        let has_overflow = |app: &App<Swatches>| {
            app.scene()
                .iter()
                .any(|item| matches!(item, DisplayItem::Rect { color, .. } if *color == overflow))
        };
        let input = FrameInput::default();
        let mut app = App::<Swatches>::new([Color::WHITE, Color::WHITE], Size::new(100.0, 80.0));
        app.frame(&input);
        app.model[1] = overflow;
        app.frame(&input);
        assert!(has_overflow(&app));
        assert!(!app.scene_ranges.is_empty());

        app.model[0] = Color::BLACK;
        app.frame(&input);
        assert!(!has_overflow(&app));
    }

    #[test]
    fn app_wake_deadline_can_be_cancelled() {
        struct Empty;
        impl Program for Empty {
            type Model = ();
            type Msg = ();

            fn update(_: &mut (), _: ()) {}
            fn view(_: &mut (), _: &mut Ui<'_, ()>) {}
        }

        let mut app = App::<Empty>::new((), Size::new(4.0, 4.0));
        let input = FrameInput::default();
        assert_eq!(app.wake_deadline(), None);

        app.wake_in(Duration::from_secs(3600));
        let deadline = app.wake_deadline().unwrap();
        app.frame(&input);
        assert_eq!(app.wake_deadline(), Some(deadline));

        app.cancel_wake();
        assert_eq!(app.wake_deadline(), None);

        app.wake_in(Duration::ZERO);
        assert!(app.wake_deadline().is_some());
        app.frame(&input);
        assert_eq!(app.wake_deadline(), None);
    }

    #[cfg(feature = "grapheme")]
    #[test]
    fn single_line_backspace_pops_whole_grapheme_cluster() {
        struct Field;
        impl Program for Field {
            type Model = String;
            type Msg = ();
            fn update(_: &mut String, _: ()) {}
            fn view(model: &mut String, ui: &mut Ui<'_, ()>) {
                ui.text_input(model, "placeholder", Style::default());
            }
        }
        let backspace = FrameInput {
            backspace: true,
            ..FrameInput::default()
        };
        let mut app = TestHarness::<Field>::new("e\u{301}x".into(), Size::new(200.0, 40.0));
        app.frame(&backspace);
        assert_eq!(app.app.model, "e\u{301}", "first backspace removes x");
        app.frame(&backspace);
        assert_eq!(
            app.app.model, "",
            "second removes the whole é cluster, not one char"
        );
        app.frame(&backspace);
        assert_eq!(app.app.model, "", "backspace on empty is a no-op");
    }
}
