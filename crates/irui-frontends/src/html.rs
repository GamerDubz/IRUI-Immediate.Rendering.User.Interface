//! HTML-subset frontend (feature `html`): parses markup into a small tree
//! and renders it through [`Ui`](crate::ui::Ui) widgets into the same arena
//! as the Rust frontend. Dependency-free by design — Stylo/Lightning CSS
//! evaluation is recorded in PLAN.md P3.4 and deferred until a concrete
//! need justifies a DOM/style layer.
//!
//! Supported: div/span/p/section/main/header/footer/ul/li/label/body/html
//! containers, button, input (text + checkbox), img, h1–h6, br, hr, text
//! with entities, and inline `style` for width, height, background,
//! color, flex-direction, gap, padding, margin, font-size. Unknown tags
//! render as transparent containers over their children.

use crate::ui::Ui;
use irui_core::core::{Color, Direction, Edges, FastMap, Style};

/// One parsed HTML node.
#[derive(Debug, Clone, PartialEq)]
pub enum HtmlNode {
    Element(Element),
    Text(String),
}

/// An HTML element: lowercased tag, attributes in source order, children.
#[derive(Debug, Clone, PartialEq)]
pub struct Element {
    pub tag: String,
    pub attrs: Vec<(String, String)>,
    pub children: Vec<HtmlNode>,
}

impl Element {
    pub fn attr(&self, name: &str) -> Option<&str> {
        self.attrs
            .iter()
            .find(|(key, _)| key == name)
            .map(|(_, value)| value.as_str())
    }

    /// Descendant text joined with single spaces (button/heading labels).
    pub fn text_content(&self) -> String {
        fn collect(node: &HtmlNode, out: &mut Vec<String>) {
            match node {
                HtmlNode::Text(text) => out.push(text.clone()),
                HtmlNode::Element(el) => {
                    for child in &el.children {
                        collect(child, out);
                    }
                }
            }
        }
        let mut parts = Vec::new();
        for child in &self.children {
            collect(child, &mut parts);
        }
        parts.join(" ")
    }
}

const VOID_TAGS: [&str; 6] = ["input", "img", "br", "hr", "meta", "link"];

struct Scanner<'a> {
    src: &'a str,
    pos: usize,
}

impl<'a> Scanner<'a> {
    fn rest(&self) -> &'a str {
        &self.src[self.pos..]
    }

    fn peek(&self) -> Option<char> {
        self.rest().chars().next()
    }

    fn bump(&mut self) -> Option<char> {
        let ch = self.peek()?;
        self.pos += ch.len_utf8();
        Some(ch)
    }

    fn starts_with(&self, prefix: &str) -> bool {
        self.rest().starts_with(prefix)
    }

    fn eat(&mut self, prefix: &str) -> bool {
        if self.starts_with(prefix) {
            self.pos += prefix.len();
            true
        } else {
            false
        }
    }

    fn skip_ws(&mut self) {
        while self.peek().is_some_and(char::is_whitespace) {
            self.bump();
        }
    }

    fn take_while(&mut self, keep: impl Fn(char) -> bool) -> String {
        let start = self.pos;
        while self.peek().is_some_and(&keep) {
            self.bump();
        }
        self.src[start..self.pos].to_owned()
    }

    fn skip_to_gt(&mut self) -> Result<(), String> {
        match self.rest().find('>') {
            Some(end) => {
                self.pos += end + 1;
                Ok(())
            }
            None => Err(format!("unterminated markup at byte {}", self.pos)),
        }
    }
}

fn decode_entities(text: &str) -> String {
    if !text.contains('&') {
        return text.to_owned();
    }
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find('&') {
        out.push_str(&rest[..at]);
        rest = &rest[at..];
        let Some(semi) = rest.find(';') else {
            out.push_str(rest);
            return out;
        };
        let entity = &rest[1..semi];
        let decoded = match entity {
            "amp" => Some('&'),
            "lt" => Some('<'),
            "gt" => Some('>'),
            "quot" => Some('"'),
            "apos" => Some('\''),
            _ => entity
                .strip_prefix("#x")
                .and_then(|hex| u32::from_str_radix(hex, 16).ok())
                .or_else(|| entity.strip_prefix('#').and_then(|dec| dec.parse().ok()))
                .and_then(char::from_u32),
        };
        match decoded {
            Some(ch) => out.push(ch),
            None => out.push_str(&rest[..=semi]),
        }
        rest = &rest[semi + 1..];
    }
    out.push_str(rest);
    out
}

/// Parse HTML (subset above) into nodes. Whitespace-only text between
/// elements is dropped; other text is trimmed. Mismatched or unclosed
/// tags are errors naming the byte offset.
pub fn parse(html: &str) -> Result<Vec<HtmlNode>, String> {
    let mut scan = Scanner { src: html, pos: 0 };
    let mut stack: Vec<Element> = vec![Element {
        tag: String::new(),
        attrs: Vec::new(),
        children: Vec::new(),
    }];
    while scan.peek().is_some() {
        if scan.starts_with("<!--") {
            scan.pos += 4;
            match scan.rest().find("-->") {
                Some(end) => scan.pos += end + 3,
                None => return Err("unterminated comment".into()),
            }
        } else if scan.starts_with("<!") || scan.starts_with("<?") {
            scan.skip_to_gt()?;
        } else if scan.starts_with("</") {
            scan.pos += 2;
            let name = scan
                .take_while(|ch| ch.is_ascii_alphanumeric() || ch == '-')
                .to_ascii_lowercase();
            scan.skip_ws();
            if !scan.eat(">") {
                return Err(format!(
                    "malformed closing tag </{name}> at byte {}",
                    scan.pos
                ));
            }
            if stack.len() <= 1 {
                return Err(format!(
                    "closing </{name}> with no open element at byte {}",
                    scan.pos
                ));
            }
            let open = stack.pop().expect("stack checked above");
            if open.tag != name {
                return Err(format!(
                    "mismatched closing </{name}> for <{}> at byte {}",
                    open.tag, scan.pos
                ));
            }
            stack
                .last_mut()
                .expect("root")
                .children
                .push(HtmlNode::Element(open));
        } else if scan.peek() == Some('<') {
            scan.bump();
            let name = scan
                .take_while(|ch| ch.is_ascii_alphanumeric() || ch == '-')
                .to_ascii_lowercase();
            if name.is_empty() {
                return Err(format!("malformed tag at byte {}", scan.pos));
            }
            let mut attrs = Vec::new();
            let mut self_closing = false;
            loop {
                scan.skip_ws();
                match scan.peek() {
                    Some('>') => {
                        scan.bump();
                        break;
                    }
                    Some('/') if scan.rest().starts_with("/>") => {
                        scan.pos += 2;
                        self_closing = true;
                        break;
                    }
                    Some(_) => {
                        let key = scan
                            .take_while(|ch| {
                                !ch.is_whitespace() && ch != '=' && ch != '>' && ch != '/'
                            })
                            .to_ascii_lowercase();
                        if key.is_empty() {
                            return Err(format!(
                                "malformed attribute in <{name}> at byte {}",
                                scan.pos
                            ));
                        }
                        scan.skip_ws();
                        let mut value = String::new();
                        if scan.eat("=") {
                            scan.skip_ws();
                            match scan.peek() {
                                Some(q @ ('"' | '\'')) => {
                                    scan.bump();
                                    let start = scan.pos;
                                    match scan.rest().find(q) {
                                        Some(end) => {
                                            value = decode_entities(&scan.src[start..start + end]);
                                            scan.pos += end + 1;
                                        }
                                        None => {
                                            return Err(format!(
                                                "unterminated attribute in <{name}>"
                                            ))
                                        }
                                    }
                                }
                                _ => {
                                    value = decode_entities(
                                        &scan.take_while(|ch| !ch.is_whitespace() && ch != '>'),
                                    );
                                }
                            }
                        }
                        attrs.push((key, value));
                    }
                    None => return Err(format!("unterminated <{name}> at byte {}", scan.pos)),
                }
            }
            let element = Element {
                tag: name.clone(),
                attrs,
                children: Vec::new(),
            };
            if self_closing || VOID_TAGS.contains(&name.as_str()) {
                stack
                    .last_mut()
                    .expect("root")
                    .children
                    .push(HtmlNode::Element(element));
            } else {
                stack.push(element);
            }
        } else {
            let start = scan.pos;
            while let Some(ch) = scan.peek() {
                if ch == '<' {
                    break;
                }
                scan.bump();
            }
            let text = decode_entities(&scan.src[start..scan.pos]);
            let text = text.trim();
            if !text.is_empty() {
                stack
                    .last_mut()
                    .expect("root")
                    .children
                    .push(HtmlNode::Text(text.to_owned()));
            }
        }
    }
    if stack.len() > 1 {
        let open = &stack.last().expect("non-root").tag;
        return Err(format!("unclosed <{open}> at end of input"));
    }
    Ok(stack.pop().expect("root").children)
}

fn parse_length(value: &str) -> Option<f32> {
    value
        .trim()
        .strip_suffix("px")
        .unwrap_or(value.trim())
        .trim()
        .parse()
        .ok()
}

fn parse_color(value: &str) -> Option<Color> {
    let value = value.trim().to_ascii_lowercase();
    let named = match value.as_str() {
        "black" => Some(0x000000),
        "white" => Some(0xffffff),
        "red" => Some(0xff0000),
        "green" => Some(0x008000),
        "blue" => Some(0x0000ff),
        "gray" | "grey" => Some(0x808080),
        _ => None,
    };
    if let Some(rgb) = named {
        return Some(Color::from_hex(rgb));
    }
    let hex = value.strip_prefix('#')?;
    if hex.len() == 3 {
        let mut rgb = 0u32;
        for ch in hex.chars() {
            let digit = ch.to_digit(16)?;
            rgb = (rgb << 8) | (digit * 17);
        }
        return Some(Color::from_hex(rgb));
    }
    if hex.len() == 6 {
        return u32::from_str_radix(hex, 16).ok().map(Color::from_hex);
    }
    None
}

fn style_from(element: &Element) -> Style {
    let mut style = Style::default();
    let Some(raw) = element.attr("style") else {
        return style;
    };
    for declaration in raw.split(';') {
        let Some((property, value)) = declaration.split_once(':') else {
            continue;
        };
        let value = value.trim();
        match property.trim().to_ascii_lowercase().as_str() {
            "width" => style.width = parse_length(value),
            "height" => style.height = parse_length(value),
            "background" | "background-color" => style.bg = parse_color(value),
            "color" => {
                if let Some(color) = parse_color(value) {
                    style.fg = color;
                }
            }
            "flex-direction" => {
                style.direction = match value.to_ascii_lowercase().as_str() {
                    "row" => Direction::Row,
                    _ => Direction::Column,
                };
            }
            "gap" => style.gap = parse_length(value).unwrap_or(style.gap),
            "padding" => {
                if let Some(v) = parse_length(value) {
                    style.padding = Edges::all(v);
                }
            }
            "margin" => {
                if let Some(v) = parse_length(value) {
                    style.margin = Edges::all(v);
                }
            }
            "font-size" => style.font_size = parse_length(value).unwrap_or(style.font_size),
            _ => {}
        }
    }
    style
}

/// Interactive state owned by the app across frames, keyed by structural
/// path (`"0/2"` = third child of the first root node).
#[derive(Debug, Default)]
pub struct HtmlState {
    inputs: FastMap<String, String>,
    checks: FastMap<String, bool>,
    clicks: Vec<String>,
}

impl HtmlState {
    pub fn new() -> Self {
        Self::default()
    }

    /// Render the tree into `ui`. Button activations from this frame are
    /// collected; read them with [`take_clicks`](HtmlState::take_clicks)
    /// after the frame.
    pub fn render<M>(&mut self, ui: &mut Ui<'_, M>, nodes: &[HtmlNode]) {
        self.clicks.clear();
        render_nodes(ui, self, nodes, "");
    }

    pub fn take_clicks(&mut self) -> Vec<String> {
        core::mem::take(&mut self.clicks)
    }

    /// The persisted buffer for the text input at `path` (created empty).
    pub fn text_input_mut(&mut self, path: &str) -> &mut String {
        self.inputs.entry(path.to_owned()).or_default()
    }

    pub fn checkbox(&self, path: &str) -> bool {
        self.checks.get(path).copied().unwrap_or(false)
    }
}

fn render_nodes<M>(ui: &mut Ui<'_, M>, state: &mut HtmlState, nodes: &[HtmlNode], prefix: &str) {
    for (index, node) in nodes.iter().enumerate() {
        let path = format!("{prefix}/{index}");
        render_node(ui, state, node, &path);
    }
}

fn render_node<M>(ui: &mut Ui<'_, M>, state: &mut HtmlState, node: &HtmlNode, path: &str) {
    match node {
        HtmlNode::Text(text) => ui.label_styled(text, Style::default()),
        HtmlNode::Element(element) => render_element(ui, state, element, path),
    }
}

fn render_element<M>(ui: &mut Ui<'_, M>, state: &mut HtmlState, element: &Element, path: &str) {
    let style = style_from(element);
    match element.tag.as_str() {
        "button" => {
            if ui.button_styled(&element.text_content(), style) {
                state.clicks.push(path.to_owned());
            }
        }
        "input" => {
            if element
                .attr("type")
                .unwrap_or("text")
                .eq_ignore_ascii_case("checkbox")
            {
                let checked = state
                    .checks
                    .entry(path.to_owned())
                    .or_insert_with(|| element.attr("checked").is_some());
                ui.checkbox_styled(element.attr("value").unwrap_or(""), checked, style);
            } else {
                let initial = element.attr("value").unwrap_or("").to_owned();
                let buf = state.inputs.entry(path.to_owned()).or_insert(initial);
                ui.text_input(buf, element.attr("placeholder").unwrap_or(""), style);
            }
        }
        "img" => {
            ui.image(element.attr("src").unwrap_or(""), style);
        }
        "br" => ui.spacer(style),
        "hr" => ui.spacer(style.height(1.0)),
        "h1" | "h2" | "h3" | "h4" | "h5" | "h6" => {
            let size = match element.tag.as_str() {
                "h1" => 28.0,
                "h2" => 22.0,
                "h3" => 18.0,
                "h4" => 16.0,
                _ => 14.0,
            };
            ui.label_styled(&element.text_content(), style.font_size(size));
        }
        _ => ui.container(style, |ui| {
            render_nodes(ui, state, &element.children, path);
        }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::{FrameInput, Program, TestHarness};
    use irui_core::core::Size;
    use irui_core::tree::Kind;

    struct Model {
        state: HtmlState,
        nodes: Vec<HtmlNode>,
    }

    struct Page;
    impl Program for Page {
        type Model = Model;
        type Msg = ();
        fn update(_: &mut Model, _: ()) {}
        fn view(model: &mut Model, ui: &mut Ui<'_, ()>) {
            let Model { state, nodes } = model;
            state.render(ui, nodes);
        }
    }

    fn harness(html: &str) -> TestHarness<Page> {
        TestHarness::<Page>::new(
            Model {
                state: HtmlState::new(),
                nodes: parse(html).unwrap(),
            },
            Size::new(320.0, 200.0),
        )
    }

    #[test]
    fn renders_subset_into_arena() {
        let app = harness(
            r#"<div><button>OK</button><input placeholder="Name"><p>Hi &amp; bye</p></div>"#,
        );
        let tree = app.app.arena_snapshot();
        let texts: Vec<(&str, Kind)> = tree
            .iter()
            .map(|node| (node.text.as_str(), node.kind))
            .collect();
        assert!(
            texts.iter().any(|(t, k)| *t == "OK" && *k == Kind::Button),
            "{texts:?}"
        );
        assert!(
            texts
                .iter()
                .any(|(t, k)| *t == "Name" && *k == Kind::TextInput),
            "{texts:?}"
        );
        assert!(
            texts
                .iter()
                .any(|(t, k)| *t == "Hi & bye" && *k == Kind::Label),
            "{texts:?}"
        );
    }

    #[test]
    fn inline_style_maps_to_style() {
        let app = harness(
            r#"<div style="width: 120px; background: #f00; flex-direction: row; gap: 4px"><button>Go</button></div>"#,
        );
        let tree = app.app.arena_snapshot();
        let container = tree
            .iter()
            .find(|n| n.kind == Kind::Container && n.style.width.is_some())
            .unwrap();
        assert_eq!(container.style.width, Some(120.0));
        assert_eq!(container.style.bg, Some(Color::from_hex(0xff0000)));
        assert_eq!(container.style.direction, Direction::Row);
        assert_eq!(container.style.gap, 4.0);
    }

    #[test]
    fn mismatched_and_unclosed_tags_error() {
        assert!(parse("<div><span></div>").is_err());
        assert!(parse("<div>").is_err());
        assert!(parse("</div>").is_err());
        assert!(parse("<div><input></div>").is_ok());
    }

    #[test]
    fn entities_decode_in_text_and_attributes() {
        let nodes = parse(r#"<p title="a &quot;b&quot;">1 &lt; 2 &#65;</p>"#).unwrap();
        let HtmlNode::Element(el) = &nodes[0] else {
            panic!("element")
        };
        assert_eq!(el.attr("title"), Some("a \"b\""));
        assert_eq!(el.text_content(), "1 < 2 A");
    }

    #[test]
    fn input_state_persists_and_button_clicks_route_by_path() {
        let mut app = harness(r#"<div><button>OK</button><input placeholder="Name"></div>"#);
        app.app.model.state.text_input_mut("/0/1").push_str("Ada");
        app.frame(&FrameInput::default());
        let tree = app.app.arena_snapshot();
        assert!(tree
            .iter()
            .any(|n| n.kind == Kind::TextInput && n.text == "Ada"));

        let button_id = tree.iter().find(|n| n.kind == Kind::Button).unwrap().id;
        app.frame(&FrameInput {
            access_click: Some(button_id),
            ..FrameInput::default()
        });
        assert_eq!(app.app.model.state.take_clicks(), ["/0/0"]);
    }
}
