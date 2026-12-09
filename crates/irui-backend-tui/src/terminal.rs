//! ANSI terminal device (Ratatui-style): renders the scene as ANSI
//! escapes — rects become background-coloured cell runs, text is
//! written as real terminal text at cell coordinates (cell ≈ 8×16px
//! by default), wrapped with UAX#14 line-break opportunities.

use irui_core::core::*;
use irui_core::render::{Batch, DisplayItem, GpuDevice};
use std::fmt::Write as _;

/// Terminal backend (Ratatui-style): renders the scene as ANSI escapes —
/// rects become background-coloured cell runs, text is written as real
/// terminal text at cell coordinates (cell ≈ 8×16px by default).
#[derive(Clone, PartialEq)]
struct TermCell {
    ch: char,
    fg: (u8, u8, u8),
    bg: Option<(u8, u8, u8)>,
}
impl Default for TermCell {
    fn default() -> Self {
        Self {
            ch: ' ',
            fg: (255, 255, 255),
            bg: None,
        }
    }
}

fn terminal_char(ch: char) -> char {
    if ch == ' ' || ch.is_ascii_graphic() {
        ch
    } else {
        '?'
    }
}

pub struct TerminalDevice<W: std::io::Write> {
    pub out: W,
    pub cols: u16,
    pub rows: u16,
    pub cell_w: f32,
    pub cell_h: f32,
    prev: Vec<TermCell>,
    drawn_once: bool,
}
impl<W: std::io::Write> TerminalDevice<W> {
    pub fn new(out: W, cols: u16, rows: u16) -> Self {
        Self {
            out,
            cols,
            rows,
            cell_w: 8.0,
            cell_h: 16.0,
            prev: vec![TermCell::default(); cols as usize * rows as usize],
            drawn_once: false,
        }
    }
    /// Resize the cell grid (next draw repaints everything).
    pub fn resize(&mut self, cols: u16, rows: u16) {
        self.cols = cols;
        self.rows = rows;
        self.prev = vec![TermCell::default(); cols as usize * rows as usize];
        self.drawn_once = false;
    }
    fn cell_range(&self, rect: Rect) -> (u16, u16, u16, u16) {
        let x0 = (rect.x / self.cell_w).floor().clamp(0.0, self.cols as f32) as u16;
        let y0 = (rect.y / self.cell_h).floor().clamp(0.0, self.rows as f32) as u16;
        let x1 = (rect.right() / self.cell_w)
            .ceil()
            .clamp(0.0, self.cols as f32) as u16;
        let y1 = (rect.bottom() / self.cell_h)
            .ceil()
            .clamp(0.0, self.rows as f32) as u16;
        (
            x0.min(self.cols),
            y0.min(self.rows),
            x1.min(self.cols),
            y1.min(self.rows),
        )
    }
}
impl<W: std::io::Write> GpuDevice for TerminalDevice<W> {
    fn draw(&mut self, _batches: &[Batch], items: &[DisplayItem], interner: &Interner) {
        let mut grid = vec![TermCell::default(); self.cols as usize * self.rows as usize];
        let idx = |x: u16, y: u16, cols: u16| y as usize * cols as usize + x as usize;
        for item in items {
            match item {
                DisplayItem::Rect { rect, color, .. } => {
                    let (x0, y0, x1, y1) = self.cell_range(*rect);
                    for y in y0..y1 {
                        for x in x0..x1 {
                            grid[idx(x, y, self.cols)] = TermCell {
                                ch: ' ',
                                fg: (255, 255, 255),
                                bg: Some((color.r, color.g, color.b)),
                            };
                        }
                    }
                }
                DisplayItem::Text(t) => {
                    let (x0, y0, _, _) =
                        self.cell_range(Rect::new(t.origin.x, t.origin.y, 0.0, 0.0));
                    if x0 < self.cols && y0 < self.rows {
                        // UAX#14-aware wrapping: pack break-opportunity
                        // segments into rows (whole segment to the next
                        // row when it fits there); hard-split segments
                        // longer than a full row. (Was: clip at edge.)
                        let visual = visual_order(interner.resolve(t.text));
                        let text = visual.as_ref();
                        let mut prev = 0usize;
                        let mut breaks = unicode_linebreak::linebreaks(text);
                        let segments = std::iter::from_fn(|| {
                            let end = breaks
                                .next()
                                .map(|(i, _)| i)
                                .or_else(|| (prev < text.len()).then_some(text.len()))?;
                            let segment = &text[prev..end];
                            prev = end;
                            Some(segment)
                        });
                        let width = (self.cols - x0) as usize;
                        let mut row = y0;
                        let mut col = x0;
                        'outer: for seg in segments {
                            if col > x0 {
                                let len = seg.chars().take(width + 1).count();
                                if len > (self.cols - col) as usize && len <= width {
                                    row += 1;
                                    col = x0;
                                    if row >= self.rows {
                                        break 'outer;
                                    }
                                }
                            }
                            for ch in seg.chars() {
                                if col == self.cols {
                                    row += 1;
                                    col = x0;
                                    if row >= self.rows {
                                        break 'outer;
                                    }
                                }
                                grid[idx(col, row, self.cols)] = TermCell {
                                    ch: terminal_char(ch),
                                    fg: (t.color.r, t.color.g, t.color.b),
                                    bg: None,
                                };
                                col += 1;
                            }
                        }
                    }
                }
                DisplayItem::Image { rect, .. } => {
                    let (x0, y0, _, _) = self.cell_range(*rect);
                    if x0 < self.cols && y0 < self.rows {
                        grid[idx(x0, y0, self.cols)] = TermCell {
                            ch: '[',
                            fg: (255, 255, 255),
                            bg: Some((80, 80, 120)),
                        };
                    }
                }
            }
        }
        // Emit only changed cells (blit TUI-style present diffing).
        let mut s = String::new();
        if !self.drawn_once {
            s.push_str("\x1b[2J\x1b[H");
            self.drawn_once = true;
        }
        for y in 0..self.rows {
            for x in 0..self.cols {
                let i = idx(x, y, self.cols);
                if grid[i] != self.prev[i] {
                    let c = &grid[i];
                    let _ = write!(s, "\x1b[{};{}H", y + 1, x + 1);
                    let _ = match c.bg {
                        Some((r, g, b)) => write!(s, "\x1b[48;2;{r};{g};{b}m"),
                        None => write!(s, "\x1b[38;2;{};{};{}m", c.fg.0, c.fg.1, c.fg.2),
                    };
                    s.push(c.ch);
                }
            }
        }
        s.push_str("\x1b[0m");
        let _ = self.out.write_all(s.as_bytes());
        let _ = self.out.flush();
        self.prev = grid;
    }
}

/// Layer-4 contract: delegates to `GpuDevice::draw`; damage
/// rects accepted, cell-diff present makes unchanged cells free.
impl<W: std::io::Write> irui_core::backend::IRUIBackend for TerminalDevice<W> {
    type Error = core::convert::Infallible;
    type Input = irui_frontends::ui::FrameInput;
    fn render_frame(&mut self, frame: &irui_core::backend::Frame<'_>) -> Result<(), Self::Error> {
        GpuDevice::draw(self, frame.batches, frame.items, frame.interner);
        Ok(())
    }
    fn poll_events(&mut self, _out: &mut Vec<Self::Input>) -> Result<(), Self::Error> {
        // Events arrive via the crossterm runner (see `runner`).
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use irui_core::render::TextItem;
    #[test]
    fn terminal_cells_preserve_printable_ascii_and_other_scalars_fall_back() {
        for byte in 0..=255_u8 {
            let ch = char::from(byte);
            assert_eq!(
                terminal_char(ch),
                if (32..=126).contains(&byte) { ch } else { '?' }
            );
        }
        assert_eq!(terminal_char('世'), '?');
    }

    #[test]
    fn terminal_device_emits_ansi_with_text() {
        let mut inr = Interner::new();
        let tid = inr.get_or_intern("hello terminal");
        let items = vec![
            DisplayItem::Rect {
                rect: Rect::new(0.0, 0.0, 80.0, 16.0),
                color: Color::rgb(10, 20, 30),
                radius: 0.0,
                border: None,
            },
            DisplayItem::Text(TextItem {
                origin: Point::new(8.0, 0.0),
                text: tid,
                size: 14.0,
                color: Color::WHITE,
            }),
        ];
        let mut dev = TerminalDevice::new(Vec::<u8>::new(), 80, 24);
        dev.draw(&[], &items, &inr);
        let out1 = String::from_utf8(dev.out.clone()).unwrap();
        assert!(
            out1.contains("\x1b[48;2;10;20;30m"),
            "bg escape missing: {out1:?}"
        );
        assert!(out1.contains("\x1b[2J"), "first draw clears: {out1:?}");
        assert!(
            out1.contains('h') && out1.contains('o'),
            "text cells: {out1:?}"
        );
        dev.draw(&[], &items, &inr);
        let out2 = String::from_utf8(dev.out[out1.len()..].to_vec()).unwrap();
        assert!(
            !out2.contains("\x1b[2J"),
            "identical frame must not clear: {out2:?}"
        );
        assert!(
            out2.len() < 32,
            "identical frame emits ~nothing, got {out2:?}"
        );
    }

    #[test]
    fn long_text_wraps_at_linebreak_opportunities() {
        let mut inr = Interner::new();
        let tid = inr.get_or_intern("aaa bbb ccc ddd eee");
        let items = vec![DisplayItem::Text(TextItem {
            origin: Point::new(0.0, 0.0),
            text: tid,
            size: 14.0,
            color: Color::WHITE,
        })];
        // 10 cols: "aaa bbb " fits row 1; "ccc ddd " wraps to row 2.
        let mut dev = TerminalDevice::new(Vec::<u8>::new(), 10, 4);
        dev.draw(&[], &items, &inr);
        let out = String::from_utf8(dev.out.clone()).unwrap();
        assert!(
            out.contains("\x1b[2;1H"),
            "wrapped segment addressed row 2: {out:?}"
        );
        assert!(out.contains('c'), "wrapped text present: {out:?}");
    }

    #[test]
    fn irui_backend_renders_frame() {
        use irui_core::backend::{Frame, IRUIBackend};
        let mut inr = Interner::new();
        let tid = inr.get_or_intern("hi");
        let items = [DisplayItem::Text(TextItem {
            origin: Point::new(0.0, 0.0),
            text: tid,
            size: 14.0,
            color: Color::WHITE,
        })];
        let mut dev = TerminalDevice::new(Vec::<u8>::new(), 20, 4);
        let frame = Frame {
            items: &items,
            batches: &[],
            interner: &inr,
            damage_rects: &[],
        };
        dev.render_frame(&frame).unwrap();
        let out = String::from_utf8(dev.out.clone()).unwrap();
        assert!(
            out.contains('h') && out.contains('i'),
            "trait render: {out:?}"
        );
    }
}
