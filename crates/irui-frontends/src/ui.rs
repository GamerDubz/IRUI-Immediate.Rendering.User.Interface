//! Immediate-mode `Ui` (egui) on top of a retained arena tree (GPUI), Elm
//! `Program` loop (Iced), reactive-signal dependency tracking (Slint), and the
//! frame pipeline: view -> hash -> cached layout -> diff -> damage -> pooled
//! scene -> batched GPU calls + CPU rasterizer.

use crate::effect::{Runtime, Subscription, Task};
use irui_core::anim::Spring;
use irui_core::core::*;
use irui_core::executor::{Executor, TaskId};
use irui_core::render::*;
use irui_core::text_edit::{
    EditCommand, EditState, FieldGeom, KeyMods, Motion, Segmenter, TextBuffer,
};
use irui_core::tree::*;
use std::any::Any;
use std::collections::{HashSet, VecDeque};
use std::path::PathBuf;
use std::rc::Rc;
use std::time::{Duration, Instant};

mod text_view;
pub use text_view::TextView;

/// Node ID of the root container every view builds into.
pub const ROOT_ID: NodeId = 0xffff_ffff_ffff_fffe;

mod widgets;
use irui_core::theme::Theme;

macro_rules! fns {
    ($($item:item)*) => { $($item)* };
}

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
    fns! {
        /// Creates a controller for rows of a fixed height in pixels.
        ///
        /// Panics if the row height is not finite and positive.
        pub fn new(row_height: f32) -> Self {
            assert!(row_height.is_finite() && row_height > 0.0);
            Self { row_height, offset: 0.0, pending_delta: 0.0, pending_row: None, focused_row: None }
        }
        /// Requests that the next view reveal a row by index.
        pub fn scroll_to_row(&mut self, index: usize) { self.pending_row = Some(index); }
        /// Scrolls by a pixel delta on the next view. Positive moves down.
        pub fn scroll_by(&mut self, px: f32) {
            if px.is_finite() { self.pending_delta += f64::from(px) / f64::from(self.row_height); }
        }
        /// Index of the first row on the last view, or zero when empty.
        pub fn first_visible_row(&self) -> usize { self.offset as usize }
        fn reveal(&mut self, index: usize, page: usize) {
            let first = self.first_visible_row();
            if index < first { self.offset = index as f64; }
            else if index - first >= page { self.offset = (index + 1 - page) as f64; }
        }
    }
}

fn visible_rows(total: usize, start: f64, end: f64) -> std::ops::Range<usize> {
    (start.floor() as usize)..((end.ceil() as usize).min(total))
}

/// Everything the platform reports for one frame: pointer, keys, text and assistive-technology actions. `Default` is an idle frame.
#[derive(Debug, Clone, Default)]
pub struct FrameInput {
    /// Pointer position, or `None` when the pointer is outside the window.
    pub mouse: Option<Point>,
    /// Pointer pressed this frame (edge, not held). Hit-testing uses last
    /// frame's laid-out rects, available before the view runs.
    pub click_edge: bool,
    /// Pointer currently held down (slider drags, etc.).
    pub mouse_down: bool,
    /// Vertical wheel movement in physical pixels; positive scrolls down.
    pub scroll_y: f32,
    /// Text typed this frame, inserted at the cursor of the focused field.
    pub text: String,
    /// Backspace was pressed this frame.
    pub backspace: bool,
    /// Clipboard paste payload for this frame (platform-filled, e.g. Ctrl+V).
    pub paste: Option<String>,
    /// IME pre-edit composition string (display only until commit).
    pub ime_composition: Option<String>,
    /// The IME's caret inside `ime_composition`, as a byte offset.
    pub ime_cursor: Option<usize>,
    /// IME committed string to insert at the cursor.
    pub ime_commit: Option<String>,
    /// Discrete key for this frame.
    pub key: Option<KeyAction>,
    /// Shift and word modifiers held with `key`, `backspace` or a click.
    pub mods: KeyMods,
    /// Select all, copy, cut, undo or redo shortcut.
    pub command: Option<EditCommand>,
    /// An assistive-technology Click action directed to a node by identity.
    pub access_click: Option<NodeId>,
    /// Set a widget's value from outside the pointer and keyboard path: a
    /// native control a host projects the widget onto, or an assistive
    /// technology's "set value" action. `text_input` takes `Text` and
    /// `slider` takes `Number` in `0.0..=1.0`; other targets ignore it.
    pub access_value: Option<(NodeId, AccessValue)>,
}

/// Text colour (`0xRRGGBB`) of an empty text field's placeholder. Native
/// hosts use it to tell a placeholder from typed text in a snapshot.
pub const PLACEHOLDER_FG: u32 = 0x8a8a95;

/// A value for [`FrameInput::access_value`].
#[derive(Debug, Clone, PartialEq)]
pub enum AccessValue {
    /// New contents of a text field.
    Text(String),
    /// New position of a slider, `0.0..=1.0`.
    Number(f64),
}

impl FrameInput {
    /// Whether this frame carries any input beyond pointer position.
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
            || self.command.is_some()
            || self.access_click.is_some()
            || self.access_value.is_some()
    }
    /// One-shot input (clicks, keys, text, scroll, accessibility actions),
    /// as opposed to state that persists across frames (pointer position,
    /// held button, IME preedit).
    fn has_edge_events(&self) -> bool {
        self.click_edge
            || self.scroll_y != 0.0
            || !self.text.is_empty()
            || self.backspace
            || self.paste.is_some()
            || self.ime_commit.is_some()
            || self.key.is_some()
            || self.command.is_some()
            || self.access_click.is_some()
            || self.access_value.is_some()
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
///
/// `update` returns a [`Task`] for side effects (file or network I/O,
/// timers, background work); their results come back to `update` as more
/// messages. Return [`Task::none()`] when there is nothing to do. Each
/// frame, messages from finished effects, timers and subscriptions go through
/// `update` first, before the view; after each batch of updates,
/// [`subscription`](Self::subscription) is asked again.
pub trait Program {
    /// Application state.
    type Model;
    /// Messages emitted by `*_msg` widgets and handled in [`update`](Program::update).
    type Msg: Clone;
    /// Applies one message to the model and returns the side effects to run.
    fn update(model: &mut Self::Model, msg: Self::Msg) -> Task<Self::Msg>;
    /// Builds the UI for the current model.
    fn view(model: &mut Self::Model, ui: &mut Ui<'_, Self::Msg>);
    /// Long-lived message sources, such as a clock tick, that should run
    /// while the model is in its current state. Called after every `update`;
    /// see [`Subscription`].
    fn subscription(_model: &Self::Model) -> Subscription<Self::Msg> {
        Subscription::none()
    }
    /// Observe the completed frame, including skipped frames. Model changes
    /// made here can be shown on the next frame with `App::wake_in`.
    fn after_frame(_app: &mut App<Self>, _input: &FrameInput)
    where
        Self: Sized,
    {
    }
}

/// A signal bound to a retained node: the fine-grained reactivity path.
/// Unlike `signal.get()` reads in the view, bindings mutate the node in
/// place after the view (before hashing), so a signal change alone —
/// with an otherwise identical view — still produces correct damage.
#[derive(Clone)]
pub enum BoundValue {
    /// Text of a label.
    Text(Signal<String>),
    /// Value of a slider.
    Number(Signal<f64>),
    /// State of a checkbox.
    Bool(Signal<bool>),
    /// Derived text recomputed each frame from captured state (Teksilo
    /// `Signal::map`-style): applied pre-hash like other bindings.
    DerivedText(Rc<dyn Fn() -> String>),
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

/// Cached subtrees kept between frames for [`Ui::memo`] and [`Ui::reactive`].
#[derive(Default)]
pub struct MemoCache {
    entries: FastMap<NodeId, RegionEntry>,
    frame: u64,
    hits: u64,
    misses: u64,
}

impl MemoCache {
    /// Number of cached regions.
    pub fn len(&self) -> usize {
        self.entries.len()
    }
    /// Whether no region is cached.
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }
    /// Drops every cached region, so each one rebuilds on its next frame.
    pub fn clear(&mut self) {
        self.entries.clear();
    }
    fn begin_frame(&mut self) {
        self.frame += 1;
    }
    fn end_frame(&mut self) {
        let frame = self.frame;
        self.entries.retain(|_, e| e.last_frame == frame);
    }
}

struct RegionEntry {
    inputs: u64,
    deps: Vec<(u64, u64)>,
    viewport: Option<Size>,
    focus: Option<NodeId>,
    focusables: Vec<NodeId>,
    bindings: Vec<(NodeId, BoundValue)>,
    motions: Vec<(u64, Spring)>,
    access: Vec<(NodeId, AccessInfo)>,
    cacheable: bool,
    last_frame: u64,
    nested: Vec<NodeId>,
    nodes: Vec<Node>,
}

/// The view builder passed to [`Program::view`]: call widget methods in order to build this frame's tree.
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
    motions: &'a mut Vec<(u64, Spring)>,
    focus: &'a mut Option<NodeId>,
    focus_target: Option<NodeId>,
    focusables: &'a mut Vec<NodeId>,
    focused_button: Option<usize>,
    memo: &'a mut MemoCache,
    loc_counts: FastMap<(NodeId, u64, u8), u32>,
    fmt_buf: String,
    stack: Vec<UiFrame>,
    region_stack: Vec<Vec<NodeId>>,
    next_key: Option<u64>,
    next_motion: Option<(u64, Spring)>,
    context: &'a Option<Box<dyn Any + Send>>,
    /// Messages queued by widgets this frame, drained into [`Program::update`] after the view.
    pub pending: Vec<M>,
    /// Node ids whose paint must be damaged this frame even if their
    /// structural hash is unchanged (custom-widget internal state changes).
    pub force_damage: Vec<NodeId>,
    ext: widgets::WidgetState,
    edit_states: FastMap<NodeId, EditState>,
    clipboard_out: Option<String>,
    ime_area: Option<Rect>,
    text_cache: Option<&'a TextCache>,
}

#[inline(always)]
fn location_hash(loc: &'static std::panic::Location<'static>) -> u64 {
    mix_u64(
        loc.file().as_ptr() as usize as u64,
        ((loc.line() as u64) << 32) | loc.column() as u64,
    )
}

/// A buffer a text widget edits, plus how it behaves.
trait EditTarget: TextBuffer {
    /// Enter inserts a newline, Up/Down move between lines.
    const MULTILINE: bool;
    /// The buffer's own caret, for types that carry one.
    fn caret(&self) -> Option<usize> {
        None
    }
    fn set_caret(&mut self, _at: usize) {}
}

impl EditTarget for String {
    const MULTILINE: bool = false;
}

/// `text_area`'s view of a `String`: same buffer, multi-line behaviour.
struct Area<'s>(&'s mut String);
impl TextBuffer for Area<'_> {
    fn text(&self) -> std::borrow::Cow<'_, str> {
        std::borrow::Cow::Borrowed(self.0)
    }
    fn replace(&mut self, range: std::ops::Range<usize>, with: &str) {
        self.0.replace_range(range, with);
    }
}
impl EditTarget for Area<'_> {
    const MULTILINE: bool = true;
}

impl EditTarget for TextEditor {
    const MULTILINE: bool = true;
    fn caret(&self) -> Option<usize> {
        Some(self.cursor)
    }
    fn set_caret(&mut self, at: usize) {
        self.cursor = at;
    }
}

#[cfg(feature = "rope")]
impl EditTarget for irui_layout::rope_editor::RopeEditor {
    const MULTILINE: bool = true;
    fn caret(&self) -> Option<usize> {
        Some(self.cursor)
    }
    fn set_caret(&mut self, at: usize) {
        self.cursor = at;
    }
}

/// Caret stops: grapheme clusters with the `grapheme` feature, else chars.
struct Seg;
impl Segmenter for Seg {
    fn prev(&self, text: &str, at: usize) -> usize {
        #[cfg(feature = "grapheme")]
        return irui_layout::grapheme::prev_grapheme_boundary(text, at);
        #[cfg(not(feature = "grapheme"))]
        irui_core::text_edit::CharSegmenter.prev(text, at)
    }
    fn next(&self, text: &str, at: usize) -> usize {
        #[cfg(feature = "grapheme")]
        return irui_layout::grapheme::next_grapheme_boundary(text, at);
        #[cfg(not(feature = "grapheme"))]
        irui_core::text_edit::CharSegmenter.next(text, at)
    }
}

/// Measures field text exactly like the scene builder does.
fn field_measure(cache: Option<&TextCache>, fs: f32) -> impl Fn(&str) -> Size + '_ {
    let sys = cache.and_then(|c| c.system());
    move |s: &str| sys.map_or_else(|| measure_text_size(s, fs), |t| t.measure(s, fs))
}

/// Keep what a field can hold: single-line fields turn line breaks into
/// spaces; every field drops other control characters except tabs.
fn sanitize(s: &str, multiline: bool) -> std::borrow::Cow<'_, str> {
    let keep = |c: char| c == '\t' || (c == '\n' && multiline) || !c.is_control();
    if s.chars().all(keep) {
        return std::borrow::Cow::Borrowed(s);
    }
    let s = s.replace("\r\n", "\n");
    std::borrow::Cow::Owned(
        s.chars()
            .filter_map(|c| match c {
                '\n' | '\r' if !multiline => Some(' '),
                '\r' => Some('\n'),
                c if keep(c) => Some(c),
                _ => None,
            })
            .collect(),
    )
}

impl<'a, M> Ui<'a, M> {
    /// Builds one view. Pass the last view's focusable IDs in `focusables`
    /// alongside its rectangles. The constructor resolves focus from them and
    /// clears the list for this view to repopulate.
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        arena: &'a mut Arena<Node>,
        interner: &'a mut Interner,
        prev_rects: &'a FastMap<NodeId, Rect>,
        input: &'a FrameInput,
        customs: &'a mut WidgetRegistry,
        access: &'a mut FastMap<NodeId, AccessInfo>,
        capture: &'a mut Option<NodeId>,
        bindings: &'a mut Vec<(NodeId, BoundValue)>,
        motions: &'a mut Vec<(u64, Spring)>,
        context: &'a Option<Box<dyn Any + Send>>,
        focus: &'a mut Option<NodeId>,
        focusables: &'a mut Vec<NodeId>,
        memo: &'a mut MemoCache,
        root: usize,
    ) -> Self {
        let clicked = input.mouse.filter(|_| input.click_edge).and_then(|pt| {
            focusables
                .iter()
                .rev()
                .copied()
                .find(|id| prev_rects.get(id).is_some_and(|r| r.contains(pt)))
        });
        let focus_target = if let Some(id) = clicked {
            Some(id)
        } else if matches!(input.key, Some(KeyAction::Tab | KeyAction::BackTab))
            && !focusables.is_empty()
        {
            let n = focusables.len();
            let cur = focus.and_then(|id| focusables.iter().position(|&e| e == id));
            let next = match (input.key, cur) {
                (Some(KeyAction::Tab), Some(i)) => (i + 1) % n,
                (Some(KeyAction::Tab), None) => 0,
                (Some(KeyAction::BackTab), Some(i)) => (i + n - 1) % n,
                _ => n - 1,
            };
            Some(focusables[next])
        } else {
            *focus
        };
        focusables.clear();
        let root_id = arena.get(root).id;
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
            focus,
            focus_target,
            focusables,
            focused_button: None,
            memo,
            loc_counts: FastMap::default(),
            fmt_buf: String::new(),
            stack: vec![UiFrame::new(root, root_id)],
            region_stack: Vec::new(),
            next_key: None,
            next_motion: None,
            context,
            pending: Vec::new(),
            force_damage: Vec::new(),
            ext: Default::default(),
            edit_states: FastMap::default(),
            clipboard_out: None,
            ime_area: None,
            text_cache: None,
        }
    }

    fns! {
        #[inline(always)] fn push_frame(&mut self, idx: usize) { let id = self.arena.get(idx).id; self.stack.push(UiFrame::new(idx, id)); }
        /// Give the *next* widget created an explicit identity key: its node id
        /// is derived from the key instead of sibling position, so it stays
        /// stable when siblings are inserted/removed around it (dynamic lists).
        pub fn key(&mut self, key: u64) { self.next_key = Some(key); }
        /// Animate the *next* widget's rect toward its layout target with a
        /// spring (blit-style motion): layout still solves the target rect each
        /// frame; the springs (fixed 1/60 step per frame) interpolate the
        /// rendered rect from last frame's. The app schedules frames while a
        /// spring is moving. A new or reintroduced key snaps to its target.
        pub fn motion(&mut self, key: u64, spring: Spring) { self.next_motion = Some((key, spring)); }
        /// Current viewport when the view is driven by an `App`.
        pub fn viewport(&self) -> Option<Size> { self.viewport }
        /// Typed ambient context set via `App::set_context` (blit-style `C`
        /// context, without the generic threading): theme/services lookup.
        pub fn context<T: Any>(&self) -> Option<&T> { self.context.as_deref().and_then(|b| b.downcast_ref()) }
        fn prev_rect(&self, id: NodeId) -> Option<Rect> { self.prev_rects.get(&id).copied() }
        fn clicked_rect(&self, r: Rect) -> bool { self.input.click_edge && self.input.mouse.is_some_and(|m| r.contains(m) && !self.occluded(m)) }
        fn activated(&self, id: NodeId) -> bool {
            !self.blocked_by_modal() && (self.input.access_click == Some(id) || (self.input.click_edge && self.prev_rect(id).is_some_and(|r| self.clicked_rect(r))))
        }
        /// Set the root container's style (call first in view).
        pub fn root_style(&mut self, style: Style) { let r = self.stack[0].arena_idx; self.arena.get_mut(r).style = style; }
        /// A container laid out by `style`; `f` adds its children.
        #[track_caller] #[inline] pub fn container(&mut self, style: Style, f: impl FnOnce(&mut Self)) {
            let idx = self.push_node(Kind::Container, "", style, 0.0, false);
            self.push_frame(idx); f(self); self.stack.pop();
        }
        /// A container laying out its children top to bottom.
        #[track_caller] pub fn column(&mut self, s: Style, f: impl FnOnce(&mut Self)) { self.container(s.direction(Direction::Column), f) }
        /// A container laying out its children left to right.
        #[track_caller] pub fn row(&mut self, s: Style, f: impl FnOnce(&mut Self)) { self.container(s.direction(Direction::Row), f) }
        /// A container laying out its children in `cols` equal columns, row by row.
        #[track_caller] pub fn grid(&mut self, cols: usize, s: Style, f: impl FnOnce(&mut Self)) { self.container(s.grid_cols(cols), f) }
        /// A plain container whose identity comes from `name` rather than its position, so its children keep their state when siblings change.
        #[track_caller] pub fn scope(&mut self, name: &str, f: impl FnOnce(&mut Self)) {
            self.next_key = Some(fnv1a(0x2545_f491_4f6c_dd1d, name.as_bytes()) ^ 0x5c09_e700);
            self.container(Style::default(), f);
        }
        /// A text label.
        #[track_caller] pub fn label(&mut self, text: &str) { self.push_node(Kind::Label, text, Style::default(), 0.0, false); }
        /// A text label with a style.
        #[track_caller] pub fn label_styled(&mut self, text: &str, style: Style) { self.push_node(Kind::Label, text, style, 0.0, false); }
        /// A label from `format_args!`, formatted without allocating a new `String`.
        #[track_caller] #[inline] pub fn label_fmt(&mut self, args: std::fmt::Arguments<'_>) { self.label_fmt_styled(args, Style::default()); }
        /// A styled label from `format_args!`.
        #[track_caller] #[inline] pub fn label_fmt_styled(&mut self, args: std::fmt::Arguments<'_>, style: Style) {
            self.fmt_buf.clear();
            std::fmt::write(&mut self.fmt_buf, args).expect("formatting a label into a String failed");
            let id = self.interner.get_or_intern(&self.fmt_buf);
            self.push_node_interned(Kind::Label, id, style, 0.0, false);
        }
        /// An empty box, for fixed gaps or flexible space (`grow`).
        #[track_caller] pub fn spacer(&mut self, style: Style) { self.push_node(Kind::Container, "", style, 0.0, false); }
        /// An image loaded from `path`, sized by `style`.
        #[track_caller] pub fn image(&mut self, path: &str, style: Style) { self.push_node(Kind::Image, path, style, 0.0, false); }
        /// A button. Returns `true` on the frame it is clicked.
        ///
        /// For styling, disabling, keyboard focus or a message, use the
        /// builder: `ui.add(Button::new("Save").style(s).enabled(ok).on_press(Msg::Save))`.
        #[track_caller] pub fn button(&mut self, text: &str) -> bool { self.button_impl(text, true, false, Style::default()) }
        /// A styled button. Returns `true` on the frame it is clicked.
        #[deprecated(since = "0.2.0", note = "use `ui.add(Button::new(text).style(s)).clicked()`")]
        #[track_caller] #[inline] pub fn button_styled(&mut self, text: &str, s: Style) -> bool { self.button_impl(text, true, false, s) }
        /// A button that can be disabled and takes keyboard focus. Returns `true` when activated while enabled.
        #[deprecated(since = "0.2.0", note = "use `ui.add(Button::new(text).enabled(en).focusable(true)).clicked()`")]
        #[track_caller] pub fn button_enabled(&mut self, text: &str, en: bool) -> bool { self.button_impl(text, en, true, Style::default()) }
        /// A styled button that can be disabled and takes keyboard focus.
        #[deprecated(since = "0.2.0", note = "use `ui.add(Button::new(text).enabled(en).focusable(true).style(s)).clicked()`")]
        #[track_caller] pub fn button_enabled_styled(&mut self, text: &str, en: bool, s: Style) -> bool { self.button_impl(text, en, true, s) }
        /// A button that queues `msg` when clicked. Also returns whether it was clicked.
        #[deprecated(since = "0.2.0", note = "use `ui.add(Button::new(text).on_press(msg))`")]
        #[track_caller] pub fn button_msg(&mut self, text: &str, msg: M) -> bool where M: Clone {
            let hit = self.button_impl(text, true, false, Style::default());
            if hit { self.pending.push(msg); }
            hit
        }
        /// A styled button that queues `msg` when clicked.
        #[deprecated(since = "0.2.0", note = "use `ui.add(Button::new(text).style(s).on_press(msg))`")]
        #[track_caller] pub fn button_msg_styled(&mut self, text: &str, s: Style, msg: M) -> bool where M: Clone {
            let hit = self.button_impl(text, true, false, s);
            if hit { self.pending.push(msg); }
            hit
        }
        /// A checkbox that flips `v` when clicked. Returns `true` on the frame it changes.
        ///
        /// The value comes first and the label second, as in egui (changed in 0.2).
        #[track_caller] pub fn checkbox(&mut self, v: &mut bool, text: &str) -> bool { self.checkbox_styled(v, text, Style::default()) }
        /// A styled checkbox that flips `v` when clicked.
        #[track_caller] pub fn checkbox_styled(&mut self, v: &mut bool, text: &str, s: Style) -> bool {
            let id = self.node_id_peek(Kind::Checkbox);
            let hit = (self.input.click_edge || self.input.access_click.is_some()) && self.activated(id);
            if hit { *v = !*v; }
            self.push_node(Kind::Checkbox, text, s, 0.0, *v);
            hit
        }
        /// A label bound to `sig`: when the signal changes, only this label repaints.
        #[track_caller] pub fn label_signal(&mut self, sig: &Signal<String>) { self.label_signal_styled(sig, Style::default()); }
        /// A styled label bound to `sig`.
        #[track_caller] pub fn label_signal_styled(&mut self, sig: &Signal<String>, s: Style) {
            let id = self.node_id_peek(Kind::Label);
            self.push_node(Kind::Label, &sig.peek(), s, 0.0, false);
            self.bindings.push((id, BoundValue::Text(sig.clone())));
        }
        /// Derived label: `compute` runs once per frame during binding
        /// application (pre-hash); the node is mutated in place like other
        /// bindings. Capture signals/state by reference or clone as needed.
        pub fn label_derived(&mut self, f: impl Fn() -> String + 'static) { self.label_derived_styled(f, Style::default()); }
        /// A styled [`label_derived`](Self::label_derived).
        pub fn label_derived_styled(&mut self, f: impl Fn() -> String + 'static, s: Style) {
            let id = self.node_id_peek(Kind::Label);
            self.push_node(Kind::Label, &f(), s, 0.0, false);
            self.bindings.push((id, BoundValue::DerivedText(Rc::new(f))));
        }
        /// A checkbox bound to `sig`. Returns `true` on the frame it is clicked.
        #[track_caller] pub fn checkbox_signal(&mut self, text: &str, sig: &Signal<bool>) -> bool {
            let id = self.node_id_peek(Kind::Checkbox);
            let hit = self.activated(id);
            if hit { sig.set(!sig.peek()); }
            self.push_node(Kind::Checkbox, text, Style::default(), 0.0, sig.peek());
            self.bindings.push((id, BoundValue::Bool(sig.clone())));
            hit
        }
        /// A slider bound to `sig`, with value 0..=1. Returns `true` when the user moves it.
        #[track_caller] pub fn slider_signal(&mut self, sig: &Signal<f64>, s: Style) -> bool {
            let (changed, v) = self.slider(sig.peek(), s);
            if changed { sig.set(v); }
            let last = self.arena.get(self.stack.last().unwrap().arena_idx).last_child.unwrap();
            self.bindings.push((self.arena.get(last).id, BoundValue::Number(sig.clone())));
            changed
        }
        /// Determinate progress bar: `fraction` is clamped to 0..1 and fed
        /// through the node value, so changes damage exactly the bar.
        pub fn progress(&mut self, frac: f64, s: Style) { self.push_node(Kind::Progress, "", s, frac.clamp(0.0, 1.0), false); }
        /// A multi-line text editor over `ed`, showing `ph` when empty. Returns `true` when the text or cursor changes.
        #[track_caller] pub fn text_editor(&mut self, ed: &mut TextEditor, ph: &str, s: Style) -> bool { self.edit_widget(ed, ph, s) }
        /// A multi-line editor over a rope buffer, for large documents.
        #[cfg(feature = "rope")] #[track_caller] pub fn text_rope_editor(&mut self, ed: &mut irui_layout::rope_editor::RopeEditor, ph: &str, s: Style) -> bool { self.edit_widget(ed, ph, s) }
        /// A multi-line text field over `buf`. Returns `true` when it changes.
        #[track_caller] pub fn text_area(&mut self, buf: &mut String, ph: &str, s: Style) -> bool { self.edit_field(&mut Area(buf), ph, s).0 }
    }

    /// The first focusable widget takes focus when there is no previous owner.
    fn focus_register(&mut self, id: NodeId) -> bool {
        if self.blocked_by_modal() {
            self.focusables.push(id);
            return false;
        }
        let focused = *self.focus_target.get_or_insert(id) == id;
        if focused {
            *self.focus = Some(id);
        }
        self.focusables.push(id);
        focused
    }

    /// Builds a cached subtree that reruns `f` only when it has to.
    ///
    /// `f` runs again when `inputs` differs from the last build, when a
    /// [`Signal`] that `f` read with [`Signal::get`] has changed since, when
    /// the viewport size changes, or when this frame's input could reach a
    /// widget inside it (a click, drag, wheel or accessibility action on
    /// one of its nodes, a key or text event while it holds focus, or focus
    /// moving into or out of it). Otherwise the previous nodes are reused
    /// and `f` is not called, along with everything `f` registered:
    /// focus order, signal bindings, motions and accessibility labels.
    ///
    /// `key` must be unique among the siblings of this region. State that
    /// `f` reads other than through signals, such as model fields or
    /// [`Ui::context`], belongs in `inputs`. Regions that hold custom
    /// widgets always rerun. Regions nest: an outer region that is reused
    /// skips its inner regions too.
    #[track_caller]
    pub fn memo(&mut self, key: u64, inputs: u64, f: impl FnOnce(&mut Self)) {
        self.next_key = Some(key ^ 0x4d45_4d4f);
        let id = self.node_id_peek(Kind::Container);
        if let Some(mut entry) = self.memo.entries.remove(&id) {
            if self.region_reusable(&entry, inputs) {
                entry.last_frame = self.memo.frame;
                self.next_key = None;
                self.memo.hits += 1;
                report_deps(&entry.deps);
                self.replay_region(&entry);
                self.memo.entries.insert(id, entry);
                return;
            }
        }
        self.memo.misses += 1;
        let (fs, bs, ms) = (
            self.focusables.len(),
            self.bindings.len(),
            self.motions.len(),
        );
        let (customs_before, mut deps) = (self.customs.len(), Vec::new());
        let idx = self.push_node(Kind::Container, "", Style::default(), 0.0, false);
        debug_assert_eq!(self.arena.get(idx).id, id);
        self.region_stack.push(Vec::new());
        self.push_frame(idx);
        track_into(&mut deps, || f(self));
        self.stack.pop();
        let nested = self.region_stack.pop().unwrap_or_default();
        report_deps(&deps);
        // The region's nodes were allocated depth-first after `idx`, so the
        // template is that arena range with links rebased to start at 0.
        let mut nodes: Vec<Node> = self.arena.as_slice()[idx..]
            .iter()
            .map(|n| {
                let mut c = n.clone();
                c.first_child = c.first_child.map(|i| i - idx);
                c.last_child = c.last_child.map(|i| i - idx);
                c.next_sibling = c.next_sibling.map(|i| i - idx);
                c
            })
            .collect();
        nodes[0].next_sibling = None;
        debug_assert_eq!(nodes.len(), capture_subtree(self.arena, idx).len());
        let focusables = self.focusables[fs..].to_vec();
        let access = nodes
            .iter()
            .filter_map(|n| self.access.get(&n.id).map(|a| (n.id, a.clone())))
            .collect();
        let entry = RegionEntry {
            inputs,
            deps,
            viewport: self.viewport,
            focus: self.focus_target.filter(|f| focusables.contains(f)),
            focusables,
            bindings: self.bindings[bs..].to_vec(),
            motions: self.motions[ms..].to_vec(),
            access,
            cacheable: self.customs.len() == customs_before,
            last_frame: self.memo.frame,
            nested,
            nodes,
        };
        if let Some(parent) = self.region_stack.last_mut() {
            parent.extend(entry.nested.iter().copied());
            parent.push(id);
        }
        self.memo.entries.insert(id, entry);
    }

    /// [`Ui::memo`] without explicit inputs: the subtree reruns only when a
    /// signal it read changed or input reaches it. Read all changing state
    /// through [`Signal::get`] inside `f`.
    #[track_caller]
    pub fn reactive(&mut self, key: u64, f: impl FnOnce(&mut Self)) {
        self.memo(key, 0, f);
    }

    fn region_reusable(&self, e: &RegionEntry, inputs: u64) -> bool {
        if !e.cacheable || e.inputs != inputs || e.viewport != self.viewport {
            return false;
        }
        if deps_changed(&e.deps) {
            return false;
        }
        if !e.focusables.is_empty() {
            let Some(target) = self.focus_target else {
                return false;
            };
            if e.focusables.contains(&target) != e.focus.is_some()
                || e.focus.is_some_and(|f| f != target)
            {
                return false;
            }
        }
        let inp = self.input;
        let keyboard = inp.key.is_some()
            || !inp.text.is_empty()
            || inp.backspace
            || inp.paste.is_some()
            || inp.ime_composition.is_some()
            || inp.ime_commit.is_some();
        if keyboard && e.focus.is_some() {
            return false;
        }
        let owns = |id: NodeId| e.nodes.iter().any(|n| n.id == id);
        if inp.access_click.is_some_and(owns)
            || inp.access_value.as_ref().is_some_and(|(id, _)| owns(*id))
            || self.capture.is_some_and(owns)
        {
            return false;
        }
        if inp.click_edge || inp.mouse_down || inp.scroll_y != 0.0 {
            if let Some(m) = inp.mouse {
                let root = e.nodes.first().map(|n| n.id);
                if root.and_then(|id| self.prev_rect(id)).is_none() {
                    return false;
                }
                let hit = e.nodes.iter().any(|n| {
                    self.prev_rect(n.id)
                        .is_some_and(|r| r.inflate(8.0).contains(m))
                });
                if hit {
                    return false;
                }
            }
        }
        true
    }

    fn replay_region(&mut self, e: &RegionEntry) {
        let base = self.append_template(&e.nodes);
        self.focusables.extend_from_slice(&e.focusables);
        if let Some(f) = e.focus {
            *self.focus = Some(f);
            if let Some(i) = e
                .nodes
                .iter()
                .position(|n| n.id == f && n.keyboard_button && !n.disabled)
            {
                self.focused_button = Some(base + i);
            }
        }
        self.bindings.extend(e.bindings.iter().cloned());
        self.motions.extend_from_slice(&e.motions);
        for (id, info) in &e.access {
            self.access.insert(*id, info.clone());
        }
        let frame = self.memo.frame;
        for id in &e.nested {
            if let Some(n) = self.memo.entries.get_mut(id) {
                n.last_frame = frame;
            }
        }
        if let Some(parent) = self.region_stack.last_mut() {
            parent.extend(e.nested.iter().copied());
            parent.push(e.nodes[0].id);
        }
    }

    /// Appends a captured subtree under the current parent and returns the
    /// arena index of its root; template node `i` lands at `root + i`.
    fn append_template(&mut self, tmpl: &[Node]) -> usize {
        let base = self.arena.alive();
        for n in tmpl {
            let mut c = n.clone();
            c.first_child = c.first_child.map(|i| i + base);
            c.last_child = c.last_child.map(|i| i + base);
            c.next_sibling = c.next_sibling.map(|i| i + base);
            self.arena.alloc(c);
        }
        if !tmpl.is_empty() {
            self.link_child(self.stack.last().unwrap().arena_idx, base);
        }
        base
    }

    fn link_child(&mut self, parent: usize, child: usize) {
        if let Some(l) = self.arena.get(parent).last_child {
            self.arena.get_mut(l).next_sibling = Some(child);
        } else {
            self.arena.get_mut(parent).first_child = Some(child);
        }
        let p = self.arena.get_mut(parent);
        p.last_child = Some(child);
        p.child_count += 1;
    }

    #[inline]
    fn resolve_id(
        &mut self,
        kind: Kind,
        loc: &'static std::panic::Location<'static>,
        commit: bool,
    ) -> (usize, NodeId) {
        let top = self.stack.last_mut().unwrap();
        let (parent, pid) = (top.arena_idx, top.parent_id);
        let base = mix_u64(pid, kind as u64 + 1);
        let key = if commit {
            self.next_key.take()
        } else {
            self.next_key
        };
        let id = match key {
            Some(k) => mix_u64(base, k ^ 0x4b45_795f),
            None => {
                let (lh, ku, len) = (location_hash(loc), kind as u8, top.inline_len as usize);
                let mut ord = None;
                for slot in &mut top.inline[..len] {
                    if slot.0 == lh && slot.1 == ku {
                        ord = Some(slot.2);
                        if commit {
                            slot.2 += 1;
                        }
                        break;
                    }
                }
                let ord = match ord {
                    Some(o) => o,
                    None if len < 8 => {
                        if commit {
                            top.inline[len] = (lh, ku, 1);
                            top.inline_len = (len + 1) as u8;
                        }
                        0
                    }
                    None if commit => {
                        let e = self.loc_counts.entry((pid, lh, ku)).or_insert(0);
                        let o = *e;
                        *e = o + 1;
                        o
                    }
                    None => self.loc_counts.get(&(pid, lh, ku)).copied().unwrap_or(0),
                };
                mix_u64(mix_u64(base, lh), ord as u64)
            }
        };
        (parent, id)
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
        let tid = self.interner.get_or_intern(text);
        self.push_node_interned(kind, tid, style, value, checked)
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
        let (parent, id) = self.resolve_id(kind, std::panic::Location::caller(), true);
        style = self.ext.theme.resolve(kind, style);
        if style.width.is_none() && kind == Kind::Slider {
            style.width = Some(160.0);
        }
        let mut node = Node::new(id, kind);
        (node.text, node.style, node.value, node.checked) = (text_id, style, value, checked);
        if let Some((mk, tmpl)) = self.next_motion.take() {
            node.motion_key = mk;
            self.motions.push((mk, tmpl));
        }
        let idx = self.arena.alloc(node);
        self.link_child(parent, idx);
        idx
    }

    #[track_caller]
    #[inline]
    fn node_id_peek(&mut self, kind: Kind) -> NodeId {
        self.resolve_id(kind, std::panic::Location::caller(), false)
            .1
    }

    /// Titled window panel (microui `begin_window` analogue): a bordered
    /// container with a title label; body widgets go inside `f`.
    #[track_caller]
    pub fn window(&mut self, title: &str, mut s: Style, f: impl FnOnce(&mut Self)) {
        if s.padding == Edges::ZERO {
            s.padding = Edges::all(12.0);
        }
        if s.gap == 0.0 {
            s.gap = 8.0;
        }
        let t = self.ext.theme;
        s.radius = s.radius.max(t.radius_lg);
        s.direction = Direction::Column;
        s.bg.get_or_insert(t.surface);
        s.border.get_or_insert(t.border);
        self.container(s, |ui| {
            ui.label_styled(title, Style::default().font_size(t.font_size_lg));
            f(ui);
        });
    }

    #[track_caller]
    pub(crate) fn button_impl(
        &mut self,
        text: &str,
        enabled: bool,
        keyboard: bool,
        mut s: Style,
    ) -> bool {
        if s.padding == Edges::ZERO {
            s.padding = Edges::symmetric(14.0, 7.0);
        }
        let t = self.ext.theme;
        let bg = s.bg.unwrap_or(t.accent);
        if s.fg == Style::DEFAULT_FG {
            s.fg = t.on_accent;
        }
        let radius = s.radius.max(t.radius_md);
        s = s
            .radius(radius)
            .bg(if enabled { bg } else { t.disabled_fill(bg) });
        let idx = self.push_node(Kind::Button, text, s, 0.0, false);
        let n = self.arena.get_mut(idx);
        (n.disabled, n.keyboard_button) = (!enabled, enabled && keyboard);
        let id = n.id;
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

    /// Returns (changed, new_value 0..1).
    #[track_caller]
    pub fn slider(&mut self, value: f64, style: Style) -> (bool, f64) {
        let (mut v, mut changed) = (value.clamp(0.0, 1.0), false);
        if let Some((id, AccessValue::Number(nv))) = &self.input.access_value {
            if *id == self.node_id_peek(Kind::Slider) && nv.is_finite() && !self.blocked_by_modal()
            {
                let nv = nv.clamp(0.0, 1.0);
                changed = (nv - v).abs() > f64::EPSILON;
                v = nv;
            }
        } else if self.input.mouse_down {
            let id = self.node_id_peek(Kind::Slider);
            if let (Some(r), Some(m)) = (self.prev_rect(id), self.input.mouse) {
                if r.inflate(6.0).contains(m) && !self.occluded(m) {
                    let nv = ((m.x - r.x) / r.w.max(1.0)).clamp(0.0, 1.0) as f64;
                    if (nv - v).abs() > f64::EPSILON {
                        (v, changed) = (nv, true);
                    }
                }
            }
        }
        self.push_node(Kind::Slider, "", style, v, false);
        (changed, v)
    }

    /// Single-line text field over a `String`. Caret, selection and undo
    /// history live in the `App`, keyed by the field's id. Returns `true`
    /// when the text changed.
    #[track_caller]
    pub fn text_input(&mut self, buf: &mut String, placeholder: &str, style: Style) -> bool {
        self.edit_field(buf, placeholder, style).0
    }

    #[track_caller]
    fn edit_widget<B: EditTarget>(&mut self, buf: &mut B, placeholder: &str, style: Style) -> bool {
        let (changed, moved) = self.edit_field(buf, placeholder, style);
        changed || moved
    }

    /// The shared text-field engine: pointer, keys, shortcuts, typed text,
    /// paste and IME go through one [`EditState`]. Returns (text changed,
    /// caret or selection moved).
    #[track_caller]
    fn edit_field<B: EditTarget>(
        &mut self,
        buf: &mut B,
        placeholder: &str,
        style: Style,
    ) -> (bool, bool) {
        let id = self.node_id_peek(Kind::TextInput);
        let focused = self.focus_register(id);
        let inp = self.input;
        let mut st = self.edit_states.remove(&id).unwrap_or_else(|| {
            let mut st = EditState::new(buf.caret().unwrap_or(usize::MAX));
            st.clamp(&buf.text());
            st
        });
        if let Some(c) = buf.caret().filter(|&c| c != st.cursor()) {
            st.set_cursor(&buf.text(), c, false); // moved by the app
        }
        st.clamp(&buf.text());
        let before = (st.cursor(), st.anchor());
        let comp = inp.ime_composition.as_deref().filter(|s| !s.is_empty());
        let mut changed = false;
        if let Some((target, AccessValue::Text(value))) = &inp.access_value {
            if *target == id && !self.blocked_by_modal() {
                let value = sanitize(value, B::MULTILINE);
                if buf.text() != value {
                    st.select_all(&buf.text());
                    changed = st.paste(buf, &value);
                    buf.set_caret(st.cursor());
                }
            }
        }
        let mods = inp.mods;
        let prev = self.prev_rect(id);
        if focused {
            // Pointer: click places the caret (shift-click extends), drag selects.
            let pressed = inp.click_edge && prev.zip(inp.mouse).is_some_and(|(r, m)| r.contains(m));
            let dragging = !inp.click_edge && inp.mouse_down && *self.capture == Some(id);
            if let (true, Some(r), Some(m)) = (pressed || dragging, prev, inp.mouse) {
                let text = buf.text();
                let measure = field_measure(self.text_cache, style.font_size);
                let g = FieldGeom::new(r, &style, &text, Some(st.cursor()), &measure);
                let at = g.hit(&text, m.x, m.y, &measure);
                st.set_cursor(&text, at, dragging || mods.shift);
                if pressed {
                    *self.capture = Some(id);
                }
            }
            if comp.is_none() {
                if let Some(cmd) = inp.command {
                    match cmd {
                        EditCommand::SelectAll => st.select_all(&buf.text()),
                        EditCommand::Copy => {
                            self.clipboard_out = st
                                .selected_text(&buf.text())
                                .map(Into::into)
                                .or(self.clipboard_out.take());
                        }
                        EditCommand::Cut => {
                            if let Some(t) = st.cut(buf) {
                                (self.clipboard_out, changed) = (Some(t), true);
                            }
                        }
                        EditCommand::Undo => changed |= st.undo(buf),
                        EditCommand::Redo => changed |= st.redo(buf),
                    }
                }
                if let Some(k) = inp.key {
                    let motion = match k {
                        KeyAction::Left => Some(Motion::Left),
                        KeyAction::Right => Some(Motion::Right),
                        KeyAction::Home if mods.word || !B::MULTILINE => Some(Motion::Start),
                        KeyAction::End if mods.word || !B::MULTILINE => Some(Motion::EndOfText),
                        KeyAction::Home => Some(Motion::Home),
                        KeyAction::End => Some(Motion::End),
                        KeyAction::Up if B::MULTILINE => Some(Motion::Up),
                        KeyAction::Down if B::MULTILINE => Some(Motion::Down),
                        KeyAction::Up | KeyAction::PageUp => Some(Motion::Start),
                        KeyAction::Down | KeyAction::PageDown => Some(Motion::EndOfText),
                        _ => None,
                    };
                    if let Some(m) = motion {
                        st.move_caret(&buf.text(), m, mods, &Seg);
                    }
                    match k {
                        KeyAction::Delete => changed |= st.delete(buf, mods.word, &Seg),
                        KeyAction::Enter if B::MULTILINE => changed |= st.insert(buf, "\n"),
                        _ => {}
                    }
                }
                if inp.backspace {
                    changed |= st.backspace(buf, mods.word, &Seg);
                }
            }
            if let Some(p) = &inp.paste {
                changed |= st.paste(buf, &sanitize(p, B::MULTILINE));
            }
            if let Some(c) = &inp.ime_commit {
                changed |= st.paste(buf, &sanitize(c, B::MULTILINE));
            }
            if comp.is_none() && !inp.text.is_empty() {
                changed |= st.insert(buf, &sanitize(&inp.text, B::MULTILINE));
            }
            buf.set_caret(st.cursor());
        }
        if *self.capture == Some(id) && !inp.mouse_down {
            *self.capture = None;
        }
        let moved = (st.cursor(), st.anchor()) != before;
        let text = buf.text();
        let (shown, caret) = match (focused, comp) {
            (true, Some(c)) => {
                let (p, at, r) = st.preedit_preview(&text, c, inp.ime_cursor);
                let caret = TextCaret {
                    cursor: at as u32,
                    anchor: at as u32,
                    preedit_start: r.start as u32,
                    preedit_end: r.end as u32,
                    ..Default::default()
                };
                (std::borrow::Cow::Owned(p), Some(caret))
            }
            (true, None) => {
                let caret = TextCaret {
                    cursor: st.cursor() as u32,
                    anchor: st.anchor().unwrap_or(st.cursor()) as u32,
                    ..Default::default()
                };
                (text, Some(caret))
            }
            (false, _) => (text, None),
        };
        if let (Some(c), Some(r)) = (caret, prev) {
            let measure = field_measure(self.text_cache, style.font_size);
            let g = FieldGeom::new(r, &style, &shown, Some(c.cursor as usize), &measure);
            self.ime_area = Some(g.caret_rect(&shown, c.cursor as usize, &measure));
        }
        let idx = if shown.is_empty() {
            let ph = style.fg(Color::from_hex(0x8a8a95));
            self.push_node(Kind::TextInput, placeholder, ph, 0.0, false)
        } else {
            self.push_node(Kind::TextInput, &shown, style, 0.0, false)
        };
        drop(shown);
        self.arena.get_mut(idx).caret = caret.map(|c| {
            if buf.text().is_empty() && comp.is_none() {
                TextCaret::default()
            } else {
                c
            }
        });
        self.edit_states.insert(id, st);
        (changed, moved)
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
        let (clicked, was_cap) = (
            prev.is_some_and(|r| self.clicked_rect(r)),
            *self.capture == Some(id),
        );
        if clicked {
            *self.capture = Some(id);
        }
        let released = was_cap && !self.input.mouse_down;
        let ev = WidgetEvent {
            mouse: self.input.mouse,
            clicked,
            dragging: self.input.mouse_down && (clicked || was_cap),
            released,
        };
        let handled = if self.input.access_click == Some(id)
            && !self.blocked_by_modal()
            && widget
                .accessibility()
                .is_some_and(|i| i.role == AccessRole::Button)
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
        } else if clicked || was_cap {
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
        let dkey = widget.damage_key();
        let idx = self.push_node(Kind::Custom, "", style, 0.0, false);
        debug_assert_eq!(self.arena.get(idx).id, id);
        self.arena.get_mut(idx).custom_hash = dkey;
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
        let over = !self.input.click_edge
            && self.input.scroll_y.is_finite()
            && self
                .prev_rect(id)
                .is_some_and(|r| self.input.mouse.is_some_and(|p| r.contains(p)));
        if over {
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
        vp_h: f32,
        mut render_row: impl FnMut(&mut Self, usize),
    ) {
        if row_h <= 0.0 || total == 0 {
            return;
        }
        let scroll = scroll.clamp(0.0, (total as f32 * row_h - vp_h).max(0.0));
        let rows = visible_rows(
            total,
            f64::from(scroll / row_h),
            f64::from((scroll + vp_h) / row_h),
        );
        if rows.start > 0 {
            self.spacer(Style::default().height(rows.start as f32 * row_h));
        }
        let rem = total - rows.end;
        for i in rows {
            render_row(self, i);
        }
        if rem > 0 {
            self.spacer(Style::default().height(rem as f32 * row_h));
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
        vp_h: f32,
        row_key: impl Fn(usize) -> u64,
        index_of: impl Fn(u64) -> Option<usize>,
        mut render_row: impl FnMut(&mut Self, usize, u64),
    ) {
        let vp_h = if vp_h.is_finite() { vp_h.max(0.0) } else { 0.0 };
        let page = ((f64::from(vp_h) / f64::from(state.row_height)) as usize).min(total);
        let idx = self.push_node(
            Kind::Container,
            "",
            Style::default().height(vp_h),
            0.0,
            false,
        );
        let list_id = self.arena.get(idx).id;
        let focused_row = state
            .focused_row
            .take()
            .filter(|&(id, _, _)| self.focus_target == Some(id));
        let (delta, requested) = (
            std::mem::take(&mut state.pending_delta),
            state.pending_row.take(),
        );
        if page == 0 {
            state.offset = 0.0;
            return;
        }
        self.push_frame(idx);
        state.scroll_by(self.scroll_y());
        let (delta, max_off) = (
            delta + std::mem::take(&mut state.pending_delta),
            (total - page) as f64,
        );
        state.offset = (state.offset + delta).clamp(0.0, max_off);
        let page_delta = if self.focus_target == Some(list_id) || focused_row.is_some() {
            match self.input.key {
                Some(KeyAction::PageUp) => -(page as f64),
                Some(KeyAction::PageDown) => page as f64,
                _ => 0.0,
            }
        } else {
            0.0
        };
        if let Some(i) = requested {
            state.reveal(i.min(total - 1), page);
        } else if page_delta != 0.0 {
            state.offset = (state.offset + page_delta).clamp(0.0, max_off).floor();
        } else if delta == 0.0 {
            if let Some((_, key, old)) = focused_row {
                let i = if old < total && row_key(old) == key {
                    Some(old)
                } else {
                    index_of(key).filter(|&i| i < total && row_key(i) == key)
                };
                if let Some(i) = i {
                    state.reveal(i, page);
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
            let (key, fs) = (row_key(i), self.focusables.len());
            self.key(key);
            self.column(Style::default().height(state.row_height), |ui| {
                render_row(ui, i, key)
            });
            if let Some(id) = self.focus.filter(|id| self.focusables[fs..].contains(id)) {
                state.focused_row = Some((id, key, i));
            }
        }
        if focused_row.is_some() && state.focused_row.is_none() {
            *self.focus = Some(list_id);
        }
        if *self.focus == Some(list_id) {
            let s = &mut self.arena.get_mut(idx).style;
            (s.bg, s.border) = (Some(Color::TRANSPARENT), Some(Color::from_hex(0xffe080)));
        }
        self.stack.pop();
    }
}

// ---------------------------------------------------------------- App

/// What one frame did, returned by [`App::frame`].
#[derive(Debug, Clone, Copy, Default)]
pub struct FrameStats {
    /// The view's tree hash was unchanged, so layout and paint were skipped.
    pub skipped: bool,
    /// Nodes in the tree.
    pub nodes: usize,
    /// Scene items built.
    pub items: usize,
    /// Draw batches.
    pub batches: usize,
    /// Damaged regions repainted.
    pub damage_rects: usize,
    /// Total damaged area in square pixels.
    pub damage_area: f32,
    /// Layout-cache hits.
    pub layout_hits: u64,
    /// Layout-cache misses.
    pub layout_misses: u64,
}

/// One entry in the flight recorder: a frame's stats plus its wall-clock
/// duration. The recorder keeps the last 256 frames (oldest evicted), so a
/// bug report can attach `App::flight_recorder()` and show exactly what
/// the frame pipeline did frame by frame.
#[derive(Debug, Clone, Copy)]
pub struct FlightRecord {
    /// Frame number.
    pub frame: u64,
    /// Layout and paint were skipped.
    pub skipped: bool,
    /// Nodes in the tree.
    pub nodes: usize,
    /// Scene items built.
    pub items: usize,
    /// Draw batches.
    pub batches: usize,
    /// Damaged regions repainted.
    pub damage_rects: usize,
    /// Total damaged area in square pixels.
    pub damage_area: f32,
    /// Layout-cache hits.
    pub layout_hits: u64,
    /// Layout-cache misses.
    pub layout_misses: u64,
    /// Wall-clock time spent in the frame, in microseconds.
    pub duration_us: u64,
}

const FLIGHT_CAPACITY: usize = 256;

/// Running totals since the app started.
#[derive(Debug, Default)]
pub struct Stats {
    /// Frames run.
    pub frames: u64,
    /// Frames skipped before layout because nothing changed.
    pub skipped_frames: u64,
    /// Frames laid out that had nothing to repaint.
    pub paint_skipped_frames: u64,
    /// Nodes built, summed over frames.
    pub nodes_total: u64,
    /// Scene items built, summed over frames.
    pub items_total: u64,
    /// Draw batches, summed over frames.
    pub batches_total: u64,
    /// Damaged regions, summed over frames.
    pub damage_rects_total: u64,
    /// Memoized subtrees reused without running their closure.
    pub memo_hits: u64,
    /// Memoized subtrees that had to be rebuilt.
    pub memo_misses: u64,
    /// Times the string interner was rebuilt after passing
    /// `INTERNER_COMPACT_BYTES`.
    pub interner_compactions: u64,
}

/// Interned text above which `App` rebuilds its interner (see
/// `Stats::interner_compactions`).
pub const INTERNER_COMPACT_BYTES: usize = 32 << 20;

#[derive(Default)]
struct AppInner {
    arena: Arena<Node>,
    interner: Interner,
    text_cache: TextCache,
    layout_cache: LayoutCache,
    retained: Retained,
    scene: Vec<DisplayItem>,
    customs: WidgetRegistry,
    access_info: FastMap<NodeId, AccessInfo>,
    hit_index: SpatialIndex,
    hit_index_valid: bool,
    clipboard: Option<Box<dyn Clipboard>>,
    edit_states: FastMap<NodeId, EditState>,
    copied: Option<String>,
    ime_area: Option<Rect>,
    file_dialog: Option<Box<dyn FileDialog>>,
    perfetto: Option<crate::perfetto::Trace>,
    flight: VecDeque<FlightRecord>,
    bindings: Vec<(NodeId, BoundValue)>,
    motions_pending: Vec<(u64, Spring)>,
    executor: Executor,
    motion_states: FastMap<u64, [Spring; 4]>,
    pending_force: Vec<NodeId>,
    last_damage: Vec<Rect>,
    ink_damage: InkDamage,
    context: Option<Box<dyn Any + Send>>,
    focus: Option<NodeId>,
    focusables: Vec<NodeId>,
    memo: MemoCache,
    loc_counts: FastMap<(NodeId, u64, u8), u32>,
    fmt_buf: String,
    ui_stack: Vec<UiFrame>,
    capture: Option<NodeId>,
    deps: Vec<(u64, u64)>,
    last_root_hash: Option<u64>,
    wake_at: Option<Instant>,
    motion_wake_at: Option<Instant>,
    /// The last frame handled input or messages, so the view may have read
    /// state before it changed: run one more frame to show the result.
    settle: bool,
    last_root: usize,
    last_hover: Option<NodeId>,
    new_rects: FastMap<NodeId, Rect>,
    new_hashes: FastMap<NodeId, u64>,
    new_info: FastMap<NodeId, (Kind, InternId)>,
    new_order: Vec<NodeId>,
    batches: Vec<Batch>,
    ext: widgets::WidgetState,
    floating_ids: Vec<NodeId>,
    /// Physical pixels per logical pixel (HiDPI). 1.0 draws the scene as laid out.
    scale: f32,
    scaled_scene: Vec<DisplayItem>,
    scaled_batches: Vec<Batch>,
}

impl AppInner {
    fn settle_at(&self) -> Option<Instant> {
        self.settle.then(Instant::now)
    }
}

/// Messages handled per frame before the rest wait for the next one, so a
/// command that keeps sending itself messages cannot freeze the UI.
const EFFECT_BUDGET: usize = 1024;

/// A running [`Program`]: owns the model and the retained tree, and turns input into frames.
pub struct App<P: Program> {
    /// The application state.
    pub model: P::Model,
    /// Window size in logical pixels.
    pub viewport: Size,
    /// Built-in CPU renderer used by [`frame`](Self::frame).
    pub renderer: CpuRenderer,
    /// Placeholder device; [`frame`](Self::frame) uses the CPU renderer.
    pub gpu: NullGpu,
    /// Running totals.
    pub stats: Stats,
    inner: AppInner,
    effects: Runtime<P::Msg>,
    subscribed: bool,
    _program: std::marker::PhantomData<P>,
}

impl<P: Program> App<P> {
    /// An app over `model` with a `viewport`-sized CPU framebuffer. No frame is run yet.
    pub fn new(model: P::Model, viewport: Size) -> Self {
        let inner = AppInner {
            interner: Interner::new(),
            fmt_buf: String::with_capacity(64),
            ui_stack: Vec::with_capacity(32),
            scale: 1.0,
            ..Default::default()
        };
        Self {
            model,
            viewport,
            renderer: CpuRenderer::new(
                viewport.w as u32,
                viewport.h as u32,
                Theme::dark().background,
            ),
            gpu: NullGpu::default(),
            stats: Stats::default(),
            inner,
            effects: Runtime::default(),
            subscribed: false,
            _program: std::marker::PhantomData,
        }
    }

    /// Drop every interned string and the caches keyed by them. The next
    /// frame rebuilds from scratch.
    fn compact_interner(&mut self) {
        let d = &mut self.inner;
        d.interner = Interner::new();
        d.text_cache.clear();
        d.memo.clear();
        d.ink_damage = InkDamage::default();
        d.layout_cache.clear();
        d.retained = Retained::default();
        d.scene.clear();
        (d.last_root_hash, d.hit_index_valid) = (None, false);
        d.deps.clear();
        self.stats.interner_compactions += 1;
    }

    /// Install a shaping backend (e.g. cosmic-text); forces a full relayout.
    pub fn set_text_system(&mut self, sys: Rc<dyn TextSystem>) {
        let d = &mut self.inner;
        d.text_cache.set_system(sys);
        d.ink_damage = InkDamage::default();
        d.layout_cache.clear();
        d.retained = Retained::default();
        d.last_root_hash = None;
        d.deps.clear();
    }

    fns! {
        /// Schedule a wakeup after `dur` (animation/timer): the platform loop
        /// sleeps until then (`WaitUntil`) instead of spinning. The frame at or
        /// after the deadline clears it.
        pub fn wake_in(&mut self, dur: Duration) { self.inner.wake_at = Some(Instant::now() + dur); }
        /// Cancel the wake scheduled by [`Self::wake_in`], if any.
        /// Other sources of redraws are unaffected.
        pub fn cancel_wake(&mut self) { self.inner.wake_at = None; }
        /// When the host should run the next frame even without input: for a
        /// [`wake_in`](Self::wake_in) timer, an animation, or effects that
        /// are ready or due. `None` means sleep until input or the waker.
        pub fn wake_deadline(&self) -> Option<Instant> { self.inner.wake_at.into_iter().chain(self.inner.motion_wake_at).chain(self.inner.settle_at()).chain(self.effects.deadline()).min() }
        /// Spawn a cooperative task stepped once per frame (before the view).
        pub fn spawn_task(&mut self, name: impl Into<String>, f: impl FnMut() -> bool + 'static) -> TaskId { self.inner.executor.spawn(name, f) }
        /// The cooperative task executor.
        pub fn executor(&self) -> &Executor { &self.inner.executor }
        /// Set keyboard focus by node id (platform adapters / assistive tech).
        pub fn set_focus_by_id(&mut self, id: Option<NodeId>) { if id.is_none_or(|id| self.inner.focusables.contains(&id)) { self.inner.focus = id; } }
        /// Store a typed ambient context readable via `Ui::context::<T>()`.
        pub fn set_context<T: Any + Send + 'static>(&mut self, ctx: T) { self.inner.context = Some(Box::new(ctx)); }
        /// Request a repaint of a node next frame (external invalidation).
        pub fn request_repaint(&mut self, id: NodeId) { self.inner.pending_force.push(id); }
        /// Damage rects from the most recent non-skipped frame (empty if the
        /// last frame was skipped). Used by present-with-damage backends.
        pub fn last_damage_rects(&self) -> &[Rect] { &self.inner.last_damage }
        /// Recent frame records, oldest first. Attach these to bug reports to
        /// show frame skipping, layout, and repaint activity.
        pub fn flight_recorder(&self) -> &VecDeque<FlightRecord> { &self.inner.flight }
        /// Start a fresh, bounded capture of CPU frame phases. Disabled by default.
        pub fn enable_perfetto_trace(&mut self) { self.inner.perfetto = Some(crate::perfetto::Trace::new(FLIGHT_CAPACITY)); }
        /// Write the latest captured frames in Perfetto/Chrome Trace JSON format.
        /// Device spans time the caller, not GPU completion or display presentation.
        pub fn write_perfetto_trace(&self, out: impl std::io::Write) -> std::io::Result<()> {
            self.inner.perfetto.as_ref().ok_or_else(|| std::io::Error::new(std::io::ErrorKind::InvalidInput, "Perfetto tracing was not enabled"))?.write(out)
        }
        /// Installs the clipboard used for paste and copy.
        pub fn set_clipboard(&mut self, cb: Box<dyn Clipboard>) { self.inner.clipboard = Some(cb); }
        /// Text from the installed clipboard, if any.
        pub fn paste_from_clipboard(&mut self) -> Option<String> { self.inner.clipboard.as_mut().and_then(|c| c.get_text()) }
        /// Copies `text` to the installed clipboard. Returns whether it worked.
        pub fn copy_to_clipboard(&mut self, text: &str) -> bool { self.inner.clipboard.as_mut().is_some_and(|c| c.set_text(text)) }
        /// Text a field copied or cut this frame, for hosts that own the OS
        /// clipboard. Empty when a [`Clipboard`] was installed with `set_clipboard`.
        pub fn take_copied_text(&mut self) -> Option<String> { self.inner.copied.take() }
        /// Caret rectangle of the focused text field, for the IME candidate
        /// window. `None` when no text field has focus: hosts turn IME off.
        pub fn ime_cursor_area(&self) -> Option<Rect> { self.inner.ime_area }
        /// Caret and selection of the focused text field, as last drawn.
        pub fn text_caret(&self) -> Option<TextCaret> { self.inner.arena.iter_alive().find_map(|(_, n)| n.caret) }
        /// Installs the native file-dialog implementation.
        pub fn set_file_dialog(&mut self, fd: Box<dyn FileDialog>) { self.inner.file_dialog = Some(fd); }
        /// Blocking platform open-file dialog; `None` if unset or cancelled.
        pub fn pick_open_file(&self, title: &str) -> Option<PathBuf> { self.inner.file_dialog.as_ref().and_then(|d| d.open_file(title)) }
        /// Blocking platform save-file dialog; `None` if unset or cancelled.
        pub fn pick_save_file(&self, title: &str) -> Option<PathBuf> { self.inner.file_dialog.as_ref().and_then(|d| d.save_file(title)) }
        /// Blocking platform open-folder dialog; `None` if unset or cancelled.
        pub fn pick_folder(&self, title: &str) -> Option<PathBuf> { self.inner.file_dialog.as_ref().and_then(|d| d.open_folder(title)) }
        /// Laid-out rectangle of a node from the last frame.
        pub fn rect_of(&self, id: NodeId) -> Option<Rect> { self.inner.retained.rects.get(&id).copied() }
        /// Scene items of the last frame.
        pub fn scene(&self) -> &[DisplayItem] { &self.inner.scene }
        /// Interner resolving the scene's text.
        pub fn interner(&self) -> &Interner { &self.inner.interner }
        /// Text measurement cache.
        pub fn text_cache(&self) -> &TextCache { &self.inner.text_cache }
        /// Layout cache.
        pub fn layout_cache(&self) -> &LayoutCache { &self.inner.layout_cache }
        /// Accessibility descriptions collected from custom widgets this frame,
        /// keyed by node id (see `CustomWidget::accessibility`).
        pub fn accessibility(&self) -> &FastMap<NodeId, AccessInfo> { &self.inner.access_info }
        /// Last frame's retained layout state.
        pub fn retained(&self) -> &Retained { &self.inner.retained }
        /// Subtrees cached by `Ui::memo` and `Ui::reactive`.
        pub fn memo_cache(&self) -> &MemoCache { &self.inner.memo }
        /// Writes the CPU framebuffer as a binary PPM image.
        pub fn write_ppm(&self, path: &str) -> std::io::Result<()> { self.renderer.write_ppm(path) }
        /// Run `msg` through [`Program::update`] now and start the task it
        /// returns. Its messages arrive on later frames.
        pub fn dispatch(&mut self, msg: P::Msg) { self.update(msg); }
        /// The current theme.
        pub fn theme(&self) -> &Theme { &self.inner.ext.theme }
        /// Switch theme; the next frame repaints the whole window with it.
        /// A view can also switch with [`Ui::set_theme`].
        pub fn set_theme(&mut self, theme: Theme) { self.inner.ext.theme = theme; }
        #[cfg(feature = "automation")]
        pub(crate) fn is_custom_widget(&self, id: NodeId) -> bool { self.inner.customs.contains_key(&id) }
        fn has_active_motion(&self) -> bool { self.inner.motion_states.values().any(|s| s.iter().any(|sp| !sp.is_settled())) }
    }

    fn update(&mut self, msg: P::Msg) {
        let cmd = P::update(&mut self.model, msg);
        self.effects.spawn(cmd);
        self.subscribed = false;
    }

    /// Fold effect results into the model: run due timers and subscriptions,
    /// poll woken futures, and pass their messages to `update`, until nothing
    /// is ready or the per-frame budget is spent. Returns how many messages
    /// were handled. [`frame`](Self::frame) calls this before `view`; tests
    /// and custom hosts can call it directly.
    pub fn run_effects(&mut self) -> usize {
        let mut handled = 0;
        while handled < EFFECT_BUDGET {
            self.effects.poll(Instant::now());
            let Some(msg) = self.effects.pop() else { break };
            self.update(msg);
            handled += 1;
        }
        self.resubscribe();
        handled
    }

    fn resubscribe(&mut self) {
        if !self.subscribed {
            self.subscribed = true;
            self.effects.subscribe(P::subscription(&self.model));
        }
    }

    /// Futures, timers and queued messages from tasks that have not
    /// delivered their result yet. Zero means only input, subscriptions or a
    /// [`wake_in`](Self::wake_in) timer can wake the app.
    pub fn effects_in_flight(&self) -> usize {
        self.effects.in_flight()
    }

    /// Subscriptions currently running, from the last
    /// [`Program::subscription`] call.
    pub fn subscriptions_running(&self) -> usize {
        self.effects.subscriptions()
    }

    /// Run frames until every task has delivered its result, sleeping
    /// until the next timer or wake-up in between. Returns `false` if effects
    /// are still in flight after `timeout`. Running subscriptions do not keep
    /// this waiting. Meant for tests and headless tools.
    pub fn settle(&mut self, timeout: Duration) -> bool {
        let end = Instant::now() + timeout;
        loop {
            self.frame(&FrameInput::default());
            if self.effects.in_flight() == 0 {
                return true;
            }
            let now = Instant::now();
            if now >= end {
                return false;
            }
            // Background work signals through the waker, which a headless
            // caller has no loop for, so check back at least every millisecond.
            let next = self
                .effects
                .deadline()
                .unwrap_or(end)
                .min(now + Duration::from_millis(1));
            std::thread::sleep(next.min(end).saturating_duration_since(now));
        }
    }

    /// Set the callback that wakes the host's event loop when a background
    /// effect finishes. It may be called from any thread; it should make the
    /// host run a frame soon (for winit, send an event through an
    /// `EventLoopProxy`). The built-in runners set this for you.
    pub fn set_waker(&mut self, waker: impl Fn() + Send + Sync + 'static) {
        self.effects.set_waker(std::sync::Arc::new(waker));
    }

    /// Set the HiDPI scale factor: physical pixels per logical pixel.
    ///
    /// `viewport`, layout, hit testing, input positions and the
    /// accessibility tree stay in logical pixels. The CPU framebuffer, the
    /// scene handed to the `GpuDevice` and [`App::last_damage_rects`] are in
    /// physical pixels (`logical * scale`). Window hosts call this with the
    /// platform scale factor, so a 2x display draws crisp text at the same
    /// apparent size as a 1x display. Non-finite or non-positive values
    /// reset the scale to 1.0.
    pub fn set_scale_factor(&mut self, scale: f32) {
        let scale = if scale.is_finite() && scale > 0.0 {
            scale
        } else {
            1.0
        };
        if scale != self.inner.scale {
            self.inner.scale = scale;
            self.resize(self.viewport);
        }
    }

    /// The HiDPI scale factor set by [`App::set_scale_factor`] (1.0 by default).
    pub fn scale_factor(&self) -> f32 {
        self.inner.scale
    }

    /// Resize the logical viewport. The CPU framebuffer becomes
    /// `viewport * scale_factor()` physical pixels.
    pub fn resize(&mut self, viewport: Size) {
        self.viewport = viewport;
        let s = self.inner.scale;
        self.renderer.resize(
            (viewport.w * s).round() as u32,
            (viewport.h * s).round() as u32,
        );
        let d = &mut self.inner;
        d.layout_cache.clear();
        d.retained = Retained::default();
        (d.last_root_hash, d.hit_index_valid) = (None, false);
        d.deps.clear();
    }

    /// Runs one frame with the built-in CPU renderer: view, layout, diff and damage-scoped paint.
    pub fn frame(&mut self, input: &FrameInput) -> FrameStats {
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
        let ext = &mut self.inner.ext;
        if !input.mouse_down {
            ext.drag = None;
        }
        ext.prev_mouse_down = input.mouse_down;
        if let Some(cb) = &mut self.inner.clipboard {
            if let Some(t) = self.inner.copied.take() {
                cb.set_text(&t);
            }
        }
        self.inner.motion_wake_at = self
            .has_active_motion()
            .then(|| Instant::now() + Duration::from_millis(16));
        P::after_frame(self, input);
    }

    fn record_flight(&mut self, s: &FrameStats, started: Instant, marks: crate::perfetto::Marks) {
        let d = &mut self.inner;
        if d.flight.len() >= FLIGHT_CAPACITY {
            d.flight.pop_front();
        }
        let rec = FlightRecord {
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
        d.flight.push_back(rec);
        if let Some(t) = &mut d.perfetto {
            t.push(started, rec, marks, FLIGHT_CAPACITY);
        }
    }

    fn render_frame(&mut self, input: &FrameInput, device: &mut dyn GpuDevice) -> FrameStats {
        let (started, mut marks, traced) =
            (Instant::now(), [None; 4], self.inner.perfetto.is_some());
        let ts = || traced.then(|| started.elapsed().as_micros() as u64);
        self.stats.frames += 1;
        self.run_effects();
        let d = &mut self.inner;
        if d.wake_at.is_some_and(|t| Instant::now() >= t) {
            d.wake_at = None;
        }
        d.executor.step_all();
        if d.interner.byte_len() > INTERNER_COMPACT_BYTES {
            // Changing text (a scrolled log, a ticking clock) interns new
            // strings every frame. Start over before that grows without
            // bound; one full repaint pays for it.
            self.compact_interner();
        }
        let d = &mut self.inner;
        d.arena.reset();
        let root = d.arena.alloc(Node::new(ROOT_ID, Kind::Container));
        d.last_root = root;
        d.customs.clear();
        d.access_info.clear();
        d.bindings.clear();
        d.motions_pending.clear();
        d.last_damage.clear();

        let prev_rects = std::mem::take(&mut d.retained.rects);
        d.memo.begin_frame();
        let (pending, forced) = {
            let mut ui = Ui::new(
                &mut d.arena,
                &mut d.interner,
                &prev_rects,
                input,
                &mut d.customs,
                &mut d.access_info,
                &mut d.capture,
                &mut d.bindings,
                &mut d.motions_pending,
                &d.context,
                &mut d.focus,
                &mut d.focusables,
                &mut d.memo,
                root,
            );
            ui.loc_counts = std::mem::take(&mut d.loc_counts);
            ui.loc_counts.clear();
            ui.fmt_buf = std::mem::take(&mut d.fmt_buf);
            let mut st = std::mem::take(&mut d.ui_stack);
            st.clear();
            st.push(UiFrame::new(root, ROOT_ID));
            ui.stack = st;
            ui.viewport = Some(self.viewport);
            ui.ext = std::mem::take(&mut d.ext);
            ui.ext.floating.clear();
            ui.ext.previous_modal = ui.ext.modal.take();
            ui.ext.modal_focus = None;
            ui.edit_states = std::mem::take(&mut d.edit_states);
            ui.text_cache = Some(&d.text_cache);
            track_into(&mut d.deps, || P::view(&mut self.model, &mut ui));
            if let Some(idx) = ui.focused_button {
                let n = ui.arena.get_mut(idx);
                if *ui.focus == Some(n.id) {
                    n.style.border = Some(ui.ext.theme.focus);
                }
            }
            if ui.focus.is_some_and(|id| !ui.focusables.contains(&id)) {
                *ui.focus = None;
            }
            let live = &ui.focusables;
            ui.edit_states.retain(|id, _| live.contains(id));
            if let Some(range) = ui.ext.modal_focus.take() {
                ui.focusables.truncate(range.end);
                ui.focusables.drain(..range.start);
                if ui.focus.is_none_or(|id| !ui.focusables.contains(&id)) {
                    *ui.focus = ui.focusables.first().copied();
                }
            }
            d.edit_states = std::mem::take(&mut ui.edit_states);
            d.ime_area = ui.ime_area;
            if let Some(t) = ui.clipboard_out.take() {
                d.copied = Some(t);
            }
            (d.loc_counts, d.fmt_buf, d.ui_stack) = (ui.loc_counts, ui.fmt_buf, ui.stack);
            d.ext = std::mem::take(&mut ui.ext);
            (
                std::mem::take(&mut ui.pending),
                std::mem::take(&mut ui.force_damage),
            )
        };
        d.retained.rects = prev_rects;
        d.memo.end_frame();
        let theme_changed = self.renderer.clear != d.ext.theme.background;
        let flow_children = attach_floating(d, root);

        let had_msgs = !pending.is_empty();
        self.inner.settle = had_msgs || input.has_edge_events();
        for m in pending {
            self.update(m);
        }
        self.resubscribe();

        let d = &mut self.inner;
        if !d.bindings.is_empty() {
            let bindings = std::mem::take(&mut d.bindings);
            let by_id: FastMap<NodeId, usize> =
                d.arena.iter_alive().map(|(i, n)| (n.id, i)).collect();
            for (id, bound) in &bindings {
                let Some(&idx) = by_id.get(id) else {
                    continue;
                };
                match bound {
                    BoundValue::Text(s) => {
                        d.arena.get_mut(idx).text = d.interner.get_or_intern(&s.peek())
                    }
                    BoundValue::Number(s) => d.arena.get_mut(idx).value = s.peek(),
                    BoundValue::Bool(s) => d.arena.get_mut(idx).checked = s.peek(),
                    BoundValue::DerivedText(f) => {
                        d.arena.get_mut(idx).text = d.interner.get_or_intern(&f())
                    }
                }
            }
        }
        (self.stats.memo_hits, self.stats.memo_misses) = (d.memo.hits, d.memo.misses);

        let root_hash = hash_subtree(&mut d.arena, root);
        let hover_now = self.hover_at(input.mouse);
        let d = &mut self.inner;
        let (hover_changed, identical, prev_m) = (
            hover_now != d.last_hover,
            d.last_root_hash == Some(root_hash),
            d.motion_states.len(),
        );
        if prev_m != 0 {
            let live: HashSet<_, BuildFastHasher> = d
                .arena
                .iter_alive()
                .map(|(_, n)| n.motion_key)
                .filter(|&k| k != 0)
                .collect();
            d.motion_states.retain(|k, _| live.contains(k));
        }
        if !had_msgs
            && !input.has_events()
            && !hover_changed
            && identical
            && prev_m == d.motion_states.len()
            && !self.has_active_motion()
            && self.inner.pending_force.is_empty()
            && forced.is_empty()
        {
            self.stats.skipped_frames += 1;
            let out = FrameStats {
                skipped: true,
                nodes: self.inner.arena.alive(),
                items: self.inner.scene.len(),
                ..Default::default()
            };
            self.record_flight(&out, started, marks);
            return out;
        }
        let d = &mut self.inner;
        d.last_root_hash = Some(root_hash);
        marks[0] = ts();
        let ((h0, m0), vp_rect) = (
            (d.layout_cache.hits, d.layout_cache.misses),
            Rect::new(0.0, 0.0, self.viewport.w, self.viewport.h),
        );

        d.new_rects.clear();
        d.new_order.clear();
        d.new_hashes.clear();
        d.new_info.clear();
        arrange_with_floating(d, root, vp_rect, flow_children);
        collect_info(&d.arena, root, &mut d.new_hashes, &mut d.new_info);

        if !d.motion_states.is_empty() || !d.motions_pending.is_empty() {
            let targets: Vec<_> = d
                .arena
                .iter_alive()
                .filter(|(_, n)| n.motion_key != 0)
                .filter_map(|(_, n)| d.new_rects.get(&n.id).map(|&r| (n.id, n.motion_key, r)))
                .collect();
            let pending = std::mem::take(&mut d.motions_pending);
            for (id, key, t) in targets {
                let vals = [t.x as f64, t.y as f64, t.w as f64, t.h as f64];
                let sp = d
                    .motion_states
                    .entry(key)
                    .or_insert_with(|| vals.map(|v| Spring::new(v, v)));
                if let Some((_, tmpl)) = pending.iter().find(|(k, _)| *k == key) {
                    for s in sp.iter_mut() {
                        (s.stiffness, s.damping) = (tmpl.stiffness, tmpl.damping);
                    }
                }
                for (s, v) in sp.iter_mut().zip(vals) {
                    s.target = v;
                    s.step_exact(1.0 / 60.0);
                }
                d.new_rects.insert(
                    id,
                    Rect::new(
                        sp[0].x as f32,
                        sp[1].x as f32,
                        sp[2].x.max(0.0) as f32,
                        sp[3].x.max(0.0) as f32,
                    ),
                );
            }
        }

        let mut damage = diff(&d.retained, &d.new_rects, &d.new_hashes);
        if theme_changed {
            self.renderer.clear = d.ext.theme.background;
            damage.add(vp_rect);
        }
        for id in forced.into_iter().chain(d.pending_force.drain(..)) {
            if let Some(&r) = d.new_rects.get(&id) {
                damage.add(r);
            }
            if let Some(&r) = d.retained.rects.get(&id) {
                damage.add(r);
            }
        }
        if hover_changed {
            if let Some(&r) = d.last_hover.and_then(|id| d.retained.rects.get(&id)) {
                damage.add(r);
            }
            let nh = Self::hover_in_order(input.mouse, &d.new_order, &d.new_rects, &d.new_info);
            if let Some(&r) = nh.and_then(|id| d.new_rects.get(&id)) {
                damage.add(r);
            }
            d.last_hover = hover_now.or(nh);
        } else {
            d.last_hover = hover_now;
        }

        let mut stats = FrameStats {
            nodes: d.arena.alive(),
            layout_hits: d.layout_cache.hits - h0,
            layout_misses: d.layout_cache.misses - m0,
            ..Default::default()
        };
        let track_ink = !self.renderer.fb.is_empty() && d.text_cache.system().is_some();
        if damage.is_empty() && (!track_ink || identical) {
            self.stats.paint_skipped_frames += 1;
            let out = FrameStats {
                items: d.scene.len(),
                ..stats
            };
            self.record_flight(&out, started, marks);
            return out;
        }

        marks[1] = ts();
        let content_vp = vp_rect.union(damage.bounds());
        d.scene.clear();
        build_scene_ex_vp(
            &d.arena,
            root,
            &d.new_rects,
            &mut d.interner,
            &mut d.text_cache,
            input.mouse,
            &mut d.scene,
            Some(&d.customs),
            content_vp,
        );
        if let Some(sys) = d.text_cache.system().filter(|_| track_ink) {
            d.ink_damage.update(&d.scene, &d.interner, sys, &mut damage);
            for r in &mut damage.rects {
                let (x, y) = (r.x.floor(), r.y.floor());
                *r =
                    Rect::new(x, y, r.right().ceil() - x, r.bottom().ceil() - y).intersect(vp_rect);
            }
        }
        (stats.damage_rects, stats.damage_area) = (damage.rects.len(), damage.bounds().area());

        batch_into(&d.scene, &mut d.batches);
        let sys = d.text_cache.system();
        if d.scale == 1.0 {
            d.last_damage.extend_from_slice(&damage.rects);
            marks[2] = ts();
            device.draw(&d.batches, &d.scene, &d.interner);
            marks[3] = ts();
            if let Some(sys) = sys.filter(|_| track_ink) {
                self.renderer
                    .render_with_ink(&d.scene, &d.interner, &damage, sys, &d.ink_damage);
            } else {
                self.renderer
                    .render_with_sys(&d.scene, &d.interner, &damage, sys);
            }
        } else {
            let s = d.scale;
            let phys = Rect::new(0.0, 0.0, self.renderer.w as f32, self.renderer.h as f32);
            for r in &mut damage.rects {
                let (x, y) = ((r.x * s).floor(), (r.y * s).floor());
                *r = Rect::new(
                    x,
                    y,
                    (r.right() * s).ceil() - x,
                    (r.bottom() * s).ceil() - y,
                )
                .intersect(phys);
            }
            damage.rects.retain(|r| !r.is_empty());
            d.last_damage.extend_from_slice(&damage.rects);
            scale_items_into(&d.scene, s, &mut d.scaled_scene);
            batch_into(&d.scaled_scene, &mut d.scaled_batches);
            marks[2] = ts();
            device.draw(&d.scaled_batches, &d.scaled_scene, &d.interner);
            marks[3] = ts();
            self.renderer
                .render_with_sys(&d.scaled_scene, &d.interner, &damage, sys);
        }

        std::mem::swap(&mut d.retained.rects, &mut d.new_rects);
        std::mem::swap(&mut d.retained.hashes, &mut d.new_hashes);
        std::mem::swap(&mut d.retained.info, &mut d.new_info);
        std::mem::swap(&mut d.retained.order, &mut d.new_order);
        d.hit_index_valid = input.mouse.is_some();
        if d.hit_index_valid {
            d.hit_index = SpatialIndex::build(&d.retained.rects, &d.retained.order);
        }

        self.stats.nodes_total += stats.nodes as u64;
        self.stats.items_total += d.scene.len() as u64;
        self.stats.batches_total += d.batches.len() as u64;
        self.stats.damage_rects_total += damage.rects.len() as u64;

        let out = FrameStats {
            items: d.scene.len(),
            batches: d.batches.len(),
            ..stats
        };
        self.record_flight(&out, started, marks);
        out
    }

    fn hover_at(&self, mouse: Option<Point>) -> Option<NodeId> {
        let (m, ret) = (mouse?, &self.inner.retained);
        if self.inner.hit_index_valid && ret.order.len() > 256 {
            return self
                .inner
                .hit_index
                .query(m, &ret.rects)
                .into_iter()
                .find(|id| ret.info.get(id).map(|(k, _)| *k) == Some(Kind::Button));
        }
        Self::hover_in_order(mouse, &ret.order, &ret.rects, &ret.info)
    }

    fn hover_in_order(
        mouse: Option<Point>,
        order: &[NodeId],
        rects: &FastMap<NodeId, Rect>,
        info: &FastMap<NodeId, (Kind, InternId)>,
    ) -> Option<NodeId> {
        let m = mouse?;
        order.iter().rev().copied().find(|id| {
            info.get(id).is_some_and(|(k, _)| *k == Kind::Button)
                && rects.get(id).is_some_and(|r| r.contains(m))
        })
    }

    /// All retained nodes containing `p`, topmost (latest paint order) first.
    pub fn hit_test(&self, p: Point) -> Vec<NodeId> {
        let d = &self.inner;
        if d.hit_index_valid {
            return d.hit_index.query(p, &d.retained.rects);
        }
        d.retained
            .order
            .iter()
            .rev()
            .copied()
            .filter(|id| d.retained.rects.get(id).is_some_and(|r| r.contains(p)))
            .collect()
    }
    /// Rectangle of the topmost node whose text is exactly `text`.
    pub fn find_rect(&self, text: &str) -> Option<Rect> {
        let d = &self.inner;
        d.retained
            .order
            .iter()
            .rev()
            .find(|id| {
                d.retained
                    .info
                    .get(id)
                    .is_some_and(|&(_, t)| d.interner.resolve(t) == text)
            })
            .and_then(|id| d.retained.rects.get(id).copied())
    }
    /// Text of every text item in the last scene, in paint order.
    pub fn scene_texts(&self) -> Vec<String> {
        self.inner
            .scene
            .iter()
            .filter_map(|i| match i {
                DisplayItem::Text(t) => Some(self.inner.interner.resolve(t.text).to_owned()),
                _ => None,
            })
            .collect()
    }

    /// Live accessibility tree data for this frame: built-in widgets get
    /// roles/labels from their kind+text; custom widgets override via
    /// `CustomWidget::accessibility`. Platform adapters (e.g.
    /// `to_accesskit_node`, feature `accesskit`) consume this list.
    pub fn accessibility_tree(&self) -> Vec<AccessNode> {
        fn walk(d: &AppInner, idx: usize, parent: Option<NodeId>, out: &mut Vec<AccessNode>) {
            let (node, mut np) = (d.arena.get(idx), parent);
            let id = node.id;
            if let Some(&rect) = d.retained.rects.get(&id) {
                let mapped = d
                    .access_info
                    .get(&id)
                    .map(|i| (i.role, i.label.clone()))
                    .or_else(|| {
                        let t = || d.interner.resolve(node.text).to_owned();
                        Some(match node.kind {
                            Kind::Button | Kind::Checkbox => (AccessRole::Button, t()),
                            Kind::Slider => (AccessRole::Slider, t()),
                            Kind::Progress => (
                                AccessRole::ProgressBar,
                                format!("{:.0}%", node.value.clamp(0.0, 1.0) * 100.0),
                            ),
                            Kind::TextInput => (AccessRole::TextInput, t()),
                            Kind::Label => (AccessRole::Text, t()),
                            _ => return None,
                        })
                    });
                if let Some((role, label)) = mapped {
                    let focusable = node.keyboard_button
                        || node.kind == Kind::TextInput
                        || (node.kind == Kind::Container && d.focusables.contains(&id))
                        || d.customs.get(&id).is_some_and(|w| w.focusable());
                    out.push(AccessNode {
                        id,
                        parent,
                        role,
                        label,
                        rect,
                        focused: d.focus == Some(id),
                        disabled: node.disabled,
                        focusable,
                    });
                    np = Some(id);
                }
            }
            for c in children(&d.arena, idx) {
                walk(d, c, np, out);
            }
        }
        let mut out = Vec::new();
        if self.inner.arena.alive() > 0 {
            walk(&self.inner, self.inner.last_root, None, &mut out);
        }
        out
    }

    /// Wire-ready snapshot of the whole arena tree for the patch protocol: every node with parent link, kind, resolved
    /// text, laid-out rect and style, in DFS order. Empty before the
    /// first frame.
    pub fn arena_snapshot(&self) -> Vec<NodeSnapshot> {
        fn walk(
            d: &AppInner,
            idx: usize,
            parent: Option<NodeId>,
            si: usize,
            out: &mut Vec<NodeSnapshot>,
        ) {
            let n = d.arena.get(idx);
            out.push(NodeSnapshot {
                id: n.id,
                parent,
                sibling_index: si,
                kind: n.kind,
                text: d.interner.resolve(n.text).to_owned(),
                rect: d.retained.rects.get(&n.id).copied().unwrap_or(Rect::EMPTY),
                style: n.style.clone(),
                value: n.value,
                checked: n.checked,
            });
            for (i, c) in children(&d.arena, idx).into_iter().enumerate() {
                walk(d, c, Some(n.id), i, out);
            }
        }
        let mut out = Vec::new();
        if self.inner.arena.alive() > 0 {
            walk(&self.inner, self.inner.last_root, None, 0, &mut out);
        }
        out
    }

    /// Indented inspector dump of the last frame's tree (kind, rect, text) —
    /// Floem-inspector-style debugging for tests and tooling.
    pub fn debug_tree(&self) -> String {
        if self.inner.arena.alive() == 0 {
            return "(no frame yet)".to_owned();
        }
        fn walk(d: &AppInner, idx: usize, depth: usize, out: &mut String) {
            let n = d.arena.get(idx);
            let short: String = d.interner.resolve(n.text).chars().take(28).collect();
            out.push_str(&format!(
                "{}{:?} {:?} {:?}\n",
                "  ".repeat(depth),
                n.kind,
                d.retained.rects.get(&n.id),
                short
            ));
            for c in children(&d.arena, idx) {
                walk(d, c, depth + 1, out);
            }
        }
        let mut s = String::new();
        walk(&self.inner, self.inner.last_root, 0, &mut s);
        s
    }
}

impl<M> Ui<'_, M> {
    /// This frame's raw input (pointer, keys, text). Lets widgets built
    /// outside this module, such as [`crate::kit`], react to keys.
    pub fn input(&self) -> &FrameInput {
        self.input
    }
}

/// Headless test harness (Masonry `TestHarness` pattern): drive a `Program`
/// with simulated input and assert on model, scene texts, accessibility
/// tree and pixels — no window involved.
pub struct TestHarness<P: Program> {
    /// The app under test.
    pub app: App<P>,
}
impl<P: Program> TestHarness<P> {
    fns! {
        /// A harness over a new app, with one idle frame already run.
        pub fn new(model: P::Model, viewport: Size) -> Self {
            let mut h = Self { app: App::new(model, viewport) };
            h.frame(&FrameInput::default());
            h
        }
        /// Runs one frame with `input`.
        pub fn frame(&mut self, input: &FrameInput) -> FrameStats { self.app.frame(input) }
        /// Clicks the centre of the topmost node showing `text`. Returns `false` if there is none.
        pub fn click_text(&mut self, text: &str) -> bool {
            let Some(r) = self.app.find_rect(text) else { return false; };
            self.click_at(Point::new(r.x + r.w / 2.0, r.y + r.h / 2.0));
            self.app.frame(&FrameInput::default());
            true
        }
        /// Presses at `p` (one frame with the click edge).
        pub fn click_at(&mut self, p: Point) { self.app.frame(&FrameInput { mouse: Some(p), click_edge: true, mouse_down: true, ..Default::default() }); }
        /// Press at `from`, move to `to` while held, then release — the
        /// gesture slider-style drags consume (kittest-style). Frame
        /// sequence mirrors the real runners: press carries the click
        /// edge, move frames carry `mouse_down` only.
        pub fn drag(&mut self, from: Point, to: Point) {
            self.click_at(from);
            self.app.frame(&FrameInput { mouse: Some(to), mouse_down: true, ..Default::default() });
            self.hover(to);
        }
        /// Move the pointer without pressing (hover state).
        pub fn hover(&mut self, p: Point) { self.app.frame(&FrameInput { mouse: Some(p), ..Default::default() }); }
        /// Types `s` into the focused field.
        pub fn type_text(&mut self, s: &str) { self.app.frame(&FrameInput { text: s.to_owned(), ..Default::default() }); }
        /// Presses one key.
        pub fn press(&mut self, key: KeyAction) { self.app.frame(&FrameInput { key: Some(key), ..Default::default() }); }
        /// Press `key` with Shift and/or the word modifier held.
        pub fn press_with(&mut self, key: KeyAction, mods: KeyMods) { self.app.frame(&FrameInput { key: Some(key), mods, ..Default::default() }); }
        /// Presses Backspace.
        pub fn backspace(&mut self) { self.app.frame(&FrameInput { backspace: true, ..Default::default() }); }
        /// Select all, copy, cut, undo or redo, as the platform shortcut would.
        pub fn command(&mut self, cmd: EditCommand) { self.app.frame(&FrameInput { command: Some(cmd), ..Default::default() }); }
        /// Pastes `s` into the focused field.
        pub fn paste(&mut self, s: &str) { self.app.frame(&FrameInput { paste: Some(s.to_owned()), ..Default::default() }); }
        /// Show an IME composition (empty string closes it).
        pub fn ime_preedit(&mut self, s: &str) { self.app.frame(&FrameInput { ime_composition: (!s.is_empty()).then(|| s.to_owned()), ..Default::default() }); }
        /// Commits IME text `s`.
        pub fn ime_commit(&mut self, s: &str) { self.app.frame(&FrameInput { ime_commit: Some(s.to_owned()), ..Default::default() }); }
        /// Text of every text item in the scene.
        pub fn texts(&self) -> Vec<String> { self.app.scene_texts() }
        /// kittest-style access to the live accessibility tree: find a node by
        /// role+label, click it by id, and snapshot the tree as text for
        /// assertions. (The external `kittest` crate targets wgpu/winit apps;
        /// this harness is the same ergonomics over IRUI's own tree.)
        pub fn access_nodes(&self) -> Vec<AccessNode> { self.app.accessibility_tree() }
        /// The access node with `role` and `label`, if any.
        pub fn find_access(&self, role: AccessRole, label: &str) -> Option<AccessNode> { self.access_nodes().into_iter().find(|n| n.role == role && n.label == label) }
        /// Every access node with `role` (count assertions, role queries
        /// without a known label).
        pub fn find_all_access(&self, role: AccessRole) -> Vec<AccessNode> { self.access_nodes().into_iter().filter(|n| n.role == role).collect() }
        /// The access node currently holding focus, if any.
        pub fn focused_access(&self) -> Option<AccessNode> { self.access_nodes().into_iter().find(|n| n.focused) }
        /// Layout debug tree (same rendering as `App::debug_tree`), for
        /// snapshot assertions over structure + rects.
        pub fn layout_snapshot(&self) -> String { self.app.debug_tree() }
        /// Clicks the access node with `role` and `label`. Returns `false` if not found or disabled.
        pub fn click_role(&mut self, role: AccessRole, label: &str) -> bool { self.find_access(role, label).is_some_and(|n| self.click_access(n.id)) }
    }
    /// Activates node `id` as assistive technology would. Returns `false` if not found or disabled.
    pub fn click_access(&mut self, id: NodeId) -> bool {
        match self.access_nodes().into_iter().find(|n| n.id == id) {
            Some(n) if n.disabled => return false,
            Some(n)
                if n.role == AccessRole::Button && !self.app.inner.customs.contains_key(&id) =>
            {
                self.app.frame(&FrameInput {
                    access_click: Some(id),
                    ..Default::default()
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
    /// Deterministic indented rendering of the accessibility tree
    /// (parent-link depth), suitable for snapshot assertions.
    pub fn a11y_snapshot(&self) -> String {
        let (nodes, mut s) = (self.access_nodes(), String::new());
        for n in &nodes {
            let (mut d, mut cur) = (0usize, n.parent);
            while let Some(pid) = cur {
                d += 1;
                cur = nodes.iter().find(|m| m.id == pid).and_then(|m| m.parent);
            }
            s.push_str(&format!("{}{:?} {:?}", "  ".repeat(d), n.role, n.label));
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

/// Give the root the theme background (unless the view set one), then hang
/// this frame's floating subtrees off the root, after its other children, so
/// every tree walk (hashing, painting, accessibility) sees them on top.
/// Returns the root's last in-flow child and in-flow child count, which
/// layout needs to lay the floating part out separately.
fn attach_floating(d: &mut AppInner, root: usize) -> (Option<usize>, u32) {
    let bg = d.ext.theme.background;
    let r = d.arena.get_mut(root);
    if r.style.bg.is_none() && bg != Theme::dark().background {
        r.style.bg = Some(bg);
    }
    let flow = (r.last_child, r.child_count);
    d.floating_ids.clear();
    for &(idx, _) in &d.ext.floating {
        d.floating_ids.push(d.arena.get(idx).id);
        if let Some(l) = d.arena.get(root).last_child {
            d.arena.get_mut(l).next_sibling = Some(idx);
        } else {
            d.arena.get_mut(root).first_child = Some(idx);
        }
        let r = d.arena.get_mut(root);
        r.last_child = Some(idx);
        r.child_count += 1;
    }
    flow
}

/// Lay out the in-flow tree, then each floating subtree at its requested
/// position, sized to its content and shifted to stay inside the viewport.
fn arrange_with_floating(
    d: &mut AppInner,
    root: usize,
    vp: Rect,
    (flow_last, flow_count): (Option<usize>, u32),
) {
    let full = {
        let r = d.arena.get(root);
        (r.first_child, r.last_child, r.child_count)
    };
    if !d.ext.floating.is_empty() {
        // Detach the floating tail so the layout solver only sees flow.
        let r = d.arena.get_mut(root);
        (r.last_child, r.child_count) = (flow_last, flow_count);
        match flow_last {
            Some(l) => d.arena.get_mut(l).next_sibling = None,
            None => d.arena.get_mut(root).first_child = None,
        }
    }
    irui_layout::arrange(
        &d.arena,
        &d.interner,
        &mut d.text_cache,
        &mut d.layout_cache,
        root,
        vp,
        &mut d.new_rects,
        &mut d.new_order,
        Some(&d.customs),
    );
    if d.ext.floating.is_empty() {
        d.ext.prev_floating.clear();
        return;
    }
    let mut placed = Vec::with_capacity(d.ext.floating.len());
    for &(idx, at) in &d.ext.floating {
        let size = measure_ex(
            &d.arena,
            &d.interner,
            &mut d.text_cache,
            &mut d.layout_cache,
            idx,
            Size::new(vp.w, vp.h),
            Some(&d.customs),
        );
        let (w, h) = (size.w.min(vp.w), size.h.min(vp.h));
        let x = at.x.min(vp.right() - w).max(vp.x);
        let y = at.y.min(vp.bottom() - h).max(vp.y);
        let rect = Rect::new(x, y, w, h);
        irui_layout::arrange(
            &d.arena,
            &d.interner,
            &mut d.text_cache,
            &mut d.layout_cache,
            idx,
            rect,
            &mut d.new_rects,
            &mut d.new_order,
            Some(&d.customs),
        );
        placed.push(rect);
    }
    d.ext.prev_floating = placed;
    // Re-attach for painting, hit testing and accessibility.
    let r = d.arena.get_mut(root);
    (r.first_child, r.last_child, r.child_count) = full;
    if let (Some(l), Some(&(first, _))) = (flow_last, d.ext.floating.first()) {
        d.arena.get_mut(l).next_sibling = Some(first);
    }
}

fn collect_info(
    arena: &Arena<Node>,
    idx: usize,
    hashes: &mut FastMap<NodeId, u64>,
    info: &mut FastMap<NodeId, (Kind, InternId)>,
) {
    let n = arena.get(idx);
    hashes.insert(n.id, n.own_hash);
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

    #[test]
    fn scene_rebuilds_after_damage_viewport_shrinks() {
        struct Swatches;
        impl Program for Swatches {
            type Model = [Color; 2];
            type Msg = ();
            fn update(_: &mut Self::Model, _: ()) -> Task<Self::Msg> {
                Task::none()
            }
            fn view(c: &mut Self::Model, ui: &mut Ui<'_, ()>) {
                let s = Style::default().size(20.0, 16.0);
                ui.column(s.clone().bg(c[0]), |_| {});
                ui.spacer(Style::default().height(120.0));
                ui.column(s.bg(c[1]), |_| {});
            }
        }
        let ov = Color::from_hex(0x293af1);
        let has = |a: &App<Swatches>| {
            a.scene()
                .iter()
                .any(|i| matches!(i, DisplayItem::Rect { color, .. } if *color == ov))
        };
        let (inp, mut app) = (
            FrameInput::default(),
            App::<Swatches>::new([Color::WHITE, Color::WHITE], Size::new(100.0, 80.0)),
        );
        app.frame(&inp);
        app.model[1] = ov;
        app.frame(&inp);
        assert!(has(&app));
        app.model[0] = Color::BLACK;
        app.frame(&inp);
        assert!(!has(&app));
    }

    #[test]
    fn app_wake_deadline_can_be_cancelled() {
        struct Empty;
        impl Program for Empty {
            type Model = ();
            type Msg = ();
            fn update(_: &mut (), _: ()) -> Task<Self::Msg> {
                Task::none()
            }
            fn view(_: &mut (), _: &mut Ui<'_, ()>) {}
        }
        let (mut app, inp) = (
            App::<Empty>::new((), Size::new(4.0, 4.0)),
            FrameInput::default(),
        );
        assert_eq!(app.wake_deadline(), None);
        app.wake_in(Duration::from_secs(3600));
        let dl = app.wake_deadline().unwrap();
        app.frame(&inp);
        assert_eq!(app.wake_deadline(), Some(dl));
        app.cancel_wake();
        assert_eq!(app.wake_deadline(), None);
        app.wake_in(Duration::ZERO);
        assert!(app.wake_deadline().is_some());
        app.frame(&inp);
        assert_eq!(app.wake_deadline(), None);
    }

    #[test]
    fn hidpi_scale_draws_physical_pixels_but_lays_out_logical() {
        struct Swatch;
        impl Program for Swatch {
            type Model = u32;
            type Msg = ();
            fn update(_: &mut u32, _: ()) -> Task<()> {
                Task::none()
            }
            fn view(n: &mut u32, ui: &mut Ui<'_, ()>) {
                let s = Style::default()
                    .size(20.0, 10.0)
                    .bg(Color::from_hex(0xff0000));
                ui.column(s, |_| {});
                if ui.button("Tap") {
                    *n += 1;
                }
            }
        }
        let mut app = App::<Swatch>::new(0, Size::new(100.0, 60.0));
        assert_eq!(app.scale_factor(), 1.0);
        app.set_scale_factor(2.0);
        assert_eq!(app.scale_factor(), 2.0);
        assert_eq!((app.renderer.w, app.renderer.h), (200, 120));
        app.frame(&FrameInput::default());
        // Layout, scene and hit testing stay logical.
        assert_eq!(app.viewport, Size::new(100.0, 60.0));
        let swatch = app.scene().iter().find_map(|i| match i {
            DisplayItem::Rect { rect, color, .. } if *color == Color::from_hex(0xff0000) => {
                Some(*rect)
            }
            _ => None,
        });
        assert_eq!(swatch.map(|r| (r.w, r.h)), Some((20.0, 10.0)));
        // The framebuffer is painted at 2x: the 20x10 swatch covers 40x20 pixels.
        let red = Color::from_hex(0xff0000);
        let r = swatch.unwrap();
        let (px, py) = ((r.x * 2.0) as u32, (r.y * 2.0) as u32);
        assert_eq!(app.renderer.pixel(px + 39, py + 19), red);
        assert_ne!(app.renderer.pixel(px + 41, py + 19), red);
        assert!(app
            .last_damage_rects()
            .iter()
            .all(|d| d.right() <= 200.0 && d.bottom() <= 120.0));
        assert!(app.last_damage_rects().iter().any(|d| d.w > 100.0));
        // Clicks arrive in logical pixels.
        let b = app.find_rect("Tap").unwrap();
        let at = Point::new(b.x + b.w / 2.0, b.y + b.h / 2.0);
        for f in [
            FrameInput {
                mouse: Some(at),
                click_edge: true,
                mouse_down: true,
                ..Default::default()
            },
            FrameInput {
                mouse: Some(at),
                ..Default::default()
            },
        ] {
            app.frame(&f);
        }
        assert_eq!(app.model, 1);
        // Invalid scales fall back to 1.0.
        for bad in [0.0, -1.0, f32::NAN] {
            app.set_scale_factor(bad);
            assert_eq!((app.scale_factor(), app.renderer.w), (1.0, 100));
        }
    }

    #[test]
    fn click_schedules_one_settle_frame_so_the_window_shows_the_result() {
        struct Counter;
        impl Program for Counter {
            type Model = i32;
            type Msg = ();
            fn update(_: &mut i32, _: ()) -> Task<()> {
                Task::none()
            }
            fn view(n: &mut i32, ui: &mut Ui<'_, ()>) {
                ui.label(&format!("Clicked {n} times"));
                if ui.button("Click me") {
                    *n += 1;
                }
            }
        }
        let mut app = App::<Counter>::new(0, Size::new(200.0, 80.0));
        app.frame(&FrameInput::default());
        assert_eq!(app.wake_deadline(), None);
        let b = app.find_rect("Click me").unwrap();
        let at = Some(Point::new(b.x + 4.0, b.y + 4.0));
        // A press and release in one frame, as a fast click arrives.
        app.frame(&FrameInput {
            mouse: at,
            click_edge: true,
            ..Default::default()
        });
        // The label was built before the click handler ran...
        assert!(app.scene_texts().iter().any(|t| t == "Clicked 0 times"));
        // ...so the app asks the host for one more frame right away.
        assert!(app.wake_deadline().is_some_and(|t| t <= Instant::now()));
        app.frame(&FrameInput {
            mouse: at,
            ..Default::default()
        });
        assert!(app.scene_texts().iter().any(|t| t == "Clicked 1 times"));
        // Then it goes idle: holding the pointer still asks for nothing.
        assert_eq!(app.wake_deadline(), None);
        app.frame(&FrameInput {
            mouse: at,
            mouse_down: true,
            ..Default::default()
        });
        assert_eq!(app.wake_deadline(), None);
    }

    #[cfg(feature = "grapheme")]
    #[test]
    fn single_line_backspace_pops_whole_grapheme_cluster() {
        struct Field;
        impl Program for Field {
            type Model = String;
            type Msg = ();
            fn update(_: &mut String, _: ()) -> Task<Self::Msg> {
                Task::none()
            }
            fn view(m: &mut String, ui: &mut Ui<'_, ()>) {
                ui.text_input(m, "placeholder", Style::default());
            }
        }
        let bs = FrameInput {
            backspace: true,
            ..Default::default()
        };
        let mut h = TestHarness::<Field>::new("e\u{301}x".into(), Size::new(200.0, 40.0));
        for exp in ["e\u{301}", "", ""] {
            h.frame(&bs);
            assert_eq!(h.app.model, exp);
        }
    }
}
