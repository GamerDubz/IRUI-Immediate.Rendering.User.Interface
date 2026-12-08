//! Two-pane companion to the component gallery, inspired by GPUI Shell's dock.
//! Run with `cargo run --features window --example panels -- --layout panels.layout`.
//! Drag the divider (or use the resize buttons), then choose Save layout.
//! After editing the file, choose Reload layout. Failed reloads leave the current
//! panels and split unchanged. Check a file without opening a window:
//! `cargo run --example panels -- --check-layout panels.layout`.
//! Without either flag the demo does not read or write a layout file.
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
    split: u16, // Left share in thousandths.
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
        let mut preview = false;
        let mut inspector = false;
        for line in lines {
            match line {
                "panel=preview" => preview = true,
                "panel=inspector" => inspector = true,
                "" => {}
                // A saved panel ID may no longer exist in this build.
                line if line.strip_prefix("panel=").is_some_and(|id| !id.is_empty()) => {}
                _ => return None,
            }
        }
        Some(Self {
            split: split.clamp(MIN, MAX),
            preview: preview || !inspector, // Never restore an empty workspace.
            inspector,
        })
    }

    fn save(self, path: &Path) -> io::Result<()> {
        let mut temporary = path
            .file_name()
            .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "layout needs a file name"))?
            .to_os_string();
        temporary.push(format!(".{}.tmp", std::process::id()));
        let temporary = path.with_file_name(temporary);
        let mut file = File::options()
            .write(true)
            .create_new(true)
            .open(&temporary)?;
        let result = (|| {
            writeln!(file, "{VERSION}\nsplit={}", self.split)?;
            if self.preview {
                writeln!(file, "panel=preview")?;
            }
            if self.inspector {
                writeln!(file, "panel=inspector")?;
            }
            file.sync_all()?;
            drop(file);
            fs::rename(&temporary, path)
        })();
        if result.is_err() {
            let _ = fs::remove_file(temporary);
        }
        result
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

    fn paint(&self, rect: Rect, out: &mut Vec<DisplayItem>) {
        out.push(DisplayItem::Rect {
            rect: Rect::new(rect.x + 4.0, rect.y, 4.0, rect.h),
            color: Color::from_hex(0x6599c8),
            radius: 2.0,
            border: None,
        });
    }

    fn on_event(&self, rect: Rect, event: &WidgetEvent) -> bool {
        if event.clicked {
            let Some(pointer) = event.mouse else {
                return false;
            };
            let split = f32::from(self.ratio.peek());
            // The split row begins at x = 0. Its left pane has no fixed width
            // and grows by exactly split/1000 of the width excluding the divider.
            self.drag.set(Some(Drag {
                x: pointer.x,
                width: (rect.x * 1000.0 / split).max(1.0),
                split,
            }));
        }
        if let (Some(drag), Some(pointer)) = (self.drag.get(), event.mouse) {
            let offset = (pointer.x - drag.x) * 1000.0 / drag.width;
            self.ratio
                .set(((drag.split + offset).round() as u16).clamp(MIN, MAX));
        }
        if event.released {
            self.drag.set(None);
        }
        event.dragging || event.released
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
        let (layout, status) = match path.as_deref().map(Layout::load) {
            Some(Ok(layout)) => (layout, "Restored layout"),
            Some(Err(error)) if error.kind() != io::ErrorKind::NotFound => {
                (Layout::default(), "Unreadable layout; using defaults")
            }
            _ => (Layout::default(), ""),
        };
        Self {
            ratio: Signal::new(layout.split),
            drag: Default::default(),
            preview: layout.preview,
            inspector: layout.inspector,
            path,
            status,
        }
    }

    fn reload(&mut self) {
        let Some(path) = &self.path else {
            return;
        };
        match Layout::load(path) {
            Ok(layout) => {
                self.ratio.set(layout.split);
                self.drag.set(None);
                self.preview = layout.preview;
                self.inspector = layout.inspector;
                self.status = "Reloaded layout";
            }
            Err(_) => self.status = "Could not reload layout. Check the file.",
        }
    }
}

enum Demo {}

impl Program for Demo {
    type Model = Panels;
    type Msg = ();

    fn update(_: &mut Panels, _: ()) {}

    fn view(model: &mut Panels, ui: &mut Ui<'_, ()>) {
        ui.column(Style::default().grow(1.0), |ui| {
            ui.column(Style::default().padding_all(12.0).gap(6.0), |ui| {
                ui.row(Style::default().gap(8.0), |ui| {
                    if ui.button_enabled(
                        if model.preview {
                            "Hide Preview"
                        } else {
                            "Show Preview"
                        },
                        model.inspector,
                    ) {
                        model.preview = !model.preview;
                    }
                    if ui.button_enabled(
                        if model.inspector {
                            "Hide Inspector"
                        } else {
                            "Show Inspector"
                        },
                        model.preview,
                    ) {
                        model.inspector = !model.inspector;
                    }
                    let split = model.ratio.peek();
                    let both = model.preview && model.inspector;
                    if ui.button_enabled("Shrink Preview", both && split > MIN) {
                        model.ratio.set(split.saturating_sub(50).max(MIN));
                    }
                    if ui.button_enabled("Grow Preview", both && split < MAX) {
                        model.ratio.set((split + 50).min(MAX));
                    }
                });
                ui.row(Style::default().gap(8.0), |ui| {
                    let action = Style::default()
                        .height(44.0)
                        .padding(Edges::symmetric(10.0, 7.0));
                    if ui.button_enabled_styled("Save layout", model.path.is_some(), action.clone())
                    {
                        let layout = Layout {
                            split: model.ratio.peek(),
                            preview: model.preview,
                            inspector: model.inspector,
                        };
                        model.status = if layout.save(model.path.as_deref().unwrap()).is_ok() {
                            "Saved layout"
                        } else {
                            "Could not save layout"
                        };
                    }
                    if ui.button_enabled_styled(
                        "Reload layout",
                        model.path.is_some(),
                        action.clone(),
                    ) {
                        model.reload();
                    }
                    if ui.button_enabled_styled("Reset layout", true, action) {
                        model.ratio.set(Layout::default().split);
                        model.preview = true;
                        model.inspector = true;
                        model.status = "Reset";
                    }
                });
                if !model.status.is_empty() {
                    ui.label(model.status);
                }
            });
            let ratio = f32::from(model.ratio.get());
            ui.row(Style::default().grow(1.0), |ui| {
                let panel = Style::default().width(0.0).padding_all(14.0);
                if model.preview {
                    ui.key(1);
                    ui.column(
                        panel.clone().grow(ratio).bg(Color::from_hex(0x203145)),
                        |ui| {
                            ui.label("Preview");
                        },
                    );
                }
                if model.preview && model.inspector {
                    ui.custom(
                        Box::new(Divider {
                            ratio: model.ratio.clone(),
                            drag: model.drag.clone(),
                        }),
                        Style::default().width(DIVIDER),
                    );
                }
                if model.inspector {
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
        (Some(flag), Some(path), None) if flag == "--layout" => Some(PathBuf::from(path)),
        (Some(flag), Some(path), None) if flag == "--check-layout" => {
            let path = PathBuf::from(path);
            Layout::load(&path).map_err(|error| format!("{}: {error}", path.display()))?;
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
    fn restores_known_panels_and_recovers_from_removed_ones() {
        let layout =
            Layout::parse("irui-panels-v1\nsplit=990\npanel=obsolete\npanel=inspector\n").unwrap();
        assert_eq!(
            layout,
            Layout {
                split: MAX,
                preview: false,
                inspector: true
            }
        );
        let layout = Layout::parse("irui-panels-v1\nsplit=375\npanel=obsolete\n").unwrap();
        assert_eq!(
            layout,
            Layout {
                split: 375,
                preview: true,
                inspector: false
            }
        );
        assert!(Layout::parse("other-v2\nsplit=500\n").is_none());
        assert!(Layout::parse("irui-panels-v1\nsplit=500\npanle=preview\n").is_none());
    }

    #[test]
    fn drag_and_visibility_survive_a_new_app() {
        let dir = std::env::temp_dir().join(format!("irui-panels-test-{}", std::process::id()));
        fs::create_dir(&dir).unwrap();
        let path = dir.join("layout");
        let mut app = TestHarness::<Demo>::new(Panels::open(Some(path.clone())), SIZE);
        let divider = app
            .find_access(AccessRole::Generic, "Panel divider")
            .unwrap();
        let inspector = app.find_access(AccessRole::Text, "Inspector").unwrap();
        let inspector_id = inspector.id;
        let x = divider.rect.x + divider.rect.w * 0.5;
        let y = divider.rect.y + divider.rect.h * 0.5;
        app.drag(Point::new(x, y), Point::new(x - 90.0, y));
        let after = app
            .find_access(AccessRole::Generic, "Panel divider")
            .unwrap();
        assert!(after.rect.x < divider.rect.x - 70.0, "{after:?}");
        assert!(app.click_text("Hide Preview"));
        assert_eq!(
            app.find_access(AccessRole::Text, "Inspector").unwrap().id,
            inspector_id
        );
        assert!(app.click_text("Save layout"));
        let split = app.app.model.ratio.peek();
        let mut restored = TestHarness::<Demo>::new(Panels::open(Some(path.clone())), SIZE);
        assert_eq!(restored.app.model.ratio.peek(), split);
        assert!(restored.app.find_rect("Preview").is_none());
        assert!(restored.app.find_rect("Inspector").is_some());
        assert!(restored.click_text("Reset layout"));
        assert!(restored.click_text("Save layout"));
        assert_eq!(Layout::load(&path).unwrap(), Layout::default());
        fs::write(&path, "x".repeat(LIMIT as usize + 1)).unwrap();
        assert!(Layout::load(&path).is_err());
        assert!(restored.click_text("Reload layout"));
        assert!(restored.app.find_rect("Preview").is_some());
        assert!(restored.app.find_rect("Inspector").is_some());
        assert_eq!(restored.app.model.ratio.peek(), 500);

        fs::write(&path, "irui-panels-v1\nsplit=650\npanel=inspector\n").unwrap();
        let before = fs::read(&path).unwrap();
        let inspector_id = restored
            .find_access(AccessRole::Text, "Inspector")
            .unwrap()
            .id;
        assert!(restored.click_text("Reload layout"));
        assert!(restored.app.find_rect("Preview").is_none());
        assert_eq!(
            restored
                .find_access(AccessRole::Text, "Inspector")
                .unwrap()
                .id,
            inspector_id
        );
        assert_eq!(restored.app.model.ratio.peek(), 650);
        assert_eq!(fs::read(&path).unwrap(), before);

        let compact_width = 400.0;
        restored.app.resize(Size::new(compact_width, SIZE.h));
        restored.frame(&FrameInput::default());
        let reload = restored.app.find_rect("Reload layout").unwrap();
        assert!(reload.h >= 44.0 && reload.right() <= compact_width);
        fs::write(&path, "irui-panels-v1\nsplit=350\npanle=preview\n").unwrap();
        assert!(restored.click_text("Reload layout"));
        assert_eq!(restored.app.model.ratio.peek(), 650);
        assert!(restored.app.find_rect("Preview").is_none());
        let status = restored
            .app
            .find_rect("Could not reload layout. Check the file.")
            .unwrap();
        assert!(
            status.right() <= compact_width,
            "reload status clipped: {status:?}"
        );
        fs::remove_dir_all(dir).unwrap();
    }
}
