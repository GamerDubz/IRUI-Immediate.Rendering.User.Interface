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
use irui_core::core::Style;
use irui_core::tree::{Kind, NodeSnapshot};

use crate::{apply, DecodeError, Patch};

/// Stateful LiveView session: owns the consumer-side node map.
#[derive(Debug, Default)]
pub struct LiveView {
    state: BTreeMap<u64, NodeSnapshot>,
}

impl LiveView {
    pub fn new() -> Self {
        Self::default()
    }

    /// Decode one wire patch and apply it; returns the change count
    /// (removes + upserts). Decode failures leave the state untouched.
    pub fn apply_wire(&mut self, bytes: &[u8]) -> Result<usize, DecodeError> {
        let patch = Patch::decode(bytes)?;
        Ok(self.apply_patch(&patch))
    }

    pub fn apply_patch(&mut self, patch: &Patch) -> usize {
        let changes = patch.removes.len() + patch.upserts.len();
        apply(&mut self.state, patch);
        changes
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

fn style_attr(node: &NodeSnapshot) -> String {
    let r = &node.rect;
    let mut style = format!(
        "position:absolute;left:{}px;top:{}px;width:{}px;height:{}px",
        r.x, r.y, r.w, r.h
    );
    if let Some(bg) = node.style.bg {
        let _ = write!(style, ";background:{}", hex_color(bg));
    }
    if node.style.fg != Style::default().fg {
        let _ = write!(style, ";color:{}", hex_color(node.style.fg));
    }
    style
}

fn attrs_for(node: &NodeSnapshot) -> String {
    let mut attrs = format!(" style=\"{}\"", style_attr(node));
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
/// orphans (parent missing from the map) render as roots.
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
            render_node(root, &children, 0, &mut html);
        }
    }
    html
}

fn render_node(
    node: &NodeSnapshot,
    children: &BTreeMap<Option<u64>, Vec<&NodeSnapshot>>,
    depth: usize,
    html: &mut String,
) {
    if depth > 256 {
        return; // defensive: cyclic parent links cannot recurse forever
    }
    let tag = tag_for(node.kind);
    let _ = write!(html, "<{tag}{}>", attrs_for(node));
    if is_void(tag) {
        return;
    }
    html.push_str(&escape_html(&node.text));
    if let Some(kids) = children.get(&Some(node.id)) {
        for kid in kids {
            render_node(kid, children, depth + 1, html);
        }
    }
    let _ = write!(html, "</{tag}>");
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
        view.apply_patch(&diff(&[], &old, (300.0, 100.0)));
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
            viewport: None,
            damage: Vec::new(),
            removes: Vec::new(),
            upserts: vec![node],
        });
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
    fn garbage_wire_rejected_state_untouched() {
        let mut view = LiveView::new();
        let seed = vec![snap(
            1,
            None,
            Kind::Label,
            "s",
            Rect::new(0.0, 0.0, 10.0, 10.0),
        )];
        view.apply_patch(&diff(&[], &seed, (100.0, 100.0)));
        let before = view.html();
        assert!(view.apply_wire(b"garbage").is_err());
        assert_eq!(view.html(), before);
    }
}
