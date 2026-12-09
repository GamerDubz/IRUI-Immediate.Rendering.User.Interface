//! HTML-subset frontend (feature `html`): parses markup into a small tree
//! and renders it through [`Ui`] widgets into the same arena
//! as the Rust frontend. The parser and stylesheet support use the
//! existing frontend without an external DOM or CSS engine.
//!
//! Supported: div/span/p/section/main/header/footer/ul/li/label/body/html
//! containers, button, input (text + checkbox), img, h1–h6, br, hr, text
//! with entities, and inline `style` for width, height, background,
//! color, flex-direction, gap, padding, margin, font-size. `<style>`
//! blocks (and `<link rel="stylesheet">` via an app-supplied loader on
//! [`HtmlState`]) add rules with tag/class/id/universal simple selectors,
//! compound selectors, descendant, child and sibling combinators,
//! `(ids, classes, tags)` specificity cascade into inline precedence,
//! inherited color/font-size, and viewport width media queries.
//! Unknown tags render as transparent containers over their children.

use crate::ui::Ui;
use irui_core::core::{Color, Direction, Edges, FastMap, Style};
use std::fmt::Write as _;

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
    let mut parts = text.split('&');
    out.push_str(parts.next().unwrap_or_default());
    for part in parts {
        if let Some((entity, tail)) = part.split_once(';') {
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
            if let Some(ch) = decoded {
                out.push(ch);
                out.push_str(tail);
                continue;
            }
        }
        out.push('&');
        out.push_str(part);
    }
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
            let mut element = Element {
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
                if name == "style" {
                    let rest = scan.rest();
                    let end = rest
                        .match_indices('<')
                        .map(|(index, _)| index)
                        .find(|&index| {
                            let candidate = &rest[index..];
                            candidate
                                .get(..7)
                                .is_some_and(|tag| tag.eq_ignore_ascii_case("</style"))
                                && candidate[7..]
                                    .starts_with(|ch: char| ch == '>' || ch.is_whitespace())
                        })
                        .ok_or_else(|| "unclosed <style> at end of input".to_owned())?;
                    let css = rest[..end].trim();
                    if !css.is_empty() {
                        element.children.push(HtmlNode::Text(css.to_owned()));
                    }
                    scan.pos += end;
                }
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
        .filter(|value: &f32| value.is_finite())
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

/// One simple selector from a stylesheet: tag name, `.class`, `#id`, `*`.
#[derive(Debug, Clone, PartialEq)]
enum SimpleSelector {
    Tag(String),
    Class(String),
    Id(String),
    Universal,
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Combinator {
    /// First part of a complex selector (no leftward constraint).
    Root,
    Descendant,
    Child,
    AdjacentSibling,
    GeneralSibling,
}

/// A complex selector: parts left-to-right, each (combinator-to-left,
/// compound) where a compound is one or more simple selectors that must
/// ALL match the same element (`div.hot`, `.a.b`, `#id.class`).
#[derive(Debug, Clone, PartialEq)]
struct ComplexSelector {
    parts: Vec<(Combinator, Vec<SimpleSelector>)>,
}

impl ComplexSelector {
    /// CSS specificity `(ids, classes, tags)` summed over all simples.
    fn specificity(&self) -> (u32, u32, u32) {
        self.parts
            .iter()
            .flat_map(|(_, compound)| compound.iter())
            .fold((0, 0, 0), |(i, c, t), s| match s {
                SimpleSelector::Id(_) => (i + 1, c, t),
                SimpleSelector::Class(_) => (i, c + 1, t),
                SimpleSelector::Tag(_) => (i, c, t + 1),
                SimpleSelector::Universal => (i, c, t),
            })
    }
}

#[derive(Debug, Clone)]
struct CssRule {
    selector: ComplexSelector,
    /// `(property, value)` pairs in source order, property lowercased.
    decls: Vec<(String, String)>,
    /// `@media` conditions this rule is gated on, if any.
    media: Option<MediaQuery>,
}

fn parse_simple_selector(raw: &str) -> Option<Vec<SimpleSelector>> {
    // Compound: optional leading tag/`*`, then any `.class`/`#id` segments.
    let mut parts = Vec::new();
    let mut rest = raw;
    if let Some(stripped) = rest.strip_prefix('*') {
        parts.push(SimpleSelector::Universal);
        rest = stripped;
    } else if !rest.starts_with('.') && !rest.starts_with('#') {
        let end = rest.find(['.', '#']).unwrap_or(rest.len());
        let tag = &rest[..end];
        if !valid_selector_name(tag) {
            return None;
        }
        parts.push(SimpleSelector::Tag(tag.to_ascii_lowercase()));
        rest = &rest[end..];
    }
    while !rest.is_empty() {
        let is_class = rest.starts_with('.');
        let name = rest.strip_prefix(['.', '#'])?;
        let end = name.find(['.', '#']).unwrap_or(name.len());
        let segment = &name[..end];
        if !valid_selector_name(segment) {
            return None;
        }
        parts.push(if is_class {
            SimpleSelector::Class(segment.to_owned())
        } else {
            SimpleSelector::Id(segment.to_owned())
        });
        rest = &name[end..];
    }
    (!parts.is_empty()).then_some(parts)
}

/// Parse one complex selector (`div .hot > span`); `None` if any part
/// is empty or not a supported simple selector.
fn parse_selector(raw: &str) -> Option<ComplexSelector> {
    // Tokenize by isolating combinator characters, then walk
    // simple/combinator alternation (adjacent simples = descendant).
    let spaced: String = raw
        .chars()
        .flat_map(|c| {
            if matches!(c, '>' | '+' | '~') {
                format!(" {c} ").chars().collect::<Vec<_>>()
            } else {
                vec![c]
            }
        })
        .collect();
    let mut parts = Vec::new();
    let mut pending: Option<Combinator> = None;
    for token in spaced.split_whitespace() {
        match token {
            ">" | "+" | "~" => {
                if parts.is_empty() || pending.is_some() {
                    return None;
                }
                pending = Some(match token {
                    ">" => Combinator::Child,
                    "+" => Combinator::AdjacentSibling,
                    _ => Combinator::GeneralSibling,
                });
            }
            simple => {
                let combinator = pending.take().unwrap_or(if parts.is_empty() {
                    Combinator::Root
                } else {
                    Combinator::Descendant
                });
                parts.push((combinator, parse_simple_selector(simple)?));
            }
        }
    }
    if pending.is_some() || parts.is_empty() {
        return None;
    }
    Some(ComplexSelector { parts })
}

fn parse_decls(raw: &str) -> Vec<(String, String)> {
    raw.split(';')
        .filter_map(|declaration| declaration.split_once(':'))
        .map(|(property, value)| {
            (
                property.trim().to_ascii_lowercase(),
                value.trim().to_owned(),
            )
        })
        .collect()
}

fn valid_selector_name(name: &str) -> bool {
    !name.is_empty()
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

/// Width conditions from an `@media` query. Neither bound present
/// never happens (parsing requires at least one feature).
#[derive(Debug, Clone, Copy, PartialEq)]
struct MediaQuery {
    min_width: Option<f32>,
    max_width: Option<f32>,
}

impl MediaQuery {
    fn matches(&self, width: Option<f32>) -> bool {
        match width {
            None => self.min_width.is_none() && self.max_width.is_none(),
            Some(w) => {
                self.min_width.is_none_or(|min| w >= min)
                    && self.max_width.is_none_or(|max| w <= max)
            }
        }
    }

    fn merged(self, other: MediaQuery) -> MediaQuery {
        MediaQuery {
            min_width: [self.min_width, other.min_width]
                .into_iter()
                .flatten()
                .reduce(f32::max),
            max_width: [self.max_width, other.max_width]
                .into_iter()
                .flatten()
                .reduce(f32::min),
        }
    }
}

/// Parse `(min-width: Npx) and (max-width: Mpx)` conjunctions.
/// Any unsupported feature or malformed part rejects the whole query.
fn parse_media_query(raw: &str) -> Option<MediaQuery> {
    let lowered = raw.trim().to_ascii_lowercase();
    let mut rest = lowered.as_str();
    let mut query = MediaQuery {
        min_width: None,
        max_width: None,
    };
    loop {
        let (inner, tail) = rest.strip_prefix('(')?.split_once(')')?;
        let (name, value) = inner.split_once(':')?;
        let px = parse_length(value)?;
        let bound = match name.trim() {
            "min-width" => MediaQuery {
                min_width: Some(px),
                max_width: None,
            },
            "max-width" => MediaQuery {
                min_width: None,
                max_width: Some(px),
            },
            _ => return None,
        };
        query = query.merged(bound);
        let tail = tail.trim_start();
        if tail.is_empty() {
            return Some(query);
        }
        let (op, next) = tail.split_once(char::is_whitespace)?;
        if op != "and" {
            return None;
        }
        rest = next.trim_start();
    }
}

/// Parse a stylesheet body (`selector { decls }` rules, comma-separated
/// selector lists, `@media` blocks nested to any depth). Unsupported
/// at-rules and malformed rules are skipped.
fn parse_css(css: &str) -> Vec<CssRule> {
    // Strip /* ... */ comments.
    let mut stripped = String::with_capacity(css.len());
    let mut rest = css;
    while let Some(start) = rest.find("/*") {
        stripped.push_str(&rest[..start]);
        match rest[start + 2..].find("*/") {
            Some(end) => rest = &rest[start + 2 + end + 2..],
            None => {
                rest = "";
                break;
            }
        }
    }
    stripped.push_str(rest);
    let mut rules = Vec::new();
    parse_css_block(&stripped, None, &mut rules);
    rules
}

fn parse_css_block(css: &str, media: Option<MediaQuery>, out: &mut Vec<CssRule>) {
    let mut rest = css;
    while let Some(open) = rest.find(['{', ';']) {
        if rest.as_bytes()[open] == b';' {
            rest = &rest[open + 1..];
            continue;
        }
        let prelude = rest[..open].trim();
        // Find the matching close brace (media blocks nest rules).
        let mut depth = 0i32;
        let mut close = None;
        for (i, b) in rest.bytes().enumerate().skip(open) {
            match b {
                b'{' => depth += 1,
                b'}' => {
                    depth -= 1;
                    if depth == 0 {
                        close = Some(i);
                        break;
                    }
                }
                _ => {}
            }
        }
        let Some(close) = close else { return };
        let body = &rest[open + 1..close];
        if prelude
            .get(..6)
            .is_some_and(|name| name.eq_ignore_ascii_case("@media"))
        {
            let query_text = &prelude[6..];
            if let Some(query) = parse_media_query(query_text) {
                let merged = Some(match media {
                    Some(parent) => parent.merged(query),
                    None => query,
                });
                parse_css_block(body, merged, out);
            }
        } else if !prelude.starts_with('@') {
            let decls = parse_decls(body);
            for raw in prelude.split(',') {
                if let Some(selector) = parse_selector(raw.trim()) {
                    out.push(CssRule {
                        selector,
                        decls: decls.clone(),
                        media,
                    });
                }
            }
        }
        rest = &rest[close + 1..];
    }
}

fn collect_stylesheets(nodes: &[HtmlNode], out: &mut Vec<CssRule>, state: &mut HtmlState) {
    for node in nodes {
        if let HtmlNode::Element(element) = node {
            if element.tag == "style" {
                out.extend(parse_css(&element.text_content()));
            } else if element.tag == "link"
                && element.attr("rel").is_some_and(|rel| {
                    rel.split_whitespace()
                        .any(|t| t.eq_ignore_ascii_case("stylesheet"))
                })
            {
                if let Some(href) = element.attr("href") {
                    out.extend(state.load_stylesheet(href));
                }
            }
            collect_stylesheets(&element.children, out, state);
        }
    }
}

fn simple_matches(selector: &SimpleSelector, element: &Element) -> bool {
    match selector {
        SimpleSelector::Universal => true,
        SimpleSelector::Tag(tag) => element.tag == *tag,
        SimpleSelector::Class(cls) => element
            .attr("class")
            .is_some_and(|classes| classes.split_whitespace().any(|c| c == *cls)),
        SimpleSelector::Id(id) => element.attr("id") == Some(id.as_str()),
    }
}

#[derive(Clone, Copy)]
struct ElementPosition<'a> {
    element: &'a Element,
    prev_siblings: &'a [HtmlNode],
}

fn matches_from(
    parts: &[(Combinator, Vec<SimpleSelector>)],
    index: usize,
    position: ElementPosition<'_>,
    ancestors: &[ElementPosition<'_>],
) -> bool {
    if !parts[index]
        .1
        .iter()
        .all(|simple| simple_matches(simple, position.element))
    {
        return false;
    }
    if index == 0 {
        return true;
    }
    match parts[index].0 {
        Combinator::Child => ancestors
            .split_last()
            .is_some_and(|(parent, above)| matches_from(parts, index - 1, *parent, above)),
        Combinator::Descendant => ancestors
            .iter()
            .enumerate()
            .rev()
            .any(|(i, ancestor)| matches_from(parts, index - 1, *ancestor, &ancestors[..i])),
        Combinator::AdjacentSibling | Combinator::GeneralSibling => {
            for (i, sibling) in position.prev_siblings.iter().enumerate().rev() {
                let HtmlNode::Element(element) = sibling else {
                    continue;
                };
                let sibling = ElementPosition {
                    element,
                    prev_siblings: &position.prev_siblings[..i],
                };
                if matches_from(parts, index - 1, sibling, ancestors) {
                    return true;
                }
                if parts[index].0 == Combinator::AdjacentSibling {
                    break;
                }
            }
            false
        }
        Combinator::Root => true,
    }
}

fn selector_matches(
    selector: &ComplexSelector,
    position: ElementPosition<'_>,
    ancestors: &[ElementPosition<'_>],
) -> bool {
    matches_from(
        &selector.parts,
        selector.parts.len() - 1,
        position,
        ancestors,
    )
}

/// Apply declarations; returns which inherited-capable properties were set.
fn apply_decls(style: &mut Style, decls: &[(String, String)]) -> (bool, bool) {
    let (mut fg_set, mut font_set) = (false, false);
    for (property, value) in decls {
        let value = value.as_str();
        match property.as_str() {
            "width" | "height" => {
                let length = match property.as_str() {
                    "width" => &mut style.width,
                    _ => &mut style.height,
                };
                if value.eq_ignore_ascii_case("auto") {
                    *length = None;
                } else if let Some(px) = parse_length(value) {
                    *length = Some(px);
                }
            }
            "background" | "background-color" => {
                if value.eq_ignore_ascii_case("transparent")
                    || (property == "background" && value.eq_ignore_ascii_case("none"))
                {
                    style.bg = None;
                } else if let Some(color) = parse_color(value) {
                    style.bg = Some(color);
                }
            }
            "color" => {
                if let Some(color) = parse_color(value) {
                    style.fg = color;
                    fg_set = true;
                }
            }
            "flex-direction" => {
                if value.eq_ignore_ascii_case("row") {
                    style.direction = Direction::Row;
                } else if value.eq_ignore_ascii_case("column") {
                    style.direction = Direction::Column;
                }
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
            "font-size" => {
                if let Some(v) = parse_length(value) {
                    style.font_size = v;
                    font_set = true;
                }
            }
            _ => {}
        }
    }
    (fg_set, font_set)
}

/// Cascaded style for `element`: matching rules in ascending
/// `(specificity, source order)`, then the inline `style` attribute —
/// later declarations overwrite per property. Unset `color`/`font-size`
/// inherit from the parent's computed style.
fn style_from(
    position: ElementPosition<'_>,
    rules: &[CssRule],
    ancestors: &[ElementPosition<'_>],
    parent_style: &Style,
) -> Style {
    let mut style = Style::default();
    if position.element.tag == "hr" {
        style.height = Some(1.0);
    }
    let (mut fg_set, mut font_set) = (false, false);
    for rule in rules {
        if selector_matches(&rule.selector, position, ancestors) {
            let (fg, font) = apply_decls(&mut style, &rule.decls);
            fg_set |= fg;
            font_set |= font;
        }
    }
    if let Some(raw) = position.element.attr("style") {
        let (fg, font) = apply_decls(&mut style, &parse_decls(raw));
        fg_set |= fg;
        font_set |= font;
    }
    if !fg_set {
        style.fg = parent_style.fg;
    }
    if !font_set {
        style.font_size = match position.element.tag.as_str() {
            "h1" => 28.0,
            "h2" => 22.0,
            "h3" => 18.0,
            "h4" => 16.0,
            "h5" | "h6" => 14.0,
            _ => parent_style.font_size,
        };
    }
    style
}

type StylesheetLoader = Box<dyn Fn(&str) -> Option<String>>;

/// Interactive state owned by the app across frames, keyed by structural
/// path (`"0/2"` = third child of the first root node).
#[derive(Default)]
pub struct HtmlState {
    inputs: FastMap<String, String>,
    checks: FastMap<String, bool>,
    clicks: Vec<String>,
    stylesheet_loader: Option<StylesheetLoader>,
    sheet_cache: FastMap<String, Vec<CssRule>>,
    media_width: Option<f32>,
}

impl HtmlState {
    pub fn new() -> Self {
        Self::default()
    }

    /// Install the external-stylesheet loader: given an `href` from
    /// `<link rel="stylesheet">`, return the CSS text (or `None` to
    /// skip). Results are parsed once and cached per href; the frontend
    /// itself performs no IO. Installing a loader clears the cache.
    pub fn set_stylesheet_loader(&mut self, loader: impl Fn(&str) -> Option<String> + 'static) {
        self.stylesheet_loader = Some(Box::new(loader));
        self.clear_stylesheet_cache();
    }

    /// Drop cached external stylesheets (next render re-loads them).
    pub fn clear_stylesheet_cache(&mut self) {
        self.sheet_cache.clear();
    }

    /// Set the viewport width `@media` width queries evaluate against
    /// (`None` = unknown: width features never match).
    pub fn set_media_width(&mut self, width: Option<f32>) {
        self.media_width = width;
    }

    fn load_stylesheet(&mut self, href: &str) -> Vec<CssRule> {
        if let Some(cached) = self.sheet_cache.get(href) {
            return cached.clone();
        }
        let rules = self
            .stylesheet_loader
            .as_ref()
            .and_then(|load| load(href))
            .map(|css| parse_css(&css))
            .unwrap_or_default();
        self.sheet_cache.insert(href.to_owned(), rules.clone());
        rules
    }

    /// Render the tree into `ui`. Read this frame's button activations
    /// with [`take_clicks`](HtmlState::take_clicks) after rendering.
    pub fn render<M>(&mut self, ui: &mut Ui<'_, M>, nodes: &[HtmlNode]) {
        self.clicks.clear();
        let mut rules = Vec::new();
        collect_stylesheets(nodes, &mut rules, self);
        rules.retain(|rule| rule.media.is_none_or(|m| m.matches(self.media_width)));
        // Stable sort preserves source order at equal specificity.
        rules.sort_by_cached_key(|rule| rule.selector.specificity());
        let mut ctx = RenderCtx {
            rules: &rules,
            ancestors: Vec::new(),
            parent_style: Style::default(),
        };
        render_nodes(ui, self, nodes, &mut String::new(), &mut ctx);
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

struct RenderCtx<'a> {
    rules: &'a [CssRule],
    ancestors: Vec<ElementPosition<'a>>,
    parent_style: Style,
}

fn render_nodes<'a, M>(
    ui: &mut Ui<'_, M>,
    state: &mut HtmlState,
    nodes: &'a [HtmlNode],
    path: &mut String,
    ctx: &mut RenderCtx<'a>,
) {
    let parent_len = path.len();
    for (index, node) in nodes.iter().enumerate() {
        let _ = write!(path, "/{index}");
        render_node(ui, state, node, path, ctx, &nodes[..index]);
        path.truncate(parent_len);
    }
}

fn render_node<'a, M>(
    ui: &mut Ui<'_, M>,
    state: &mut HtmlState,
    node: &'a HtmlNode,
    path: &mut String,
    ctx: &mut RenderCtx<'a>,
    prev_siblings: &'a [HtmlNode],
) {
    match node {
        HtmlNode::Text(text) => {
            let style = Style {
                fg: ctx.parent_style.fg,
                font_size: ctx.parent_style.font_size,
                ..Style::default()
            };
            ui.label_styled(text, style);
        }
        HtmlNode::Element(element) => {
            render_element(
                ui,
                state,
                ElementPosition {
                    element,
                    prev_siblings,
                },
                path,
                ctx,
            );
        }
    }
}

fn render_element<'a, M>(
    ui: &mut Ui<'_, M>,
    state: &mut HtmlState,
    position: ElementPosition<'a>,
    path: &mut String,
    ctx: &mut RenderCtx<'a>,
) {
    let element = position.element;
    if element.tag == "style" || element.tag == "link" {
        return;
    }
    let style = style_from(position, ctx.rules, &ctx.ancestors, &ctx.parent_style);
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
        "br" | "hr" => ui.spacer(style),
        "h1" | "h2" | "h3" | "h4" | "h5" | "h6" => {
            ui.label_styled(&element.text_content(), style);
        }
        _ => {
            ctx.ancestors.push(position);
            let saved = core::mem::replace(&mut ctx.parent_style, style.clone());
            ui.container(style, |ui| {
                render_nodes(ui, state, &element.children, path, ctx);
            });
            ctx.parent_style = saved;
            ctx.ancestors.pop();
        }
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

    /// The styled host element of the text node carrying `near_text`
    /// (snapshot text lives on leaf labels; style sits on the parent).
    fn host_of(app: &TestHarness<Page>, near_text: &str) -> irui_core::tree::NodeSnapshot {
        let tree = app.app.arena_snapshot();
        let label = tree.iter().find(|n| n.text == near_text).unwrap();
        let parent = label.parent.expect("text host parent");
        tree.iter().find(|n| n.id == parent).unwrap().clone()
    }

    fn bg_of(app: &TestHarness<Page>, near_text: &str) -> Option<Color> {
        host_of(app, near_text).style.bg
    }

    #[test]
    fn stylesheet_cascade_tag_class_id_inline() {
        // tag < class < id < inline, independent of rule order in the sheet.
        let app = harness(
            r#"<style>
                 #main { background: #333333; }
                 div { background: #111111; width: 10px; }
                 .hot { background: #222222; }
               </style>
               <div id="main" class="hot wide" style="background: #444444">x</div>"#,
        );
        assert_eq!(
            bg_of(&app, "x"),
            Some(Color::from_hex(0x444444)),
            "inline wins"
        );

        let app = harness(
            r#"<style>#main { background: #333333; } div { background: #111111; } .hot { background: #222222; }</style><div id="main" class="hot">x</div>"#,
        );
        assert_eq!(
            bg_of(&app, "x"),
            Some(Color::from_hex(0x333333)),
            "id beats class beats tag"
        );

        let app = harness(
            r#"<style>div { background: #111111; } .hot { background: #222222; }</style><div class="hot">x</div>"#,
        );
        assert_eq!(
            bg_of(&app, "x"),
            Some(Color::from_hex(0x222222)),
            "class beats tag"
        );

        // The style element itself renders nothing.
        let tree = app.app.arena_snapshot();
        assert!(
            !tree.iter().any(|n| n.text.contains("background")),
            "css text must not render: {:?}",
            tree.iter().map(|n| &n.text).collect::<Vec<_>>()
        );
    }

    #[test]
    fn stylesheet_later_rule_wins_and_comma_selectors_match() {
        let app = harness(
            r#"<style>.hot { background: #111111; } .hot { background: #222222; } span, .wide { width: 10px; }</style><div class="hot wide">x</div>"#,
        );
        assert_eq!(
            bg_of(&app, "x"),
            Some(Color::from_hex(0x222222)),
            "later rule wins"
        );
        assert_eq!(
            host_of(&app, "x").style.width,
            Some(10.0),
            "comma selector applied"
        );
    }

    #[test]
    fn stylesheet_properties_merge_across_levels() {
        let app = harness(
            r#"<style>div { width: 10px; background: #111111; } #main { width: 99px; }</style><div id="main">x</div>"#,
        );
        let div = host_of(&app, "x");
        assert_eq!(div.style.width, Some(99.0), "id width wins");
        assert_eq!(
            div.style.bg,
            Some(Color::from_hex(0x111111)),
            "tag background survives"
        );
    }

    fn node_with_text(app: &TestHarness<Page>, text: &str) -> irui_core::tree::NodeSnapshot {
        app.app
            .arena_snapshot()
            .into_iter()
            .find(|n| n.text == text)
            .unwrap()
    }

    #[test]
    fn descendant_and_child_combinators_match_by_ancestry() {
        let app = harness(
            r#"<style>
                 div span { color: #ff0000; }
                 div > span { background: #00ff00; }
               </style>
               <div><p><span>deep</span></p><span>direct</span></div><span>outside</span>"#,
        );
        let deep = node_with_text(&app, "deep");
        assert_eq!(
            deep.style.fg,
            Color::from_hex(0xff0000),
            "descendant matches grandchild"
        );
        assert_ne!(
            host_of(&app, "deep").style.bg,
            Some(Color::from_hex(0x00ff00)),
            "child combinator skips grandchild (bg sits on the span host)"
        );
        let direct = node_with_text(&app, "direct");
        assert_eq!(direct.style.fg, Color::from_hex(0xff0000));
        assert_eq!(
            host_of(&app, "direct").style.bg,
            Some(Color::from_hex(0x00ff00)),
            "child matches direct child"
        );
        let outside = node_with_text(&app, "outside");
        assert_ne!(
            outside.style.fg,
            Color::from_hex(0xff0000),
            "no div ancestor, no match"
        );
    }

    #[test]
    fn complex_specificity_beats_source_order() {
        // (0,1,0) class beats (0,0,3) three-tag descendant chain even when earlier.
        let app = harness(
            r#"<style>
                 .hot { color: #0000ff; }
                 div div span { color: #ff0000; }
               </style>
               <div><div><span class="hot">x</span></div></div>"#,
        );
        assert_eq!(
            node_with_text(&app, "x").style.fg,
            Color::from_hex(0x0000ff)
        );
        // Universal selector matches everything at specificity zero.
        let app = harness(r#"<style>* { gap: 3px; } div { gap: 9px; }</style><div><p>y</p></div>"#);
        let tree = app.app.arena_snapshot();
        assert!(
            tree.iter().any(|n| n.style.gap == 9.0),
            "tag (0,0,1) beats universal (0,0,0) on the div"
        );
        assert_eq!(
            host_of(&app, "y").style.gap,
            3.0,
            "p only matches universal"
        );
    }

    #[test]
    fn color_and_font_size_inherit_from_parent() {
        let app = harness(
            r#"<div style="color: #112233; font-size: 20px"><span>kid</span><span style="color: #445566">own</span></div>"#,
        );
        let kid = node_with_text(&app, "kid");
        assert_eq!(kid.style.fg, Color::from_hex(0x112233), "inherited color");
        assert_eq!(kid.style.font_size, 20.0, "inherited font-size");
        let own = node_with_text(&app, "own");
        assert_eq!(
            own.style.fg,
            Color::from_hex(0x445566),
            "own color wins over inherited"
        );
        assert_eq!(own.style.font_size, 20.0, "font-size still inherited");
    }

    #[test]
    fn compound_selectors_require_every_simple_to_match() {
        let app = harness(
            r#"<style>div.hot { color: #ff0000; } .a.b { background: #00ff00; }</style><div class="hot">divhot</div><span class="hot">spanhot</span><p class="a">onlya</p><p class="a b">both</p>"#,
        );
        assert_eq!(
            node_with_text(&app, "divhot").style.fg,
            Color::from_hex(0xff0000)
        );
        assert_ne!(
            node_with_text(&app, "spanhot").style.fg,
            Color::from_hex(0xff0000),
            "tag+class compound needs the tag too"
        );
        assert_ne!(
            host_of(&app, "onlya").style.bg,
            Some(Color::from_hex(0x00ff00)),
            ".a.b needs both classes"
        );
        assert_eq!(
            host_of(&app, "both").style.bg,
            Some(Color::from_hex(0x00ff00))
        );
    }

    #[test]
    fn compound_specificity_sums_across_simples() {
        // div.hot (0,1,1) beats .hot (0,1,0) despite being earlier;
        // #id.up (1,1,0) beats #id (1,0,0).
        let app = harness(
            r#"<style>div.hot { color: #ff0000; } .hot { color: #0000ff; } #x { background: #111111; } #x.up { background: #222222; }</style><div id="x" class="hot up">t</div>"#,
        );
        let host = host_of(&app, "t");
        assert_eq!(host.style.fg, Color::from_hex(0xff0000));
        assert_eq!(host.style.bg, Some(Color::from_hex(0x222222)));
    }

    fn harness_with_loader(
        html: &str,
        sheets: &[(&str, &str)],
        calls: std::rc::Rc<std::cell::Cell<usize>>,
    ) -> TestHarness<Page> {
        let mut state = HtmlState::new();
        let owned: Vec<(String, String)> = sheets
            .iter()
            .map(|(h, css)| (h.to_string(), css.to_string()))
            .collect();
        state.set_stylesheet_loader(move |href| {
            calls.set(calls.get() + 1);
            owned
                .iter()
                .find(|(h, _)| h == href)
                .map(|(_, css)| css.clone())
        });
        TestHarness::<Page>::new(
            Model {
                state,
                nodes: parse(html).unwrap(),
            },
            Size::new(320.0, 200.0),
        )
    }

    #[test]
    fn external_stylesheet_loads_cascades_and_caches() {
        let calls = std::rc::Rc::new(std::cell::Cell::new(0usize));
        let mut app = harness_with_loader(
            r#"<link rel="stylesheet" href="a.css"><style>div { background: #00ff00; }</style><div>x</div>"#,
            &[("a.css", "div { color: #ff0000; }")],
            calls.clone(),
        );
        let host = host_of(&app, "x");
        assert_eq!(
            host.style.fg,
            Color::from_hex(0xff0000),
            "linked sheet applied"
        );
        assert_eq!(
            host.style.bg,
            Some(Color::from_hex(0x00ff00)),
            "style block applied too"
        );
        assert_eq!(calls.get(), 1, "loader called once");

        app.frame(&FrameInput::default());
        assert_eq!(calls.get(), 1, "second frame served from cache");

        app.app.model.state.clear_stylesheet_cache();
        app.frame(&FrameInput::default());
        assert_eq!(calls.get(), 2, "cache clear reloads");
    }

    #[test]
    fn non_stylesheet_links_and_missing_loader_are_ignored() {
        let calls = std::rc::Rc::new(std::cell::Cell::new(0usize));
        let app = harness_with_loader(
            r#"<link rel="icon" href="favicon.ico"><link rel="stylesheet" href="missing.css"><div>x</div>"#,
            &[("other.css", "div { color: #ff0000; }")],
            calls.clone(),
        );
        assert_eq!(
            calls.get(),
            1,
            "only the stylesheet link reaches the loader"
        );
        assert_ne!(host_of(&app, "x").style.fg, Color::from_hex(0xff0000));

        // No loader installed at all: link is skipped silently.
        let plain = harness(r#"<link rel="stylesheet" href="a.css"><div>x</div>"#);
        assert_ne!(host_of(&plain, "x").style.fg, Color::from_hex(0xff0000));
    }

    #[test]
    fn installing_a_stylesheet_loader_replaces_cached_results() {
        let mut app = harness(r#"<link rel="stylesheet" href="a.css"><div>x</div>"#);
        app.app
            .model
            .state
            .set_stylesheet_loader(|_| Some("div { color: red; }".into()));
        app.frame(&FrameInput::default());
        assert_eq!(host_of(&app, "x").style.fg, Color::from_hex(0xff0000));

        app.app
            .model
            .state
            .set_stylesheet_loader(|_| Some("div { color: blue; }".into()));
        app.frame(&FrameInput::default());
        assert_eq!(host_of(&app, "x").style.fg, Color::from_hex(0x0000ff));
    }

    #[test]
    fn sibling_combinators_match_by_element_order() {
        let app = harness(
            r#"<style>
                 h1 + p { color: #ff0000; }
                 h1 ~ span { color: #0000ff; }
               </style>
               <div><h1>title</h1>loose text<p>adjacent</p><p>later</p><span>anylater</span></div><p>orphan</p>"#,
        );
        assert_eq!(
            node_with_text(&app, "adjacent").style.fg,
            Color::from_hex(0xff0000),
            "adjacent sibling (text node between does not break +)"
        );
        assert_ne!(
            node_with_text(&app, "later").style.fg,
            Color::from_hex(0xff0000),
            "second p is not adjacent to h1"
        );
        assert_eq!(
            node_with_text(&app, "anylater").style.fg,
            Color::from_hex(0x0000ff),
            "general sibling matches any later sibling"
        );
        assert_ne!(
            node_with_text(&app, "orphan").style.fg,
            Color::from_hex(0xff0000),
            "no preceding h1 sibling at root level"
        );
        // Chained: h1 + p + span requires span immediately after that p.
        let app = harness(
            r#"<style>h1 + p + span { color: #00ff00; }</style><div><h1>t</h1><p>m</p><span>s</span><span>s2</span></div>"#,
        );
        assert_eq!(
            node_with_text(&app, "s").style.fg,
            Color::from_hex(0x00ff00)
        );
        assert_ne!(
            node_with_text(&app, "s2").style.fg,
            Color::from_hex(0x00ff00)
        );
    }

    fn harness_at_width(html: &str, width: Option<f32>) -> TestHarness<Page> {
        let mut state = HtmlState::new();
        state.set_media_width(width);
        TestHarness::<Page>::new(
            Model {
                state,
                nodes: parse(html).unwrap(),
            },
            Size::new(320.0, 200.0),
        )
    }

    #[test]
    fn ancestor_matching_keeps_sibling_context() {
        let app = harness(
            r#"<style>
                 h1 + div > p { color: red; }
                 h1 ~ div span { color: blue; }
               </style>
               <div><h1>title</h1><div><p>adjacent</p></div><aside></aside>
                 <div><p>other</p><section><span>descendant</span></section></div></div>"#,
        );
        assert_eq!(
            node_with_text(&app, "adjacent").style.fg,
            Color::from_hex(0xff0000)
        );
        assert_ne!(
            node_with_text(&app, "other").style.fg,
            Color::from_hex(0xff0000)
        );
        assert_eq!(
            node_with_text(&app, "descendant").style.fg,
            Color::from_hex(0x0000ff)
        );
    }

    #[test]
    fn media_width_queries_gate_rules() {
        let html = r#"<style>
                       @media (min-width: 600px) { div { color: #ff0000; } }
                       @media (min-width: 400px) and (max-width: 900px) { div { background: #00ff00; } }
                       div { gap: 7px; }
                     </style><div>x</div>"#;
        let wide = harness_at_width(html, Some(800.0));
        assert_eq!(
            node_with_text(&wide, "x").style.fg,
            Color::from_hex(0xff0000),
            "min-width met"
        );
        assert_eq!(
            host_of(&wide, "x").style.bg,
            Some(Color::from_hex(0x00ff00)),
            "range met"
        );
        assert_eq!(
            host_of(&wide, "x").style.gap,
            7.0,
            "rule after media blocks still parsed"
        );

        let narrow = harness_at_width(html, Some(500.0));
        assert_ne!(
            node_with_text(&narrow, "x").style.fg,
            Color::from_hex(0xff0000),
            "min-width unmet"
        );
        assert_eq!(
            host_of(&narrow, "x").style.bg,
            Some(Color::from_hex(0x00ff00)),
            "range still met"
        );

        let huge = harness_at_width(html, Some(1200.0));
        assert_eq!(host_of(&huge, "x").style.bg, None, "range exceeded");

        let unknown = harness_at_width(html, None);
        assert_ne!(
            node_with_text(&unknown, "x").style.fg,
            Color::from_hex(0xff0000),
            "unknown width never matches a width feature"
        );
        assert_eq!(
            host_of(&unknown, "x").style.gap,
            7.0,
            "unconditional rules still apply"
        );
    }

    #[test]
    fn media_keywords_are_case_insensitive() {
        let html = "<style>@MEDIA (MIN-WIDTH: 400PX) { div { color: red; } }</style><div>x</div>";
        let app = harness_at_width(html, Some(500.0));
        assert_eq!(host_of(&app, "x").style.fg, Color::from_hex(0xff0000));
    }

    #[test]
    fn media_conjunction_keeps_each_bound() {
        let html = r#"<style>
            @media (min-width: 600px) and (min-width: 400px) { div { color: red; } }
            @media (max-width: 400px) and (max-width: 600px) { div { background: blue; } }
        </style><div>x</div>"#;
        let between = harness_at_width(html, Some(500.0));
        assert_ne!(host_of(&between, "x").style.fg, Color::from_hex(0xff0000));
        assert_eq!(bg_of(&between, "x"), None);
        let wide = harness_at_width(html, Some(700.0));
        assert_eq!(host_of(&wide, "x").style.fg, Color::from_hex(0xff0000));
    }

    #[test]
    fn media_conjunction_accepts_line_breaks_between_conditions() {
        let html = "<style>@media (min-width: 400px)\n and\t(max-width: 600px) { div { color: red; } }</style><div>x</div>";
        let app = harness_at_width(html, Some(500.0));
        assert_eq!(host_of(&app, "x").style.fg, Color::from_hex(0xff0000));
    }

    #[test]
    fn stylesheet_rules_follow_unsupported_statements() {
        let app = harness(r#"<style>@charset "UTF-8"; div { color: red; }</style><div>x</div>"#);
        assert_eq!(host_of(&app, "x").style.fg, Color::from_hex(0xff0000));
    }

    #[test]
    fn stylesheet_text_is_parsed_as_css_without_html_markup() {
        let app = harness(r#"<style>/* 320 < 640 */ div { color: red; }</style><div>x</div>"#);
        assert_eq!(host_of(&app, "x").style.fg, Color::from_hex(0xff0000));
    }

    #[test]
    fn malformed_declarations_preserve_valid_cascaded_values() {
        let app = harness(
            r#"<style>div { width: 120px; height: 60px; background: blue; flex-direction: row; }</style>
            <div style="width: bad; height: bad; background: bad; flex-direction: bad">x</div>"#,
        );
        let style = host_of(&app, "x").style;
        assert_eq!(style.width, Some(120.0));
        assert_eq!(style.height, Some(60.0));
        assert_eq!(style.bg, Some(Color::from_hex(0x0000ff)));
        assert_eq!(style.direction, Direction::Row);
    }

    #[test]
    fn heading_font_size_and_horizontal_rule_height_are_styleable() {
        let app = harness(
            r#"<style>h1 { font-size: 18px; } hr { height: 4px; }</style>
            <h1>heading</h1><hr><h2>default</h2>"#,
        );
        assert_eq!(node_with_text(&app, "heading").style.font_size, 18.0);
        assert_eq!(node_with_text(&app, "default").style.font_size, 22.0);
        assert!(app
            .app
            .arena_snapshot()
            .iter()
            .any(|node| node.style.height == Some(4.0)));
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
    fn literal_ampersand_leaves_following_entity_intact() {
        let nodes = parse(r#"<p title="&&quot;">Fish &amp; chips & peas &lt; 12</p>"#).unwrap();
        let HtmlNode::Element(el) = &nodes[0] else {
            panic!("element")
        };
        assert_eq!(el.attr("title"), Some("&\""));
        assert_eq!(el.text_content(), "Fish & chips & peas < 12");
    }

    #[test]
    fn cascade_keeps_equal_specificity_source_order_after_media_filter() {
        let html = r#"<style>
            span { color: red; }
            @media (min-width: 500px) { span { color: blue; } }
        </style><div><span>tie</span></div>"#;
        let narrow = harness_at_width(html, Some(400.0));
        let wide = harness_at_width(html, Some(600.0));
        assert_eq!(
            node_with_text(&narrow, "tie").style.fg,
            Color::from_hex(0xff0000)
        );
        assert_eq!(
            node_with_text(&wide, "tie").style.fg,
            Color::from_hex(0x0000ff)
        );
    }

    #[test]
    fn input_paths_are_restored_after_nested_siblings() {
        let mut app = harness("<div><div><input></div><input></div><input>");
        for (path, text) in [("/0/0/0", "nested"), ("/0/1", "sibling"), ("/1", "root")] {
            app.app.model.state.text_input_mut(path).push_str(text);
        }
        app.frame(&FrameInput::default());
        let values: Vec<_> = app
            .app
            .arena_snapshot()
            .into_iter()
            .filter(|node| node.kind == Kind::TextInput)
            .map(|node| node.text)
            .collect();
        assert_eq!(values, ["nested", "sibling", "root"]);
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
