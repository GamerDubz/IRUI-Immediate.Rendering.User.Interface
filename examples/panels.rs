//! Two-pane companion to the component gallery with layout persistence.
//! Run: cargo run --features window --example panels -- [--layout FILE | --check-layout FILE]
use irui::*;
use std::{
    cell::Cell,
    fs::{self, File},
    io::{self, Read, Write},
    path::{Path, PathBuf},
    rc::Rc,
};

const SIZE: Size = Size { w: 720.0, h: 336.0 };
const DIVIDER: f32 = 12.0;
const MIN: u16 = 250;
const MAX: u16 = 750;
const VERSION: &str = "irui-panels-v1";
const LIMIT: u64 = 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Layout {
    split: u16,
    preview: bool,
    inspector: bool,
}
impl Default for Layout {
    fn default() -> Self {
        Self {
            split: 500,
            preview: true,
            inspector: true,
        }
    }
}

impl Layout {
    fn load(path: &Path) -> io::Result<Self> {
        let mut text = String::new();
        File::open(path)?
            .take(LIMIT + 1)
            .read_to_string(&mut text)?;
        if text.len() as u64 > LIMIT {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "oversized layout",
            ));
        }
        Self::parse(&text)
            .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "unknown layout"))
    }
    fn parse(text: &str) -> Option<Self> {
        let mut lines = text.lines();
        if lines.next()? != VERSION {
            return None;
        }
        let split = lines.next()?.strip_prefix("split=")?.parse::<u16>().ok()?;
        let (mut preview, mut inspector) = (false, false);
        for line in lines {
            match line {
                "panel=preview" => preview = true,
                "panel=inspector" => inspector = true,
                "" => {}
                l if l.strip_prefix("panel=").is_some_and(|id| !id.is_empty()) => {}
                _ => return None,
            }
        }
        Some(Self {
            split: split.clamp(MIN, MAX),
            preview: preview || !inspector,
            inspector,
        })
    }
    fn save(self, path: &Path) -> io::Result<()> {
        let mut tmp = path
            .file_name()
            .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "layout needs a file name"))?
            .to_os_string();
        tmp.push(format!(".{}.tmp", std::process::id()));
        let tmp = path.with_file_name(tmp);
        let mut f = File::options().write(true).create_new(true).open(&tmp)?;
        let res = (|| {
            writeln!(f, "{VERSION}\nsplit={}", self.split)?;
            if self.preview {
                writeln!(f, "panel=preview")?;
            }
            if self.inspector {
                writeln!(f, "panel=inspector")?;
            }
            f.sync_all()?;
            drop(f);
            fs::rename(&tmp, path)
        })();
        if res.is_err() {
            let _ = fs::remove_file(tmp);
        }
        res
    }
}

#[derive(Clone, Copy)]
struct Drag {
    x: f32,
    width: f32,
    split: f32,
}
struct Divider {
    ratio: Signal<u16>,
    drag: Rc<Cell<Option<Drag>>>,
}

impl CustomWidget for Divider {
    fn measure(&self, _: Size) -> Size {
        Size::new(DIVIDER, 0.0)
    }
    fn paint(&self, r: Rect, out: &mut Vec<DisplayItem>) {
        out.push(DisplayItem::Rect {
            rect: Rect::new(r.x + 4.0, r.y, 4.0, r.h),
            color: Color::from_hex(0x6599c8),
            radius: 2.0,
            border: None,
        });
    }
    fn on_event(&self, r: Rect, ev: &WidgetEvent) -> bool {
        if ev.clicked {
            let Some(p) = ev.mouse else { return false };
            let split = f32::from(self.ratio.peek());
            self.drag.set(Some(Drag {
                x: p.x,
                width: (r.x * 1000.0 / split).max(1.0),
                split,
            }));
        }
        if let (Some(d), Some(p)) = (self.drag.get(), ev.mouse) {
            self.ratio
                .set(((d.split + (p.x - d.x) * 1000.0 / d.width).round() as u16).clamp(MIN, MAX));
        }
        if ev.released {
            self.drag.set(None);
        }
        ev.dragging || ev.released
    }
    fn accessibility(&self) -> Option<AccessInfo> {
        Some(AccessInfo {
            role: AccessRole::Generic,
            label: "Panel divider".into(),
        })
    }
}

struct Panels {
    ratio: Signal<u16>,
    drag: Rc<Cell<Option<Drag>>>,
    preview: bool,
    inspector: bool,
    path: Option<PathBuf>,
    status: &'static str,
}

impl Panels {
    fn open(path: Option<PathBuf>) -> Self {
        let (l, status) = match path.as_deref().map(Layout::load) {
            Some(Ok(l)) => (l, "Restored layout"),
            Some(Err(e)) if e.kind() != io::ErrorKind::NotFound => {
                (Layout::default(), "Unreadable layout; using defaults")
            }
            _ => (Layout::default(), ""),
        };
        Self {
            ratio: Signal::new(l.split),
            drag: Default::default(),
            preview: l.preview,
            inspector: l.inspector,
            path,
            status,
        }
    }
    fn reload(&mut self) {
        let Some(p) = &self.path else { return };
        match Layout::load(p) {
            Ok(l) => {
                self.ratio.set(l.split);
                self.drag.set(None);
                (self.preview, self.inspector, self.status) =
                    (l.preview, l.inspector, "Reloaded layout");
            }
            Err(_) => self.status = "Could not reload layout. Check the file.",
        }
    }
}

enum Demo {}
impl Program for Demo {
    type Model = Panels;
    type Msg = ();
    fn update(_: &mut Panels, _: ()) -> Task<Self::Msg> {
        Task::none()
    }
    fn view(m: &mut Panels, ui: &mut Ui<'_, ()>) {
        ui.column(Style::default().grow(1.0), |ui| {
            ui.column(Style::default().padding_all(12.0).gap(6.0), |ui| {
                ui.row(Style::default().gap(8.0), |ui| {
                    if ui
                        .add(
                            Button::new(if m.preview {
                                "Hide Preview"
                            } else {
                                "Show Preview"
                            })
                            .enabled(m.inspector)
                            .focusable(true),
                        )
                        .clicked()
                    {
                        m.preview = !m.preview;
                    }
                    if ui
                        .add(
                            Button::new(if m.inspector {
                                "Hide Inspector"
                            } else {
                                "Show Inspector"
                            })
                            .enabled(m.preview)
                            .focusable(true),
                        )
                        .clicked()
                    {
                        m.inspector = !m.inspector;
                    }
                    let (split, both) = (m.ratio.peek(), m.preview && m.inspector);
                    if ui
                        .add(
                            Button::new("Shrink Preview")
                                .enabled(both && split > MIN)
                                .focusable(true),
                        )
                        .clicked()
                    {
                        m.ratio.set(split.saturating_sub(50).max(MIN));
                    }
                    if ui
                        .add(
                            Button::new("Grow Preview")
                                .enabled(both && split < MAX)
                                .focusable(true),
                        )
                        .clicked()
                    {
                        m.ratio.set((split + 50).min(MAX));
                    }
                });
                ui.row(Style::default().gap(8.0), |ui| {
                    let act = Style::default()
                        .height(44.0)
                        .padding(Edges::symmetric(10.0, 7.0));
                    if ui
                        .add(
                            Button::new("Save layout")
                                .enabled(m.path.is_some())
                                .focusable(true)
                                .style(act.clone()),
                        )
                        .clicked()
                    {
                        let l = Layout {
                            split: m.ratio.peek(),
                            preview: m.preview,
                            inspector: m.inspector,
                        };
                        m.status = if l.save(m.path.as_deref().unwrap()).is_ok() {
                            "Saved layout"
                        } else {
                            "Could not save layout"
                        };
                    }
                    if ui
                        .add(
                            Button::new("Reload layout")
                                .enabled(m.path.is_some())
                                .focusable(true)
                                .style(act.clone()),
                        )
                        .clicked()
                    {
                        m.reload();
                    }
                    if ui
                        .add(
                            Button::new("Reset layout")
                                .enabled(true)
                                .focusable(true)
                                .style(act),
                        )
                        .clicked()
                    {
                        m.ratio.set(Layout::default().split);
                        (m.preview, m.inspector, m.status) = (true, true, "Reset");
                    }
                });
                if !m.status.is_empty() {
                    ui.label(m.status);
                }
            });
            let ratio = f32::from(m.ratio.get());
            ui.row(Style::default().grow(1.0), |ui| {
                let panel = Style::default().width(0.0).padding_all(14.0);
                if m.preview {
                    ui.key(1);
                    ui.column(
                        panel.clone().grow(ratio).bg(Color::from_hex(0x203145)),
                        |ui| {
                            ui.label("Preview");
                        },
                    );
                }
                if m.preview && m.inspector {
                    ui.custom(
                        Box::new(Divider {
                            ratio: m.ratio.clone(),
                            drag: m.drag.clone(),
                        }),
                        Style::default().width(DIVIDER),
                    );
                }
                if m.inspector {
                    ui.key(2);
                    ui.column(
                        panel.grow(1000.0 - ratio).bg(Color::from_hex(0x29303a)),
                        |ui| {
                            ui.label("Inspector");
                        },
                    );
                }
            });
        });
    }
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut args = std::env::args_os().skip(1);
    let path = match (args.next(), args.next(), args.next()) {
        (None, None, None) => None,
        (Some(f), Some(p), None) if f == "--layout" => Some(PathBuf::from(p)),
        (Some(f), Some(p), None) if f == "--check-layout" => {
            let p = PathBuf::from(p);
            Layout::load(&p).map_err(|e| format!("{}: {e}", p.display()))?;
            println!("Layout file is valid.");
            return Ok(());
        }
        _ => return Err("usage: panels [--layout FILE | --check-layout FILE]".into()),
    };
    let model = Panels::open(path);
    #[cfg(feature = "window")]
    run_windowed::<Demo>(model, "IRUI Panel Layout", SIZE)?;
    #[cfg(not(feature = "window"))]
    {
        let mut app = App::<Demo>::new(model, SIZE);
        app.frame(&FrameInput::default());
        println!("Layout preview ready. Add --features window to interact.");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_drag_save_and_reload() {
        assert_eq!(
            Layout::parse("irui-panels-v1\nsplit=990\npanel=obsolete\npanel=inspector\n"),
            Some(Layout {
                split: MAX,
                preview: false,
                inspector: true
            })
        );
        assert_eq!(
            Layout::parse("irui-panels-v1\nsplit=375\npanel=obsolete\n"),
            Some(Layout {
                split: 375,
                preview: true,
                inspector: false
            })
        );
        assert!(
            Layout::parse("other-v2\nsplit=500\n").is_none()
                && Layout::parse("irui-panels-v1\nsplit=500\npanle=preview\n").is_none()
        );

        let dir = std::env::temp_dir().join(format!("irui-panels-test-{}", std::process::id()));
        fs::create_dir(&dir).unwrap();
        let path = dir.join("layout");
        let mut app = TestHarness::<Demo>::new(Panels::open(Some(path.clone())), SIZE);
        let div = app
            .find_access(AccessRole::Generic, "Panel divider")
            .unwrap();
        let insp_id = app.find_access(AccessRole::Text, "Inspector").unwrap().id;
        let (x, y) = (div.rect.x + div.rect.w * 0.5, div.rect.y + div.rect.h * 0.5);
        app.drag(Point::new(x, y), Point::new(x - 90.0, y));
        assert!(
            app.find_access(AccessRole::Generic, "Panel divider")
                .unwrap()
                .rect
                .x
                < div.rect.x - 70.0
        );
        assert!(
            app.click_text("Hide Preview")
                && app.find_access(AccessRole::Text, "Inspector").unwrap().id == insp_id
        );
        assert!(app.click_text("Save layout"));
        let split = app.app.model.ratio.peek();
        let mut restored = TestHarness::<Demo>::new(Panels::open(Some(path.clone())), SIZE);
        assert!(
            restored.app.model.ratio.peek() == split
                && restored.app.find_rect("Preview").is_none()
                && restored.app.find_rect("Inspector").is_some()
        );
        assert!(
            restored.click_text("Reset layout")
                && restored.click_text("Save layout")
                && Layout::load(&path).unwrap() == Layout::default()
        );

        fs::write(&path, "x".repeat(LIMIT as usize + 1)).unwrap();
        assert!(Layout::load(&path).is_err() && restored.click_text("Reload layout"));
        assert!(
            restored.app.find_rect("Preview").is_some() && restored.app.model.ratio.peek() == 500
        );

        fs::write(&path, "irui-panels-v1\nsplit=650\npanel=inspector\n").unwrap();
        let before = fs::read(&path).unwrap();
        let insp_id = restored
            .find_access(AccessRole::Text, "Inspector")
            .unwrap()
            .id;
        assert!(
            restored.click_text("Reload layout") && restored.app.find_rect("Preview").is_none()
        );
        assert_eq!(
            (
                restored
                    .find_access(AccessRole::Text, "Inspector")
                    .unwrap()
                    .id,
                restored.app.model.ratio.peek(),
                fs::read(&path).unwrap()
            ),
            (insp_id, 650, before)
        );

        restored.app.resize(Size::new(400.0, SIZE.h));
        restored.frame(&FrameInput::default());
        let r = restored.app.find_rect("Reload layout").unwrap();
        assert!(r.h >= 44.0 && r.right() <= 400.0);
        fs::write(&path, "irui-panels-v1\nsplit=350\npanle=preview\n").unwrap();
        assert!(
            restored.click_text("Reload layout")
                && restored.app.model.ratio.peek() == 650
                && restored.app.find_rect("Preview").is_none()
        );
        assert!(
            restored
                .app
                .find_rect("Could not reload layout. Check the file.")
                .unwrap()
                .right()
                <= 400.0
        );
        fs::remove_dir_all(dir).unwrap();
    }
}
