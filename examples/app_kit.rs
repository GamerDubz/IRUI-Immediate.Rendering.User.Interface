//! App building blocks working together, headless: a file tree, a command
//! palette, toasts, undo/redo and translated text. Run:
//!     cargo run --example app_kit            (English)
//!     cargo run --example app_kit -- pl      (Polish plurals)
//! It drives the UI like a user would and writes target/app_kit.ppm.
use irui::kit::{show_toasts, tree_view, CommandPalette, Toasts, TreeEvent, TreeState};
use irui::*;

const EN: &str = "\
title = Project
undo = Undo
redo = Redo
commands = Commands
opened = Opened {name}
open-count[one] = {count} file open
open-count[other] = {count} files open
";
const PL: &str = "\
title = Projekt
undo = Cofnij
redo = Ponów
commands = Polecenia
opened = Otwarto {name}
open-count[one] = {count} otwarty plik
open-count[few] = {count} otwarte pliki
open-count[many] = {count} otwartych plików
open-count[other] = {count} otwartego pliku
";
const COMMANDS: [&str; 3] = ["Close All", "Expand Tree", "Collapse Tree"];

fn node(id: u64) -> (&'static str, &'static [u64]) {
    match id {
        1 => ("src", &[2, 3, 4]),
        2 => ("main.rs", &[]),
        3 => ("app.rs", &[]),
        4 => ("view.rs", &[]),
        _ => ("README.md", &[]),
    }
}

struct Explorer {
    i18n: Localizer,
    tree: TreeState,
    palette: CommandPalette,
    toasts: Toasts,
    open: Vec<&'static str>,
    history: History<Vec<&'static str>>,
}

impl ImmediateApp for Explorer {
    fn ui(&mut self, ui: &mut Ui<'_, NoMsg>) {
        let t = |key: &str| self.i18n.tr(key, &[]);
        let (title, undo, redo, commands) = (t("title"), t("undo"), t("redo"), t("commands"));
        ui.column(
            Style::default().padding_all(12.0).gap(8.0).grow(1.0),
            |ui| {
                ui.label_styled(&title, Style::default().font_size(20.0));
                ui.row(Style::default().gap(6.0), |ui| {
                    if ui
                        .add(
                            Button::new(&undo)
                                .enabled(self.history.can_undo())
                                .focusable(true),
                        )
                        .clicked()
                    {
                        self.history.undo(&mut self.open);
                    }
                    if ui
                        .add(
                            Button::new(&redo)
                                .enabled(self.history.can_redo())
                                .focusable(true),
                        )
                        .clicked()
                    {
                        self.history.redo(&mut self.open);
                    }
                    if ui.button(&commands) {
                        self.palette.toggle();
                    }
                });
                match self.palette.show(ui, &COMMANDS) {
                    Some(0) => {
                        self.history.edit(&mut self.open, Vec::clear);
                    }
                    Some(1) => self.tree.expand_all([1]),
                    Some(2) => self.tree.collapse_all(),
                    _ => {}
                }
                let rows = self.tree.rows(&[1, 5], |id| node(id).1.iter().copied());
                if let Some(TreeEvent::Selected(id)) =
                    tree_view(ui, &mut self.tree, &rows, |id| node(id).0.to_owned())
                {
                    let name = node(id).0;
                    if self.history.edit(&mut self.open, |o| {
                        if !o.contains(&name) {
                            o.push(name)
                        }
                    }) {
                        let msg = self.i18n.tr("opened", &[("name", name.into())]);
                        self.toasts.success(msg);
                    }
                }
                let count = self
                    .i18n
                    .tr("open-count", &[("count", self.open.len().into())]);
                ui.label(&format!("{count}: {}", self.open.join(", ")));
                show_toasts(ui, &mut self.toasts);
            },
        );
    }
}

fn main() {
    let locale = std::env::args().nth(1).unwrap_or_else(|| "en".into());
    let mut i18n = Localizer::new(&locale);
    i18n.add(Catalog::parse("en", EN).expect("en catalog"));
    i18n.add(Catalog::parse("pl", PL).expect("pl catalog"));
    let model = Explorer {
        i18n,
        tree: TreeState::new(),
        palette: CommandPalette::new(),
        toasts: Toasts::new(),
        open: Vec::new(),
        history: History::new(100),
    };
    let mut h = TestHarness::<Immediate<Explorer>>::new(model, Size::new(420.0, 420.0));
    let commands = h.app.model.i18n.tr("commands", &[]);

    // Expand the tree from the command palette, open three files, undo one.
    h.click_text(&commands);
    h.type_text("expand");
    h.press(KeyAction::Enter);
    for f in ["main.rs", "app.rs", "view.rs"] {
        h.click_text(f);
    }
    let undo = h.app.model.i18n.tr("undo", &[]);
    h.click_text(&undo);
    h.frame(&FrameInput::default());
    assert_eq!(h.app.model.open, ["main.rs", "app.rs"]);
    assert!(h.app.model.i18n.missing().is_empty(), "untranslated keys");

    std::fs::create_dir_all("target").expect("target dir");
    h.app.write_ppm("target/app_kit.ppm").expect("write ppm");
    for line in h.texts() {
        println!("{line}");
    }
    println!(
        "wrote target/app_kit.ppm ({} toasts showing)",
        h.app.model.toasts.len()
    );
}
