//! Read-only grid with synthetic data. Run with --features window,clipboard.
use irui::*;

const SIZE: Size = Size { w: 648.0, h: 536.0 };
const ROWS: usize = 100_000;
const VISIBLE: usize = 10;
const ROW_H: f32 = 28.0;
const COLUMNS: [&str; 3] = ["ID", "Item", "Stock"];
const GRID_W: f32 = 624.0;
// Leave room for the column name, sort priority, and direction at minimum width.
const MIN_ID_WIDTH: f32 = 104.0;
const MIN_STOCK_WIDTH: f32 = 128.0;
const MAX_COLUMN_WIDTH: f32 = 200.0;

fn sku(id: usize) -> usize {
    1 + (id * 17) % ROWS
}
fn stock(id: usize) -> usize {
    (id * 73 + 19) % 1009
}
fn cells(id: usize) -> [String; 3] {
    [
        id.to_string(),
        format!("SKU {:06}", sku(id)),
        stock(id).to_string(),
    ]
}

struct Grid {
    order: Vec<usize>,
    sort: Vec<(usize, bool)>,
    selected: (usize, usize),
    scroll: f32,
    widths: [f64; 2],
    clipboard: Option<Box<dyn Clipboard>>,
    copy_status: &'static str,
}

impl Default for Grid {
    fn default() -> Self {
        Self {
            order: (1..=ROWS).collect(),
            sort: vec![(0, false)],
            selected: (1, 0),
            scroll: 0.0,
            widths: [0.4, 0.4],
            clipboard: None,
            copy_status: "",
        }
    }
}

impl Grid {
    fn first(&self) -> usize {
        (self.scroll / ROW_H) as usize
    }
    fn scroll_by(&mut self, px: f32) {
        self.scroll = (self.scroll + px).clamp(0.0, (ROWS - VISIBLE) as f32 * ROW_H);
    }
    fn sort_by(&mut self, col: usize, append: bool) {
        let priority = self.sort.iter().position(|&(c, _)| c == col);
        if append {
            if let Some(i) = priority {
                self.sort[i].1 = !self.sort[i].1;
            } else {
                self.sort.push((col, false));
            }
        } else {
            let desc = priority == Some(0) && !self.sort[0].1;
            self.sort.clear();
            self.sort.push((col, desc));
        }
        let value = |col, id| match col {
            0 => id,
            1 => sku(id),
            _ => stock(id),
        };
        self.order.sort_unstable_by(|&a, &b| {
            for &(col, desc) in &self.sort {
                let cmp = value(col, a).cmp(&value(col, b));
                if !cmp.is_eq() {
                    return if desc { cmp.reverse() } else { cmp };
                }
            }
            let cmp = a.cmp(&b);
            if self.sort[0].1 {
                cmp.reverse()
            } else {
                cmp
            }
        });
        let idx = self
            .order
            .iter()
            .position(|&id| id == self.selected.0)
            .unwrap();
        self.scroll = 0.0;
        self.scroll_by(idx as f32 * ROW_H);
    }
    fn column_widths(&self) -> [f32; 3] {
        let width = |min, fraction: f64| min + (MAX_COLUMN_WIDTH - min) * fraction as f32;
        let id = width(MIN_ID_WIDTH, self.widths[0]);
        let stock = width(MIN_STOCK_WIDTH, self.widths[1]);
        [id, GRID_W - id - stock, stock]
    }
    fn copy(&mut self) {
        if let Some(c) = &mut self.clipboard {
            self.copy_status = if c.set_text(&cells(self.selected.0).join("\t")) {
                "Copied row as TSV"
            } else {
                "Copy failed"
            };
        }
    }
}

enum Demo {}
impl Program for Demo {
    type Model = Grid;
    type Msg = ();
    fn update(_: &mut Grid, _: ()) -> Task<Self::Msg> {
        Task::none()
    }
    fn view(m: &mut Grid, ui: &mut Ui<'_, ()>) {
        let page = ROW_H * VISIBLE as f32;
        let cell = Style::default().height(ROW_H).padding_all(4.0);
        ui.root_style(
            Style::default()
                .padding_all(12.0)
                .gap(6.0)
                .bg(Color::from_hex(0x171d28)),
        );
        ui.label("Inventory | 100,000 synthetic records");
        ui.label("Headers sort. Shift+click or Shift+Enter adds a sort. Wheel scrolls.");
        ui.row(Style::default().gap(8.0), |ui| {
            if ui
                .add(
                    Button::new("Previous page")
                        .enabled(m.first() > 0)
                        .focusable(true),
                )
                .clicked()
            {
                m.scroll_by(-page);
            }
            if ui
                .add(
                    Button::new("Next page")
                        .enabled(m.first() < ROWS - VISIBLE)
                        .focusable(true),
                )
                .clicked()
            {
                m.scroll_by(page);
            }
            if ui
                .add(
                    Button::new("Copy row as TSV")
                        .enabled(m.clipboard.is_some())
                        .focusable(true),
                )
                .clicked()
            {
                m.copy();
            }
            ui.label(if m.clipboard.is_some() {
                m.copy_status
            } else {
                "Clipboard unavailable"
            });
        });
        for (col, val) in ["ID", "Stock"].into_iter().zip(&mut m.widths) {
            ui.row(Style::default().gap(8.0), |ui| {
                if ui
                    .add(
                        Button::new(format!("Decrease {col} width"))
                            .enabled(*val > 0.0)
                            .focusable(true),
                    )
                    .clicked()
                {
                    *val = (*val - 0.1).max(0.0);
                }
                if ui
                    .add(
                        Button::new(format!("Increase {col} width"))
                            .enabled(*val < 1.0)
                            .focusable(true),
                    )
                    .clicked()
                {
                    *val = (*val + 0.1).min(1.0);
                }
                *val = ui
                    .slider(*val, Style::default().width(118.0).height(18.0))
                    .1;
            });
        }
        let widths = m.column_widths();
        ui.row(Style::default(), |ui| {
            for (c, title) in COLUMNS.into_iter().enumerate() {
                let lbl = if let Some((i, &(_, desc))) =
                    m.sort.iter().enumerate().find(|&(_, &(col, _))| col == c)
                {
                    format!("{title} [{} {}]", i + 1, if desc { "desc" } else { "asc" })
                } else {
                    title.into()
                };
                if ui
                    .add(
                        Button::new(&lbl)
                            .enabled(true)
                            .focusable(true)
                            .style(cell.clone().width(widths[c])),
                    )
                    .clicked()
                {
                    m.sort_by(c, ui.input().mods.shift);
                }
            }
        });
        ui.column(Style::default().height(page), |ui| {
            m.scroll_by(ui.scroll_y());
            let start = m.first();
            for i in start..start + VISIBLE {
                let id = m.order[i];
                ui.key(id as u64);
                ui.row(Style::default().height(ROW_H), |ui| {
                    for (c, val) in cells(id).into_iter().enumerate() {
                        let bg = if m.selected == (id, c) {
                            0x25806d
                        } else if i % 2 == 0 {
                            0x273348
                        } else {
                            0x303e55
                        };
                        if ui
                            .add(
                                Button::new(&val)
                                    .enabled(true)
                                    .focusable(true)
                                    .style(cell.clone().width(widths[c]).bg(Color::from_hex(bg))),
                            )
                            .clicked()
                        {
                            (m.selected, m.copy_status) = ((id, c), "");
                        }
                    }
                });
            }
        });
        ui.label_fmt(format_args!(
            "Rows {}-{} | Selected record {} ({})",
            m.first() + 1,
            m.first() + VISIBLE,
            m.selected.0,
            COLUMNS[m.selected.1]
        ));
    }
}

#[cfg(feature = "window")]
fn main() {
    let model = Grid {
        #[cfg(feature = "clipboard")]
        clipboard: ArboardClipboard::new().map(|c| Box::new(c) as Box<dyn Clipboard>),
        ..Grid::default()
    };
    run_windowed::<Demo>(model, "IRUI Data Grid", SIZE).expect("open data grid");
}

#[cfg(not(feature = "window"))]
fn main() -> std::io::Result<()> {
    let mut app = App::<Demo>::new(Grid::default(), SIZE);
    app.frame(&FrameInput::default());
    std::fs::create_dir_all("target")?;
    app.write_ppm("target/data-grid.ppm")?;
    println!("Wrote target/data-grid.ppm. Add --features window,clipboard to interact.");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Arc, Mutex};

    #[derive(Clone, Default)]
    struct MemoryClipboard(Arc<Mutex<String>>);
    impl Clipboard for MemoryClipboard {
        fn get_text(&mut self) -> Option<String> {
            Some(self.0.lock().unwrap().clone())
        }
        fn set_text(&mut self, t: &str) -> bool {
            t.clone_into(&mut self.0.lock().unwrap());
            true
        }
    }

    fn item(g: &TestHarness<Demo>, id: usize) -> AccessNode {
        g.find_access(AccessRole::Button, &format!("SKU {:06}", sku(id)))
            .unwrap()
    }

    #[test]
    fn multi_sort_keeps_priority_selection_and_virtual_rows() {
        use std::cmp::Reverse;
        let mut g = TestHarness::<Demo>::new(
            Grid {
                widths: [0.0, 0.0],
                ..Grid::default()
            },
            SIZE,
        );
        assert!(g.click_text("SKU 000035"));
        let selected = item(&g, 2).id;
        assert!(g.click_text("Stock"));
        let shift = KeyMods {
            shift: true,
            ..Default::default()
        };
        let header = g.find_access(AccessRole::Button, "Item").unwrap();
        g.frame(&FrameInput {
            mouse: Some(Point::new(header.rect.x + 1.0, header.rect.y + 1.0)),
            click_edge: true,
            mods: shift,
            ..Default::default()
        });
        g.frame(&FrameInput::default());
        assert_eq!(g.app.model.sort, [(2, false), (1, false)]);
        let stock_header = g.find_access(AccessRole::Button, "Stock [1 asc]").unwrap();
        let sample = irui::core::measure_text_size("Stock [1 desc]", Style::default().font_size);
        assert!(stock_header.rect.w >= sample.w + 8.0);
        assert!(
            g.find_access(AccessRole::Button, "Item [2 asc]")
                .unwrap()
                .focused
        );
        assert!(g
            .app
            .model
            .order
            .windows(2)
            .all(|p| (stock(p[0]), sku(p[0])) <= (stock(p[1]), sku(p[1]))));

        g.press_with(KeyAction::Enter, shift);
        g.frame(&FrameInput::default());
        assert_eq!(g.app.model.sort, [(2, false), (1, true)]);
        g.find_access(AccessRole::Button, "Item [2 desc]").unwrap();
        assert!(g
            .app
            .model
            .order
            .windows(2)
            .all(|p| (stock(p[0]), Reverse(sku(p[0]))) <= (stock(p[1]), Reverse(sku(p[1])))));
        assert_eq!(g.app.model.selected, (2, 1));
        assert_eq!(item(&g, 2).id, selected);
        let inside = item(&g, 2).rect;
        let frame = g.frame(&FrameInput {
            mouse: Some(Point::new(inside.x + 1.0, inside.y + 1.0)),
            scroll_y: ROW_H,
            ..Default::default()
        });
        let first = g.app.model.first();
        let texts: Vec<_> = g
            .texts()
            .into_iter()
            .filter(|t| t.starts_with("SKU "))
            .collect();
        assert_eq!(
            texts,
            g.app.model.order[first..first + VISIBLE]
                .iter()
                .map(|&id| format!("SKU {:06}", sku(id)))
                .collect::<Vec<_>>()
        );
        assert!(frame.nodes < 100);

        assert!(g.click_text("ID"));
        assert_eq!(g.app.model.sort, [(0, false)]);
        assert_eq!(item(&g, 2).id, selected);
    }

    #[test]
    fn resize_sort_copy_and_virtual_scroll() {
        let mut g = TestHarness::<Demo>::new(Grid::default(), SIZE);
        let w =
            |g: &TestHarness<Demo>, c: &str| g.find_access(AccessRole::Button, c).unwrap().rect.w;
        for (col, cell) in [("ID", "1"), ("Stock", "92")] {
            let orig = w(&g, cell);
            for (dir, grow) in [("Increase", true), ("Decrease", false)] {
                let lbl = format!("{dir} {col} width");
                for _ in 0..g.access_nodes().len() {
                    if g.find_access(AccessRole::Button, &lbl)
                        .is_some_and(|n| n.focused)
                    {
                        break;
                    }
                    g.press(KeyAction::Tab);
                }
                let before = w(&g, cell);
                g.press(KeyAction::Enter);
                let after = w(&g, cell);
                assert!(after != before && (after > before) == grow);
            }
            assert_eq!(w(&g, cell), orig);
        }

        let clip = MemoryClipboard::default();
        let mut g = TestHarness::<Demo>::new(
            Grid {
                clipboard: Some(Box::new(clip.clone())),
                ..Default::default()
            },
            SIZE,
        );
        assert!(g.click_text("SKU 000035"));
        let before = item(&g, 2);
        assert!(before.focused);
        g.press(KeyAction::Tab);
        g.press(KeyAction::Enter);
        assert_eq!(g.app.model.selected, (2, 2));
        assert!(
            g.click_text("Stock") && item(&g, 2).id == before.id && g.app.model.first() > VISIBLE
        );
        assert!(g
            .app
            .model
            .order
            .windows(2)
            .all(|p| (stock(p[0]), p[0]) <= (stock(p[1]), p[1])));
        assert!(g.click_text("Stock [1 asc]") && item(&g, 2).id == before.id);
        assert!(g
            .app
            .model
            .order
            .windows(2)
            .all(|p| (stock(p[0]), p[0]) >= (stock(p[1]), p[1])));
        assert!(
            g.click_text("Copy row as TSV") && &*clip.0.lock().unwrap() == "2\tSKU 000035\t165"
        );

        let mut g = TestHarness::<Demo>::new(Grid::default(), SIZE);
        let sliders: Vec<_> = g
            .access_nodes()
            .into_iter()
            .filter(|n| n.role == AccessRole::Slider)
            .map(|n| n.rect)
            .collect();
        assert_eq!(sliders.len(), 2);
        let before_w = item(&g, 1).rect.w;
        let (mut first, mut seed) = (0usize, 0xC0FFEE_u32);
        for step in 0..40 {
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            let s = sliders[step % 2];
            g.drag(
                Point::new(s.x + 1.0, s.y + 2.0),
                Point::new(s.x + s.w * f32::from((seed >> 24) as u8) / 255.0, s.y + 2.0),
            );
            let inside = item(&g, first + 1).rect;
            let delta = match step {
                0 => ROWS as isize,
                1 => -(ROWS as isize),
                _ => ((seed >> 16) % 25) as isize - 12,
            };
            first = (first as isize + delta).clamp(0, (ROWS - VISIBLE) as isize) as usize;
            let st = g.frame(&FrameInput {
                mouse: Some(Point::new(inside.x + 1.0, inside.y + 1.0)),
                scroll_y: delta as f32 * ROW_H,
                ..Default::default()
            });
            assert!(
                g.app.model.first() == first && g.app.model.selected == (1, 0) && st.nodes < 100
            );
            let vis: Vec<_> = g
                .texts()
                .into_iter()
                .filter(|t| t.starts_with("SKU "))
                .collect();
            let exp: Vec<_> = (first + 1..=first + VISIBLE)
                .map(|id| format!("SKU {:06}", sku(id)))
                .collect();
            assert_eq!(vis, exp);
            let b = item(&g, first + 1).rect;
            assert!(b.w != before_w && b.right() <= SIZE.w && b.bottom() <= SIZE.h);
            let ftr = g
                .app
                .find_rect(&format!(
                    "Rows {}-{} | Selected record 1 (ID)",
                    first + 1,
                    first + VISIBLE
                ))
                .unwrap();
            assert!(ftr.right() <= SIZE.w && ftr.bottom() <= SIZE.h);
        }
        g.frame(&FrameInput {
            mouse: Some(Point::new(20.0, 20.0)),
            scroll_y: ROW_H,
            ..Default::default()
        });
        assert_eq!(g.app.model.first(), first);
    }
}
