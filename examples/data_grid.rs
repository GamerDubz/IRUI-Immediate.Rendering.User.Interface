//! Read-only grid with synthetic data. Run with --features window,clipboard.
use irui::*;

const SIZE: Size = Size { w: 648.0, h: 536.0 };
const ROWS: usize = 100_000;
const VISIBLE: usize = 10;
const ROW_H: f32 = 28.0;
const COLUMNS: [&str; 3] = ["ID", "Item", "Stock"];
const COLUMN_MIN: f32 = 100.0;
const COLUMN_SPAN: f32 = 100.0;
const WIDTH_STEP: f64 = 0.1;
const GRID_W: f32 = 624.0;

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
    sort: (usize, bool),
    selected: (usize, usize), // Record ID, not current row index.
    scroll: f32,
    widths: [f64; 2],
    clipboard: Option<Box<dyn Clipboard>>,
    copy_status: &'static str,
}

impl Default for Grid {
    fn default() -> Self {
        Self {
            order: (1..=ROWS).collect(),
            sort: (0, false),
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

    fn scroll_by(&mut self, pixels: f32) {
        self.scroll = (self.scroll + pixels).clamp(0.0, (ROWS - VISIBLE) as f32 * ROW_H);
    }

    fn sort_by(&mut self, column: usize) {
        let descending = self.sort.0 == column && !self.sort.1;
        self.sort = (column, descending);
        self.order.sort_unstable_by_key(|&id| {
            (
                match column {
                    0 => id,
                    1 => sku(id),
                    _ => stock(id),
                },
                id,
            )
        });
        if descending {
            self.order.reverse();
        }
        // Bring the same record back into view, even when its position changes.
        let index = self
            .order
            .iter()
            .position(|&id| id == self.selected.0)
            .unwrap();
        self.scroll = 0.0;
        self.scroll_by(index as f32 * ROW_H);
    }

    fn column_widths(&self) -> [f32; 3] {
        let id = COLUMN_MIN + COLUMN_SPAN * self.widths[0] as f32;
        let stock = COLUMN_MIN + COLUMN_SPAN * self.widths[1] as f32;
        [id, GRID_W - id - stock, stock]
    }

    fn copy(&mut self) {
        if let Some(clipboard) = &mut self.clipboard {
            // Synthetic values contain no tabs, quotes, or newlines.
            self.copy_status = if clipboard.set_text(&cells(self.selected.0).join("\t")) {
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

    fn update(_: &mut Grid, _: ()) {}

    fn view(model: &mut Grid, ui: &mut Ui<'_, ()>) {
        let page = ROW_H * VISIBLE as f32;
        let cell = Style::default().height(ROW_H).padding_all(4.0);
        ui.root_style(
            Style::default()
                .padding_all(12.0)
                .gap(6.0)
                .bg(Color::from_hex(0x171d28)),
        );
        ui.label("Inventory | 100,000 synthetic records");
        ui.label("Tab and Enter operate controls. Headers sort. Wheel scrolls rows.");
        ui.row(Style::default().gap(8.0), |ui| {
            if ui.button_enabled("Previous page", model.first() > 0) {
                model.scroll_by(-page);
            }
            if ui.button_enabled("Next page", model.first() < ROWS - VISIBLE) {
                model.scroll_by(page);
            }
            if ui.button_enabled("Copy row as TSV", model.clipboard.is_some()) {
                model.copy();
            }
            ui.label(if model.clipboard.is_some() {
                model.copy_status
            } else {
                "Clipboard unavailable"
            });
        });
        for (column, value) in ["ID", "Stock"].into_iter().zip(&mut model.widths) {
            ui.row(Style::default().gap(8.0), |ui| {
                if ui.button_enabled(&format!("Decrease {column} width"), *value > 0.0) {
                    *value = (*value - WIDTH_STEP).max(0.0);
                }
                if ui.button_enabled(&format!("Increase {column} width"), *value < 1.0) {
                    *value = (*value + WIDTH_STEP).min(1.0);
                }
                *value = ui
                    .slider(*value, Style::default().width(118.0).height(18.0))
                    .1;
            });
        }
        let widths = model.column_widths();
        ui.row(Style::default(), |ui| {
            for (column, title) in COLUMNS.into_iter().enumerate() {
                let title = if model.sort.0 == column {
                    format!("{title} [{}]", if model.sort.1 { "desc" } else { "asc" })
                } else {
                    title.into()
                };
                if ui.button_enabled_styled(&title, true, cell.clone().width(widths[column])) {
                    model.sort_by(column);
                }
            }
        });
        ui.column(Style::default().height(page), |ui| {
            model.scroll_by(ui.scroll_y());
            let start = model.first();
            for index in start..start + VISIBLE {
                let id = model.order[index];
                ui.key(id as u64);
                ui.row(Style::default().height(ROW_H), |ui| {
                    for (column, value) in cells(id).into_iter().enumerate() {
                        let color = if model.selected == (id, column) {
                            0x25806d
                        } else if index % 2 == 0 {
                            0x273348
                        } else {
                            0x303e55
                        };
                        if ui.button_enabled_styled(
                            &value,
                            true,
                            cell.clone()
                                .width(widths[column])
                                .bg(Color::from_hex(color)),
                        ) {
                            model.selected = (id, column);
                            model.copy_status = "";
                        }
                    }
                });
            }
        });
        ui.label_fmt(format_args!(
            "Rows {}-{} | Selected record {} ({})",
            model.first() + 1,
            model.first() + VISIBLE,
            model.selected.0,
            COLUMNS[model.selected.1]
        ));
    }
}

#[cfg(feature = "window")]
fn main() {
    let model = Grid {
        #[cfg(feature = "clipboard")]
        clipboard: ArboardClipboard::new()
            .map(|clipboard| Box::new(clipboard) as Box<dyn Clipboard>),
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

        fn set_text(&mut self, text: &str) -> bool {
            text.clone_into(&mut self.0.lock().unwrap());
            true
        }
    }

    fn item(grid: &TestHarness<Demo>, id: usize) -> AccessNode {
        grid.find_access(AccessRole::Button, &format!("SKU {:06}", sku(id)))
            .unwrap()
    }

    #[test]
    fn keyboard_resizes_both_columns() {
        let mut grid = TestHarness::<Demo>::new(Grid::default(), SIZE);
        let width = |grid: &TestHarness<Demo>, cell: &str| {
            grid.find_access(AccessRole::Button, cell).unwrap().rect.w
        };
        for (column, cell) in [("ID", "1"), ("Stock", "92")] {
            let original = width(&grid, cell);
            for (direction, should_grow) in [("Increase", true), ("Decrease", false)] {
                let label = format!("{direction} {column} width");
                let focused = |grid: &TestHarness<Demo>| {
                    grid.find_access(AccessRole::Button, &label)
                        .is_some_and(|node| node.focused)
                };
                for _ in 0..grid.access_nodes().len() {
                    if focused(&grid) {
                        break;
                    }
                    grid.press(KeyAction::Tab);
                }
                assert!(focused(&grid), "{label} must be reachable by Tab");
                let before = width(&grid, cell);
                grid.press(KeyAction::Enter);
                let after = width(&grid, cell);
                assert_ne!(after, before);
                assert_eq!(after > before, should_grow);
            }
            assert_eq!(width(&grid, cell), original);
        }
    }

    #[test]
    fn keyboard_selects_a_cell_and_copy_follows_the_record_after_sort() {
        let clipboard = MemoryClipboard::default();
        let mut grid = TestHarness::<Demo>::new(
            Grid {
                clipboard: Some(Box::new(clipboard.clone())),
                ..Grid::default()
            },
            SIZE,
        );
        assert!(grid.click_text("SKU 000035"));
        let before = item(&grid, 2);
        assert!(before.focused);
        grid.press(KeyAction::Tab);
        grid.press(KeyAction::Enter);
        assert_eq!(grid.app.model.selected, (2, 2));

        assert!(grid.click_text("Stock"));
        let after = item(&grid, 2);
        assert_eq!(before.id, after.id);
        assert_eq!(grid.app.model.selected, (2, 2));
        assert!(grid.app.model.first() > VISIBLE);
        assert!(grid
            .app
            .model
            .order
            .windows(2)
            .all(|p| { (stock(p[0]), p[0]) <= (stock(p[1]), p[1]) }));

        assert!(grid.click_text("Stock [asc]"));
        assert_eq!(item(&grid, 2).id, before.id);
        assert_eq!(grid.app.model.selected, (2, 2));
        assert!(grid
            .app
            .model
            .order
            .windows(2)
            .all(|p| { (stock(p[0]), p[0]) >= (stock(p[1]), p[1]) }));
        assert!(grid.click_text("Copy row as TSV"));
        assert_eq!(&*clipboard.0.lock().unwrap(), "2\tSKU 000035\t165");
    }

    #[test]
    fn seeded_resize_and_scroll_replay_builds_only_the_current_rows() {
        let mut grid = TestHarness::<Demo>::new(Grid::default(), SIZE);
        let sliders: Vec<_> = grid
            .access_nodes()
            .into_iter()
            .filter(|node| node.role == AccessRole::Slider)
            .map(|node| node.rect)
            .collect();
        assert_eq!(sliders.len(), 2);
        let before = item(&grid, 1).rect;
        let mut first = 0;
        let mut seed = 0xC0FFEE_u32;
        for step in 0..40 {
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            let slider = sliders[step % 2];
            let x = slider.x + slider.w * f32::from((seed >> 24) as u8) / 255.0;
            grid.drag(
                Point::new(slider.x + 1.0, slider.y + 2.0),
                Point::new(x, slider.y + 2.0),
            );
            let inside = item(&grid, first + 1).rect;
            let delta = match step {
                0 => ROWS as isize,
                1 => -(ROWS as isize),
                _ => ((seed >> 16) % 25) as isize - 12,
            };
            first = (first as isize + delta).clamp(0, (ROWS - VISIBLE) as isize) as usize;
            let stats = grid.frame(&FrameInput {
                mouse: Some(Point::new(inside.x + 1.0, inside.y + 1.0)),
                scroll_y: delta as f32 * ROW_H,
                ..FrameInput::default()
            });
            assert_eq!(grid.app.model.first(), first);
            assert_eq!(grid.app.model.selected, (1, 0));
            let visible: Vec<_> = grid
                .texts()
                .into_iter()
                .filter(|s| s.starts_with("SKU "))
                .collect();
            let expected: Vec<_> = (first + 1..=first + VISIBLE)
                .map(|id| format!("SKU {:06}", sku(id)))
                .collect();
            assert_eq!(visible, expected);
            let bounds = item(&grid, first + 1).rect;
            assert_ne!(bounds.w, before.w);
            assert!(bounds.right() <= SIZE.w && bounds.bottom() <= SIZE.h);
            let footer = format!(
                "Rows {}-{} | Selected record 1 (ID)",
                first + 1,
                first + VISIBLE
            );
            let footer = grid.app.find_rect(&footer).unwrap();
            assert!(footer.right() <= SIZE.w && footer.bottom() <= SIZE.h);
            assert!(stats.nodes < 100);
        }
        // The wheel over the toolbar must not move the grid.
        grid.frame(&FrameInput {
            mouse: Some(Point::new(20.0, 20.0)),
            scroll_y: ROW_H,
            ..FrameInput::default()
        });
        assert_eq!(grid.app.model.first(), first);
    }
}
