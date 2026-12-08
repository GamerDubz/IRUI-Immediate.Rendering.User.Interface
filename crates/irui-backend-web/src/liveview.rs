//! LiveView consumer side (trigger-based slice): a session that
//! decodes wire patches, applies them to its node map, and projects
//! the arena tree to HTML — the remote-UI loop `diff → encode →
//! apply → DOM`. Transport (WebSocket, real DOM APIs) belongs to the
//! embedding app; this module is the transport-agnostic projection a
//! browser shell or test double drives.

use alloc::collections::BTreeMap;
use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;
use core::fmt::Write as _;
use irui_core::core::{Point, Style};
use irui_core::tree::{Kind, NodeSnapshot};

use crate::{apply, DecodeError, Patch};
use core::fmt;

/// Sequence/decode failures from applying a patch to a session.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LiveViewError {
    Decode(DecodeError),
    /// Sequenced patch arrived out of order (gap or replay); state
    /// was left untouched.
    SequenceMismatch {
        expected: u64,
        got: u64,
    },
}

impl fmt::Display for LiveViewError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            LiveViewError::Decode(e) => write!(f, "decode failed: {e}"),
            LiveViewError::SequenceMismatch { expected, got } => {
                write!(f, "patch sequence mismatch: expected {expected}, got {got}")
            }
        }
    }
}

impl From<DecodeError> for LiveViewError {
    fn from(e: DecodeError) -> Self {
        LiveViewError::Decode(e)
    }
}

/// Stateful LiveView session: owns the consumer-side node map and the
/// next expected patch sequence number.
#[derive(Debug, Default)]
pub struct LiveView {
    state: BTreeMap<u64, NodeSnapshot>,
    expected_seq: Option<u64>,
}

impl LiveView {
    pub fn new() -> Self {
        Self::default()
    }

    /// The next sequence number this session will accept, once a
    /// sequenced patch has established the baseline.
    pub fn expected_sequence(&self) -> Option<u64> {
        self.expected_seq
    }

    /// Decode one wire patch and apply it; returns the change count
    /// (removes + upserts). Decode and sequence failures leave the
    /// state untouched.
    pub fn apply_wire(&mut self, bytes: &[u8]) -> Result<usize, LiveViewError> {
        let patch = Patch::decode(bytes)?;
        self.apply_patch(&patch)
    }

    /// Apply a decoded patch. Sequenced patches must arrive in order
    /// (first one sets the baseline); unsequenced (v1) patches always
    /// apply and do not affect sequencing.
    pub fn apply_patch(&mut self, patch: &Patch) -> Result<usize, LiveViewError> {
        if let Some(seq) = patch.seq {
            if let Some(expected) = self.expected_seq {
                if seq != expected {
                    return Err(LiveViewError::SequenceMismatch { expected, got: seq });
                }
            }
            self.expected_seq = Some(seq.wrapping_add(1));
        }
        let changes = patch.removes.len() + patch.upserts.len();
        apply(&mut self.state, patch);
        Ok(changes)
    }

    pub fn state(&self) -> &BTreeMap<u64, NodeSnapshot> {
        &self.state
    }

    /// Project the current tree to an HTML string.
    pub fn html(&self) -> String {
        project(&self.state)
    }
}

fn tag_for(kind: Kind) -> &'static str {
    match kind {
        Kind::Container | Kind::Custom => "div",
        Kind::Label => "span",
        Kind::Button => "button",
        Kind::TextInput | Kind::Checkbox | Kind::Slider => "input",
        Kind::Progress => "progress",
        Kind::Image => "img",
    }
}

fn is_void(tag: &str) -> bool {
    matches!(tag, "input" | "img")
}

fn escape_html(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for ch in text.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            _ => out.push(ch),
        }
    }
    out
}

fn hex_color(c: irui_core::core::Color) -> String {
    format!("#{:02x}{:02x}{:02x}", c.r, c.g, c.b)
}

fn style_attr(node: &NodeSnapshot, origin: Point) -> String {
    let r = &node.rect;
    let mut style = format!(
        "position:absolute;left:{}px;top:{}px;width:{}px;height:{}px",
        r.x - origin.x,
        r.y - origin.y,
        r.w,
        r.h
    );
    if let Some(bg) = node.style.bg {
        let _ = write!(style, ";background:{}", hex_color(bg));
    }
    if node.style.fg != Style::default().fg {
        let _ = write!(style, ";color:{}", hex_color(node.style.fg));
    }
    style
}

fn attrs_for(node: &NodeSnapshot, origin: Point) -> String {
    let mut attrs = format!(
        " data-irui-id=\"{}\" style=\"{}\"",
        node.id,
        style_attr(node, origin)
    );
    match node.kind {
        Kind::TextInput => {
            let _ = write!(
                attrs,
                " type=\"text\" value=\"{}\"",
                escape_html(&node.text)
            );
        }
        Kind::Checkbox => {
            attrs.push_str(" type=\"checkbox\"");
            if node.checked {
                attrs.push_str(" checked");
            }
        }
        Kind::Slider => {
            let _ = write!(
                attrs,
                " type=\"range\" min=\"0\" max=\"100\" value=\"{}\"",
                (node.value.clamp(0.0, 1.0) * 100.0) as i32
            );
        }
        Kind::Progress => {
            let _ = write!(
                attrs,
                " max=\"100\" value=\"{}\"",
                (node.value.clamp(0.0, 1.0) * 100.0) as i32
            );
        }
        Kind::Image => {
            let _ = write!(attrs, " src=\"{}\"", escape_html(&node.text));
        }
        _ => {}
    }
    attrs
}

/// Project a node map to HTML: siblings ordered by `sibling_index`,
/// orphans (parent missing from the map) render as roots. Nested offsets
/// are relative to each parent's arena origin. The decimal `data-irui-id`
/// attribute carries the node's full 64-bit ID for client events.
pub fn project(state: &BTreeMap<u64, NodeSnapshot>) -> String {
    let mut children: BTreeMap<Option<u64>, Vec<&NodeSnapshot>> = BTreeMap::new();
    for node in state.values() {
        let parent = node.parent.filter(|id| state.contains_key(id));
        children.entry(parent).or_default().push(node);
    }
    for siblings in children.values_mut() {
        siblings.sort_by_key(|n| n.sibling_index);
    }
    let mut html = String::new();
    if let Some(roots) = children.get(&None) {
        for root in roots {
            render_node(root, &children, Point::new(0.0, 0.0), 0, &mut html);
        }
    }
    html
}

fn render_node(
    node: &NodeSnapshot,
    children: &BTreeMap<Option<u64>, Vec<&NodeSnapshot>>,
    origin: Point,
    depth: usize,
    html: &mut String,
) {
    if depth > 256 {
        return; // defensive: cyclic parent links cannot recurse forever
    }
    let tag = tag_for(node.kind);
    let _ = write!(html, "<{tag}{}>", attrs_for(node, origin));
    if is_void(tag) {
        return;
    }
    html.push_str(&escape_html(&node.text));
    if let Some(kids) = children.get(&Some(node.id)) {
        let origin = Point::new(node.rect.x, node.rect.y);
        for kid in kids {
            render_node(kid, children, origin, depth + 1, html);
        }
    }
    let _ = write!(html, "</{tag}>");
}

/// Discrete keys a client can send (mirrors core `KeyAction` plus
/// Backspace, which core carries as a separate frame flag).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ClientKey {
    Left,
    Right,
    Home,
    End,
    Delete,
    Backspace,
    Enter,
    Tab,
    BackTab,
    Space,
    PageUp,
    PageDown,
}

impl From<irui_core::core::KeyAction> for ClientKey {
    fn from(key: irui_core::core::KeyAction) -> Self {
        match key {
            irui_core::core::KeyAction::Left => ClientKey::Left,
            irui_core::core::KeyAction::Right => ClientKey::Right,
            irui_core::core::KeyAction::Home => ClientKey::Home,
            irui_core::core::KeyAction::End => ClientKey::End,
            irui_core::core::KeyAction::Delete => ClientKey::Delete,
            irui_core::core::KeyAction::Tab => ClientKey::Tab,
            irui_core::core::KeyAction::BackTab => ClientKey::BackTab,
            irui_core::core::KeyAction::Enter => ClientKey::Enter,
            irui_core::core::KeyAction::Space => ClientKey::Space,
            irui_core::core::KeyAction::PageUp => ClientKey::PageUp,
            irui_core::core::KeyAction::PageDown => ClientKey::PageDown,
        }
    }
}

/// One client → server LiveView event, addressed by node id where
/// applicable. Text inputs carry the full field value (matching the
/// bound-value model of the native hosts), not per-keystroke deltas.
#[derive(Debug, Clone, PartialEq)]
pub enum ClientEvent {
    Click { id: u64 },
    Input { id: u64, value: String },
    Toggle { id: u64, checked: bool },
    Slider { id: u64, value: f64 },
    Key { node: Option<u64>, key: ClientKey },
}

impl ClientEvent {
    /// The addressed node id, if any.
    pub fn node_id(&self) -> Option<u64> {
        match self {
            ClientEvent::Click { id }
            | ClientEvent::Input { id, .. }
            | ClientEvent::Toggle { id, .. }
            | ClientEvent::Slider { id, .. } => Some(*id),
            ClientEvent::Key { node, .. } => *node,
        }
    }
}

const EVENT_MAGIC: &[u8; 4] = b"IRUE";
pub const EVENT_WIRE_VERSION: u8 = 1;

fn key_to_wire(key: ClientKey) -> u8 {
    match key {
        ClientKey::Left => 0,
        ClientKey::Right => 1,
        ClientKey::Home => 2,
        ClientKey::End => 3,
        ClientKey::Delete => 4,
        ClientKey::Backspace => 5,
        ClientKey::Enter => 6,
        ClientKey::Tab => 7,
        ClientKey::BackTab => 8,
        ClientKey::Space => 9,
        ClientKey::PageUp => 10,
        ClientKey::PageDown => 11,
    }
}

fn key_from_wire(b: u8) -> Result<ClientKey, DecodeError> {
    Ok(match b {
        0 => ClientKey::Left,
        1 => ClientKey::Right,
        2 => ClientKey::Home,
        3 => ClientKey::End,
        4 => ClientKey::Delete,
        5 => ClientKey::Backspace,
        6 => ClientKey::Enter,
        7 => ClientKey::Tab,
        8 => ClientKey::BackTab,
        9 => ClientKey::Space,
        10 => ClientKey::PageUp,
        11 => ClientKey::PageDown,
        _ => return Err(DecodeError::InvalidData("unknown key code")),
    })
}

/// Encode client events: magic `IRUE` | version u8 | count uvarint |
/// per event: tag u8 + payload (id u64 LE | text uvarint+bytes | bool
/// u8 | value f64 LE | key: node tag u8 + id u64? + key code u8).
pub fn encode_events(events: &[ClientEvent]) -> Vec<u8> {
    let mut out = Vec::new();
    out.extend_from_slice(EVENT_MAGIC);
    out.push(EVENT_WIRE_VERSION);
    crate::put_uvarint(&mut out, events.len() as u64);
    for event in events {
        match event {
            ClientEvent::Click { id } => {
                out.push(0);
                out.extend_from_slice(&id.to_le_bytes());
            }
            ClientEvent::Input { id, value } => {
                out.push(1);
                out.extend_from_slice(&id.to_le_bytes());
                crate::put_uvarint(&mut out, value.len() as u64);
                out.extend_from_slice(value.as_bytes());
            }
            ClientEvent::Toggle { id, checked } => {
                out.push(2);
                out.extend_from_slice(&id.to_le_bytes());
                out.push(u8::from(*checked));
            }
            ClientEvent::Slider { id, value } => {
                out.push(3);
                out.extend_from_slice(&id.to_le_bytes());
                out.extend_from_slice(&value.to_le_bytes());
            }
            ClientEvent::Key { node, key } => {
                out.push(4);
                match node {
                    Some(id) => {
                        out.push(1);
                        out.extend_from_slice(&id.to_le_bytes());
                    }
                    None => out.push(0),
                }
                out.push(key_to_wire(*key));
            }
        }
    }
    out
}

/// Decode client events; unknown tags/codes and trailing bytes are
/// errors, never guesses.
pub fn decode_events(bytes: &[u8]) -> Result<Vec<ClientEvent>, DecodeError> {
    let mut c = crate::Cursor { bytes, pos: 0 };
    if c.bytes(4)? != EVENT_MAGIC.as_slice() {
        return Err(DecodeError::BadMagic);
    }
    let version = c.byte()?;
    if version != EVENT_WIRE_VERSION {
        return Err(DecodeError::UnsupportedVersion(version));
    }
    let mut events = Vec::new();
    for _ in 0..c.uvarint()? {
        let event = match c.byte()? {
            0 => ClientEvent::Click { id: c.u64()? },
            1 => {
                let id = c.u64()?;
                let len = usize::try_from(c.uvarint()?).map_err(|_| DecodeError::Truncated)?;
                let value = String::from_utf8(c.bytes(len)?.to_vec())
                    .map_err(|_| DecodeError::InvalidUtf8)?;
                ClientEvent::Input { id, value }
            }
            2 => {
                let id = c.u64()?;
                let checked = match c.byte()? {
                    0 => false,
                    1 => true,
                    _ => return Err(DecodeError::InvalidData("bad checked tag")),
                };
                ClientEvent::Toggle { id, checked }
            }
            3 => {
                let id = c.u64()?;
                let value = f64::from_bits(c.u64()?);
                ClientEvent::Slider { id, value }
            }
            4 => {
                let node = match c.byte()? {
                    0 => None,
                    1 => Some(c.u64()?),
                    _ => return Err(DecodeError::InvalidData("bad node tag")),
                };
                ClientEvent::Key {
                    node,
                    key: key_from_wire(c.byte()?)?,
                }
            }
            _ => return Err(DecodeError::InvalidData("unknown event tag")),
        };
        events.push(event);
    }
    if c.pos != bytes.len() {
        return Err(DecodeError::InvalidData("trailing bytes"));
    }
    Ok(events)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{diff, to_state};
    use alloc::borrow::ToOwned;
    use alloc::vec;
    use irui_core::core::{Rect, Style};

    fn snap(id: u64, parent: Option<u64>, kind: Kind, text: &str, rect: Rect) -> NodeSnapshot {
        NodeSnapshot {
            id,
            parent,
            sibling_index: 0,
            kind,
            text: text.to_owned(),
            rect,
            style: Style::default(),
            value: 0.0,
            checked: false,
        }
    }

    #[test]
    fn wire_round_trip_projects_updated_html() {
        let old = vec![
            snap(
                1,
                None,
                Kind::Container,
                "",
                Rect::new(0.0, 0.0, 300.0, 100.0),
            ),
            snap(
                2,
                Some(1),
                Kind::Button,
                "old",
                Rect::new(8.0, 8.0, 60.0, 24.0),
            ),
        ];
        let mut view = LiveView::new();
        view.apply_patch(&diff(&[], &old, (300.0, 100.0))).unwrap();
        assert!(view.html().contains(">old</button>"), "{}", view.html());

        let mut new = old.clone();
        new[1].text = "new".into();
        new.push(snap(
            3,
            Some(1),
            Kind::Label,
            "added",
            Rect::new(8.0, 40.0, 60.0, 16.0),
        ));
        let wire = diff(&old, &new, (300.0, 100.0)).encode();
        assert_eq!(view.apply_wire(&wire).unwrap(), 2);
        let html = view.html();
        assert!(html.contains(">new</button>"), "{html}");
        assert!(html.contains(">added</span>"), "{html}");
        assert!(!html.contains("old"), "stale text gone: {html}");
    }

    #[test]
    fn hostile_text_is_escaped_in_text_and_attributes() {
        let mut node = snap(
            1,
            None,
            Kind::TextInput,
            "\"><script>alert(1)</script>",
            Rect::new(0.0, 0.0, 100.0, 20.0),
        );
        node.style = Style::default();
        let mut view = LiveView::new();
        view.apply_patch(&Patch {
            seq: None,
            viewport: None,
            damage: Vec::new(),
            removes: Vec::new(),
            upserts: vec![node],
        })
        .unwrap();
        let html = view.html();
        assert!(!html.contains("<script>"), "unescaped tag leaked: {html}");
        assert!(
            html.contains("&lt;script&gt;"),
            "escaped form present: {html}"
        );
        assert!(
            html.contains("&quot;"),
            "quote escaped in attribute: {html}"
        );
    }

    #[test]
    fn kind_attributes_and_sibling_order_project() {
        let mut checkbox = snap(
            2,
            Some(1),
            Kind::Checkbox,
            "",
            Rect::new(0.0, 0.0, 20.0, 20.0),
        );
        checkbox.checked = true;
        checkbox.sibling_index = 1;
        let mut slider = snap(
            3,
            Some(1),
            Kind::Slider,
            "",
            Rect::new(0.0, 30.0, 100.0, 20.0),
        );
        slider.value = 0.42;
        slider.sibling_index = 0;
        let state = to_state(&[
            snap(
                1,
                None,
                Kind::Container,
                "",
                Rect::new(0.0, 0.0, 300.0, 100.0),
            ),
            checkbox,
            slider,
        ]);
        let html = project(&state);
        let slider_at = html.find("type=\"range\"").expect("slider input");
        let check_at = html.find("checked").expect("checked attribute");
        assert!(
            slider_at < check_at,
            "sibling_index order respected: {html}"
        );
        assert!(
            html.contains("value=\"42\""),
            "slider value scaled to 0..100: {html}"
        );
        assert!(
            html.contains("left:0px"),
            "absolute positioning emitted: {html}"
        );
    }

    #[test]
    fn projects_nested_rectangles_relative_to_the_parent_origin() {
        let state = to_state(&[
            snap(
                1,
                None,
                Kind::Container,
                "",
                Rect::new(20.0, 35.0, 200.0, 120.0),
            ),
            snap(
                2,
                Some(1),
                Kind::Container,
                "",
                Rect::new(30.0, 47.0, 100.0, 60.0),
            ),
            snap(
                3,
                Some(2),
                Kind::Label,
                "label",
                Rect::new(35.0, 51.0, 75.0, 20.0),
            ),
            snap(
                4,
                Some(5),
                Kind::Label,
                "orphan",
                Rect::new(11.0, 23.0, 75.0, 20.0),
            ),
        ]);
        let html = project(&state);
        for position in [
            "left:20px;top:35px",
            "left:10px;top:12px",
            "left:5px;top:4px",
            "left:11px;top:23px",
        ] {
            assert!(html.contains(position), "{html}");
        }
    }

    #[test]
    fn projected_nodes_expose_their_full_event_id() {
        let node = snap(
            u64::MAX,
            None,
            Kind::Button,
            "click",
            Rect::new(0.0, 0.0, 10.0, 10.0),
        );
        let html = project(&to_state(&[node]));
        assert!(
            html.contains("data-irui-id=\"18446744073709551615\""),
            "{html}"
        );
    }

    #[test]
    fn sequenced_patches_enforce_order_and_reject_gaps_and_replays() {
        let mut view = LiveView::new();
        let seed = vec![snap(
            1,
            None,
            Kind::Label,
            "s0",
            Rect::new(0.0, 0.0, 10.0, 10.0),
        )];
        let frame = |text: &str, seq: u64| {
            let mut next = seed.clone();
            next[0].text = text.into();
            diff(&seed, &next, (100.0, 100.0)).with_seq(seq)
        };
        // First sequenced patch sets the baseline.
        view.apply_patch(&frame("s5", 5)).unwrap();
        assert_eq!(view.expected_sequence(), Some(6));
        assert!(view.html().contains("s5"));

        // Gap: 7 before 6 — rejected, state untouched.
        let before = view.html();
        assert_eq!(
            view.apply_patch(&frame("s7", 7)),
            Err(LiveViewError::SequenceMismatch {
                expected: 6,
                got: 7
            })
        );
        assert_eq!(view.html(), before);
        assert_eq!(view.expected_sequence(), Some(6));

        // In-order applies; replay of the same seq is rejected.
        view.apply_patch(&frame("s6", 6)).unwrap();
        assert_eq!(
            view.apply_patch(&frame("s6-again", 6)),
            Err(LiveViewError::SequenceMismatch {
                expected: 7,
                got: 6
            })
        );
        assert!(view.html().contains("s6"));

        // Wire path honours the same sequencing.
        let wire = frame("s7", 7).encode();
        view.apply_wire(&wire).unwrap();
        assert!(view.html().contains("s7"));
        assert!(
            view.apply_wire(&wire).is_err(),
            "replayed wire patch rejected"
        );
    }

    #[test]
    fn client_events_round_trip_all_variants() {
        use irui_core::core::KeyAction;

        assert_eq!(ClientKey::from(KeyAction::PageUp), ClientKey::PageUp);
        assert_eq!(ClientKey::from(KeyAction::PageDown), ClientKey::PageDown);
        let events = vec![
            ClientEvent::Click { id: 7 },
            ClientEvent::Input {
                id: 8,
                value: "héllo 🌍".into(),
            },
            ClientEvent::Toggle {
                id: 9,
                checked: true,
            },
            ClientEvent::Slider {
                id: 10,
                value: 0.42,
            },
            ClientEvent::Key {
                node: Some(8),
                key: ClientKey::Left,
            },
            ClientEvent::Key {
                node: None,
                key: ClientKey::Backspace,
            },
            ClientEvent::Key {
                node: Some(8),
                key: ClientKey::PageUp,
            },
            ClientEvent::Key {
                node: Some(8),
                key: ClientKey::PageDown,
            },
        ];
        let wire = encode_events(&events);
        assert_eq!(decode_events(&wire).unwrap(), events);
        assert_eq!(events[0].node_id(), Some(7));
        assert_eq!(events[5].node_id(), None);
        assert_eq!(decode_events(&encode_events(&[])).unwrap(), Vec::new());
    }

    #[test]
    fn client_event_decode_rejects_garbage() {
        assert!(decode_events(b"nope").is_err());
        assert!(decode_events(b"IRUE\x02\x00").is_err(), "future version");
        let mut wire = encode_events(&[ClientEvent::Click { id: 1 }]);
        wire.truncate(wire.len() - 2);
        assert!(decode_events(&wire).is_err(), "truncated event");
        // Unknown tag byte.
        let mut bad = encode_events(&[ClientEvent::Click { id: 1 }]);
        bad[6] = 99;
        assert!(decode_events(&bad).is_err(), "unknown tag");
        // Unknown key code.
        let mut bad_key = encode_events(&[ClientEvent::Key {
            node: None,
            key: ClientKey::Enter,
        }]);
        let last = bad_key.len() - 1;
        bad_key[last] = 42;
        assert!(decode_events(&bad_key).is_err(), "unknown key code");
    }

    #[test]
    fn garbage_wire_rejected_state_untouched() {
        let mut view = LiveView::new();
        let seed = vec![snap(
            1,
            None,
            Kind::Label,
            "s",
            Rect::new(0.0, 0.0, 10.0, 10.0),
        )];
        view.apply_patch(&diff(&[], &seed, (100.0, 100.0))).unwrap();
        let before = view.html();
        assert!(view.apply_wire(b"garbage").is_err());
        assert_eq!(view.html(), before);
    }
}
