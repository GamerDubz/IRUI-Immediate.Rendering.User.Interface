//! `Ui::text_view`: a virtualized editor and log viewer.
//!
//! Only the rows on screen become nodes, so cost per frame depends on the
//! view's height, not the document's length: a million-line log scrolls and
//! edits like a ten-line one. Positions are `(line, column)` pairs over any
//! [`Document`], so typing touches one line. Long lines are windowed
//! horizontally around the caret.

use super::*;
use irui_core::text_doc::{DocEdit, DocMotion, Document, Pos};
use irui_core::text_edit::nearest_boundary;

/// State of one [`Ui::text_view`]: the document plus caret, selection,
/// history and scroll position.
#[derive(Debug, Clone)]
pub struct TextView<D: Document> {
    /// The text being shown or edited.
    pub doc: D,
    /// Caret, selection and undo history.
    pub edit: DocEdit,
    /// Typing, paste, cut and undo change the document.
    pub editable: bool,
    /// Show a line-number gutter.
    pub line_numbers: bool,
    /// Keep showing the newest lines while the view is scrolled to the end.
    pub follow_tail: bool,
    first_line: usize,
    scroll_frac: f32,
    scroll_x: f32,
    seen_lines: usize,
    seen_dropped: u64,
    reveal: bool,
}

impl<D: Document> TextView<D> {
    /// An editor: editable, line numbers, no tail following.
    pub fn editor(doc: D) -> Self {
        let seen_dropped = doc.dropped_lines();
        Self {
            seen_lines: doc.line_count(),
            doc,
            edit: DocEdit::default(),
            editable: true,
            line_numbers: true,
            follow_tail: false,
            first_line: 0,
            scroll_frac: 0.0,
            scroll_x: 0.0,
            seen_dropped,
            reveal: false,
        }
    }
    /// A log viewer: read-only (select and copy still work), follows new
    /// lines while scrolled to the bottom.
    pub fn log(doc: D) -> Self {
        let first_line = doc.line_count(); // start at the tail
        Self {
            editable: false,
            follow_tail: true,
            first_line,
            ..Self::editor(doc)
        }
    }
    /// Index of the top visible line.
    pub fn first_visible_line(&self) -> usize {
        self.first_line
    }
    /// Scroll so `line` is at the top (clamped on the next frame).
    pub fn scroll_to_line(&mut self, line: usize) {
        self.first_line = line;
        self.scroll_frac = 0.0;
    }
    /// Put the caret at `p` and scroll it into view.
    pub fn set_cursor(&mut self, p: Pos) {
        self.edit.set_cursor(&self.doc, p, false);
        self.reveal = true;
    }
}

/// Row geometry shared by drawing and hit-testing.
struct Rows {
    top: f32,
    text_x: f32,
    text_w: f32,
    line_h: f32,
}

fn line_window(line: &str, scroll_x: f32, width: f32, m: &dyn Fn(&str) -> Size) -> (usize, usize) {
    let w = |b: usize| m(&line[..b]).w;
    if scroll_x <= 0.0 && w(line.len()) <= width {
        return (0, line.len());
    }
    let mut b0 = nearest_boundary(line, scroll_x, m);
    if w(b0) < scroll_x - 0.5 {
        b0 = line[b0..].chars().next().map_or(b0, |c| b0 + c.len_utf8());
    }
    let mut b1 = nearest_boundary(line, scroll_x + width, m);
    if w(b1) > scroll_x + width {
        b1 = line[..b1].char_indices().next_back().map_or(b0, |(i, _)| i);
    }
    (b0, b1.max(b0))
}

impl<'a, M> Ui<'a, M> {
    /// A virtualized text editor or log viewer over any [`Document`]. The
    /// height comes from `style.height` (default 320). Returns `true` when
    /// the document changed.
    #[track_caller]
    pub fn text_view<D: Document>(&mut self, tv: &mut TextView<D>, style: Style) -> bool {
        let fs = style.font_size;
        let line_h = (fs * 1.25).ceil();
        let h = style.height.unwrap_or(320.0).max(line_h + 2.0);
        let fg = style.fg;
        let mut outer = style;
        outer.height = Some(h);
        outer.direction = Direction::Column;
        outer.padding = Edges::all(1.0);
        outer.bg.get_or_insert(Color::from_hex(0x111118));
        outer.border.get_or_insert(Color::from_hex(0x3c3c48));
        let idx = self.push_node(Kind::Container, "", outer, 0.0, false);
        let id = self.arena.get(idx).id;
        let focused = self.focus_register(id);
        let prev = self.prev_rect(id);
        let inp = self.input;
        let measure = field_measure(self.text_cache, fs);
        let rows_n = (((h - 2.0) / line_h).floor() as usize).max(1);

        // The document dropped lines (capped log): keep caret and view on
        // the same text.
        let dropped = tv.doc.dropped_lines();
        if dropped > tv.seen_dropped {
            let n = usize::try_from(dropped - tv.seen_dropped).unwrap_or(usize::MAX);
            tv.edit.lines_dropped(n);
            tv.first_line = tv.first_line.saturating_sub(n);
            tv.seen_lines = tv.seen_lines.saturating_sub(n);
            tv.seen_dropped = dropped;
        }
        let total = tv.doc.line_count();
        if tv.follow_tail && total != tv.seen_lines && tv.first_line + rows_n >= tv.seen_lines {
            tv.first_line = total.saturating_sub(rows_n);
        }
        tv.seen_lines = total;

        let digits = (tv.seen_dropped + total as u64).max(1).ilog10() as usize + 1;
        let gutter = if tv.line_numbers {
            measure(&"9".repeat(digits)).w + 14.0
        } else {
            6.0
        };
        let rect = prev.unwrap_or(Rect::new(0.0, 0.0, 0.0, h));
        let geo = Rows {
            top: rect.y + 1.0,
            text_x: rect.x + 1.0 + gutter,
            text_w: (rect.w - 2.0 - gutter - 4.0).max(1.0),
            line_h,
        };
        let pos_at = |tv: &TextView<D>, p: Point| {
            let row = ((p.y - geo.top) / geo.line_h).max(0.0) as usize;
            let line = (tv.first_line + row).min(total - 1);
            let text = tv.doc.line(line);
            let col = nearest_boundary(&text, p.x - geo.text_x + tv.scroll_x, &measure);
            Pos::new(line, col)
        };

        // Wheel scrolls the view, not the caret.
        if prev.is_some_and(|r| inp.mouse.is_some_and(|m| r.contains(m)))
            && !inp.click_edge
            && inp.scroll_y.is_finite()
            && inp.scroll_y != 0.0
        {
            tv.scroll_frac += inp.scroll_y / line_h;
            let whole = tv.scroll_frac.trunc();
            tv.scroll_frac -= whole;
            tv.first_line = (tv.first_line as isize + whole as isize).max(0) as usize;
        }

        let mut changed = false;
        let before = (tv.edit.cursor(), tv.edit.anchor());
        tv.edit.clamp(&tv.doc);
        if focused {
            let mods = inp.mods;
            let pressed = inp.click_edge && prev.zip(inp.mouse).is_some_and(|(r, m)| r.contains(m));
            let dragging = !inp.click_edge && inp.mouse_down && *self.capture == Some(id);
            if let (true, Some(m)) = (pressed || dragging, inp.mouse) {
                let p = pos_at(tv, m);
                tv.edit.set_cursor(&tv.doc, p, dragging || mods.shift);
                if pressed {
                    *self.capture = Some(id);
                }
            }
            let composing = inp
                .ime_composition
                .as_deref()
                .is_some_and(|s| !s.is_empty());
            let ed = tv.editable;
            if !composing {
                if let Some(cmd) = inp.command {
                    match cmd {
                        EditCommand::SelectAll => tv.edit.select_all(&tv.doc),
                        EditCommand::Copy => {
                            if let Some(t) = tv.edit.selected_text(&tv.doc) {
                                self.clipboard_out = Some(t);
                            }
                        }
                        EditCommand::Cut if ed => {
                            if let Some(t) = tv.edit.cut(&mut tv.doc) {
                                (self.clipboard_out, changed) = (Some(t), true);
                            }
                        }
                        EditCommand::Undo if ed => changed |= tv.edit.undo(&mut tv.doc),
                        EditCommand::Redo if ed => changed |= tv.edit.redo(&mut tv.doc),
                        _ => {}
                    }
                }
                if let Some(k) = inp.key {
                    let motion = match k {
                        KeyAction::Left => Some(DocMotion::Left),
                        KeyAction::Right => Some(DocMotion::Right),
                        KeyAction::Up => Some(DocMotion::Up),
                        KeyAction::Down => Some(DocMotion::Down),
                        KeyAction::Home => Some(DocMotion::Home),
                        KeyAction::End => Some(DocMotion::End),
                        KeyAction::PageUp => Some(DocMotion::PageUp(rows_n.saturating_sub(1))),
                        KeyAction::PageDown => Some(DocMotion::PageDown(rows_n.saturating_sub(1))),
                        _ => None,
                    };
                    if let Some(mo) = motion {
                        tv.edit.move_caret(&tv.doc, mo, mods, &Seg);
                    }
                    match k {
                        KeyAction::Delete if ed => {
                            changed |= tv.edit.delete(&mut tv.doc, mods.word, &Seg)
                        }
                        KeyAction::Enter if ed => {
                            // Keep the current line's indentation.
                            let line = tv.doc.line(tv.edit.selection().0.line);
                            let indent = &line[..line.len() - line.trim_start().len()];
                            let s = format!("\n{indent}");
                            changed |= tv.edit.insert(&mut tv.doc, &s);
                        }
                        KeyAction::Tab if ed => changed |= tv.edit.insert(&mut tv.doc, "    "),
                        _ => {}
                    }
                }
                if inp.backspace && ed {
                    changed |= tv.edit.backspace(&mut tv.doc, mods.word, &Seg);
                }
                if ed && !inp.text.is_empty() {
                    changed |= tv.edit.insert(&mut tv.doc, &sanitize(&inp.text, false));
                }
            }
            if ed {
                if let Some(p) = &inp.paste {
                    changed |= tv.edit.paste(&mut tv.doc, &sanitize(p, true));
                }
                if let Some(c) = &inp.ime_commit {
                    changed |= tv.edit.paste(&mut tv.doc, &sanitize(c, true));
                }
            }
        }
        if *self.capture == Some(id) && !inp.mouse_down {
            *self.capture = None;
        }
        let total = tv.doc.line_count();
        tv.seen_lines = total;
        let caret = tv.edit.cursor();
        if (tv.edit.cursor(), tv.edit.anchor()) != before
            || changed
            || std::mem::take(&mut tv.reveal)
        {
            // Scroll the caret into view, both ways.
            if caret.line < tv.first_line {
                tv.first_line = caret.line;
            } else if caret.line >= tv.first_line + rows_n {
                tv.first_line = caret.line + 1 - rows_n;
            }
            let line = tv.doc.line(caret.line);
            let cx = measure(&line[..caret.col.min(line.len())]).w;
            if cx < tv.scroll_x {
                tv.scroll_x = (cx - geo.text_w / 3.0).max(0.0);
            } else if cx > tv.scroll_x + geo.text_w - 2.0 {
                tv.scroll_x = cx - geo.text_w * 2.0 / 3.0;
            }
        }
        tv.first_line = tv.first_line.min(total.saturating_sub(rows_n));
        if tv.first_line + rows_n >= total {
            tv.scroll_frac = tv.scroll_frac.min(0.0);
        }

        // Rows on screen only.
        self.push_frame(idx);
        let (sa, sb) = tv.edit.selection();
        let dim = Color::from_hex(0x6a6a78);
        let gutter_style = Style::default()
            .width(gutter)
            .font_size(fs)
            .fg(dim)
            .padding(Edges {
                left: 6.0,
                ..Edges::ZERO
            });
        let text_style = Style::default().font_size(fs).fg(fg);
        let end = (tv.first_line + rows_n).min(total);
        for line in tv.first_line..end {
            self.key(0x7465_7874_7669_6577 ^ line as u64);
            self.row(Style::default().height(line_h), |ui| {
                if tv.line_numbers {
                    let n = tv.seen_dropped + line as u64 + 1;
                    ui.label_styled(&n.to_string(), gutter_style.clone());
                } else {
                    ui.spacer(Style::default().width(gutter));
                }
                let text = tv.doc.line(line);
                let (b0, b1) = line_window(&text, tv.scroll_x, geo.text_w, &measure);
                let shown = &text[b0..b1];
                let li = ui.push_node(Kind::Label, shown, text_style.clone(), 0.0, false);
                let in_sel = sa != sb && sa.line <= line && line <= sb.line;
                let has_caret = focused && caret.line == line;
                // Every row carries a caret record (hidden when unused): it
                // also marks the label as one unwrapped line.
                {
                    let clip = |c: usize| (c.clamp(b0, b1) - b0) as u32;
                    let s = if line == sa.line { sa.col } else { 0 };
                    let e = if line == sb.line { sb.col } else { text.len() };
                    let (cursor, anchor) = if !in_sel && !has_caret {
                        (0, 0)
                    } else if !in_sel {
                        (clip(caret.col), clip(caret.col))
                    } else if has_caret && caret == sa {
                        (clip(s), clip(e))
                    } else {
                        (clip(e), clip(s))
                    };
                    ui.arena.get_mut(li).caret = Some(TextCaret {
                        cursor,
                        anchor,
                        hide_caret: !has_caret || caret.col < b0 || caret.col > b1,
                        select_eol: in_sel && line < sb.line && e >= b1,
                        ..Default::default()
                    });
                }
            });
        }
        self.stack.pop();
        if focused {
            let line = tv.doc.line(caret.line);
            let (b0, _) = line_window(&line, tv.scroll_x, geo.text_w, &measure);
            let x = geo.text_x + measure(&line[b0..caret.col.max(b0).min(line.len())]).w;
            let row = caret.line.saturating_sub(tv.first_line) as f32;
            self.ime_area = Some(Rect::new(x, geo.top + row * line_h, 1.5, line_h));
        }
        if focused {
            let s = &mut self.arena.get_mut(idx).style;
            s.border = Some(Color::from_hex(0x2e8bff));
        }
        self.access.insert(
            id,
            AccessInfo {
                role: if tv.editable {
                    AccessRole::TextInput
                } else {
                    AccessRole::Generic
                },
                label: format!("{} lines", total),
            },
        );
        changed
    }
}
