//! Tasks: a small to-do app built the way a real IRUI app would be.
//!
//! It saves to a plain Markdown task list (`- [ ] Buy milk`) on a background
//! thread after every change, lets you drag tasks to reorder them, filter by
//! state, switch between the light and dark theme, and asks before clearing
//! finished tasks. It sleeps between events like every IRUI app.
//!
//! ```text
//! cargo run --example todo                 # open the window
//! cargo run --example todo -- my-list.md   # use a different file
//! cargo run --example todo -- --screenshots
//! ```
//!
//! The default list lives in `irui-tasks.md` in your home folder.
//! `--screenshots` runs headless and writes the README images to
//! `target/todo-*.ppm`.
use irui::*;
use std::path::{Path, PathBuf};

const SIZE: Size = Size { w: 560.0, h: 640.0 };
const FILTERS: [&str; 3] = ["All", "Active", "Done"];

#[derive(Clone, Debug, PartialEq)]
struct Item {
    id: u64,
    text: String,
    done: bool,
}

#[derive(Clone, Debug, PartialEq)]
enum SaveState {
    Saved,
    Saving,
    Failed(String),
}

struct Tasks {
    file: PathBuf,
    items: Vec<Item>,
    next_id: u64,
    draft: String,
    filter: usize,
    light: bool,
    confirm_clear: bool,
    save: SaveState,
    /// Bumped on every change so an older save finishing late can't mark
    /// a newer state as saved.
    revision: u64,
}

#[derive(Clone, Debug)]
enum Msg {
    Add,
    Toggle(u64),
    Delete(u64),
    /// Move the task with the first id to where the second one is.
    MoveBefore(u64, u64),
    MarkAllDone,
    AskClearDone,
    ClearDone,
    CancelClear,
    Saved(u64, Result<(), String>),
}

impl Tasks {
    fn open(file: PathBuf) -> Self {
        let items = std::fs::read_to_string(&file)
            .map(|s| parse(&s))
            .unwrap_or_default();
        let next_id = items.iter().map(|i| i.id + 1).max().unwrap_or(1);
        Self {
            file,
            items,
            next_id,
            draft: String::new(),
            filter: 0,
            light: false,
            confirm_clear: false,
            save: SaveState::Saved,
            revision: 0,
        }
    }

    fn left(&self) -> usize {
        self.items.iter().filter(|i| !i.done).count()
    }

    fn visible(&self, item: &Item) -> bool {
        match self.filter {
            1 => !item.done,
            2 => item.done,
            _ => true,
        }
    }

    /// Write the list to disk off the UI thread.
    fn save(&mut self) -> Task<Msg> {
        self.revision += 1;
        self.save = SaveState::Saving;
        let (rev, path, text) = (self.revision, self.file.clone(), render(&self.items));
        Task::spawn_blocking(
            move || write_atomic(&path, &text).map_err(|e| e.to_string()),
            move |r| Msg::Saved(rev, r),
        )
    }
}

/// One task per line, in Markdown task-list form.
fn render(items: &[Item]) -> String {
    items
        .iter()
        .map(|i| format!("- [{}] {}\n", if i.done { 'x' } else { ' ' }, i.text))
        .collect()
}

fn parse(text: &str) -> Vec<Item> {
    text.lines()
        .filter_map(|l| {
            let l = l.trim_start();
            let (done, rest) = match l.strip_prefix("- [ ] ") {
                Some(r) => (false, r),
                None => (true, l.strip_prefix("- [x] ").or(l.strip_prefix("- [X] "))?),
            };
            Some((done, rest.trim().to_owned()))
        })
        .filter(|(_, t)| !t.is_empty())
        .enumerate()
        .map(|(n, (done, text))| Item {
            id: n as u64 + 1,
            text,
            done,
        })
        .collect()
}

/// Write to a temporary file next to `path`, then rename it into place, so
/// a crash mid-write never leaves a half-written list.
fn write_atomic(path: &Path, text: &str) -> std::io::Result<()> {
    if let Some(dir) = path.parent().filter(|d| !d.as_os_str().is_empty()) {
        std::fs::create_dir_all(dir)?;
    }
    let tmp = path.with_extension("md.tmp");
    std::fs::write(&tmp, text)?;
    std::fs::rename(&tmp, path)
}

struct TasksApp;

impl Program for TasksApp {
    type Model = Tasks;
    type Msg = Msg;

    fn update(m: &mut Tasks, msg: Msg) -> Task<Msg> {
        match msg {
            Msg::Add => {
                let text = m.draft.trim().to_owned();
                if text.is_empty() {
                    return Task::none();
                }
                m.items.push(Item {
                    id: m.next_id,
                    text,
                    done: false,
                });
                m.next_id += 1;
                m.draft.clear();
                m.save()
            }
            Msg::Toggle(id) => {
                if let Some(i) = m.items.iter_mut().find(|i| i.id == id) {
                    i.done = !i.done;
                }
                m.save()
            }
            Msg::Delete(id) => {
                m.items.retain(|i| i.id != id);
                m.save()
            }
            Msg::MoveBefore(from, to) => {
                let Some(src) = m.items.iter().position(|i| i.id == from) else {
                    return Task::none();
                };
                if from == to {
                    return Task::none();
                }
                let item = m.items.remove(src);
                let dst = m
                    .items
                    .iter()
                    .position(|i| i.id == to)
                    .unwrap_or(m.items.len());
                m.items.insert(dst, item);
                m.save()
            }
            Msg::MarkAllDone => {
                m.items.iter_mut().for_each(|i| i.done = true);
                m.save()
            }
            Msg::AskClearDone => {
                m.confirm_clear = true;
                Task::none()
            }
            Msg::CancelClear => {
                m.confirm_clear = false;
                Task::none()
            }
            Msg::ClearDone => {
                m.confirm_clear = false;
                m.items.retain(|i| !i.done);
                m.save()
            }
            Msg::Saved(rev, result) => {
                if rev == m.revision {
                    m.save = match result {
                        Ok(()) => SaveState::Saved,
                        Err(e) => SaveState::Failed(e),
                    };
                }
                Task::none()
            }
        }
    }

    fn view(m: &mut Tasks, ui: &mut Ui<'_, Msg>) {
        ui.set_theme(if m.light {
            Theme::light()
        } else {
            Theme::dark()
        });
        let t = *ui.theme();
        ui.root_style(Style::default().padding_all(24.0).gap(t.space_lg));

        // Header: title, count, theme switch.
        ui.row(
            Style::default().align(Align::Center).gap(t.space_md),
            |ui| {
                ui.label_styled("Tasks", Style::default().font_size(28.0));
                let left = m.left();
                ui.label_fmt_styled(
                    format_args!("{left} left"),
                    Style::default().fg(t.text_muted).grow(1.0),
                );
                ui.toggle(&mut m.light, "Light");
                ui.tooltip("Switch between the dark and light theme");
            },
        );

        // New task: type and press Enter, or click Add.
        ui.row(
            Style::default().gap(t.space_md).align(Align::Center),
            |ui| {
                ui.text_input(
                    &mut m.draft,
                    "What needs doing?",
                    Style::default().grow(1.0),
                );
                let enter = ui.last_focused() && ui.input().key == Some(KeyAction::Enter);
                let can_add = !m.draft.trim().is_empty();
                if (ui
                    .add(Button::new("Add").enabled(can_add).focusable(true))
                    .clicked()
                    || enter)
                    && can_add
                {
                    ui.pending.push(Msg::Add);
                }
            },
        );

        ui.row(
            Style::default().align(Align::Center).gap(t.space_md),
            |ui| {
                ui.tabs(&mut m.filter, &FILTERS);
                ui.spacer(Style::default().grow(1.0));
                ui.menu_button("More", |ui| {
                    if ui.menu_item("Mark all done") {
                        ui.pending.push(Msg::MarkAllDone);
                    }
                    if ui.menu_item("Clear done...") {
                        ui.pending.push(Msg::AskClearDone);
                    }
                });
            },
        );

        // The list. Each row is both a drag source and a drop target, so a
        // task dropped on another lands just before it.
        let list = Style::default()
            .bg(t.surface)
            .border(t.border)
            .radius(t.radius_lg)
            .padding_all(t.space_sm)
            .gap(2.0)
            .grow(1.0);
        ui.column(list, |ui| {
            let shown: Vec<Item> = m.items.iter().filter(|i| m.visible(i)).cloned().collect();
            if shown.is_empty() {
                let empty = match (m.items.is_empty(), m.filter) {
                    (true, _) => "Nothing yet. Add your first task above.",
                    (_, 2) => "No finished tasks.",
                    _ => "All done!",
                };
                ui.label_styled(
                    empty,
                    Style::default().fg(t.text_muted).padding_all(t.space_lg),
                );
            }
            for item in &shown {
                ui.key(item.id);
                let row = Style::default().radius(t.radius_md);
                let dropped = ui.drop_target(row, |ui| {
                    let handle = Style::default()
                        .row()
                        .gap(t.space_md)
                        .align(Align::Center)
                        .padding(Edges::symmetric(t.space_md, 6.0));
                    ui.drag_source(item.id, handle, |ui| {
                        ui.label_styled("::", Style::default().fg(t.text_muted));
                        ui.tooltip("Drag to reorder");
                        let mut done = item.done;
                        let fg = if done { t.text_muted } else { t.text };
                        if ui.checkbox_styled(&mut done, &item.text, Style::default().fg(fg)) {
                            ui.pending.push(Msg::Toggle(item.id));
                        }
                        ui.spacer(Style::default().grow(1.0));
                        let del = Style::default()
                            .bg(Color::TRANSPARENT)
                            .fg(t.text_muted)
                            .padding(Edges::symmetric(8.0, 4.0));
                        ui.key(item.id);
                        if ui.add(Button::new("Delete").style(del)).clicked() {
                            ui.pending.push(Msg::Delete(item.id));
                        }
                    });
                });
                if let Some(from) = dropped {
                    ui.pending.push(Msg::MoveBefore(from, item.id));
                }
            }
        });

        // Footer: where the list lives and whether it is saved.
        let (status, color) = match &m.save {
            SaveState::Saved => ("Saved", t.text_muted),
            SaveState::Saving => ("Saving...", t.text_muted),
            SaveState::Failed(_) => ("Could not save", t.danger),
        };
        ui.row(Style::default().gap(t.space_md), |ui| {
            ui.label_styled(status, Style::default().fg(color).font_size(t.font_size_sm));
            if let SaveState::Failed(e) = &m.save {
                ui.tooltip(e);
            }
            let file = m.file.display().to_string();
            ui.label_styled(
                &file,
                Style::default().fg(t.text_muted).font_size(t.font_size_sm),
            );
        });

        if m.confirm_clear {
            let n = m.items.len() - m.left();
            ui.modal("Clear finished tasks?", |ui| {
                ui.label_fmt(format_args!(
                    "This removes {n} finished task{} from the list.",
                    if n == 1 { "" } else { "s" }
                ));
                ui.row(
                    Style::default().gap(t.space_md).justify(Justify::End),
                    |ui| {
                        let cancel = Style::default().bg(t.surface_raised).fg(t.text);
                        if ui.add(Button::new("Cancel").style(cancel)).clicked() {
                            ui.pending.push(Msg::CancelClear);
                        }
                        if ui
                            .add(Button::new("Clear").style(Style::default().bg(t.danger)))
                            .clicked()
                        {
                            ui.pending.push(Msg::ClearDone);
                        }
                    },
                );
            });
        }
    }
}

fn default_file() -> PathBuf {
    let home = std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .map(PathBuf::from)
        .unwrap_or_default();
    home.join("irui-tasks.md")
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.iter().any(|a| a == "--screenshots") {
        screenshots().expect("write screenshots");
        return;
    }
    let file = args
        .iter()
        .find(|a| !a.starts_with("--"))
        .map(PathBuf::from)
        .unwrap_or_else(default_file);
    #[cfg(feature = "window")]
    run::<TasksApp>(Tasks::open(file), "Tasks", SIZE).expect("open window");
    #[cfg(not(feature = "window"))]
    {
        let _ = file;
        eprintln!("the window needs the default `window` feature; try --screenshots");
        std::process::exit(2);
    }
}

fn sample(file: PathBuf) -> Tasks {
    let mut m = Tasks::open(file);
    m.items = parse(
        "- [ ] Write the release notes\n\
         - [x] Add light and dark themes\n\
         - [ ] Record the demo GIF\n\
         - [ ] Review the Win32 host PR\n\
         - [x] Fix the column layout bug\n",
    );
    m.next_id = 6;
    m
}

/// Render the README screenshots and the frames of the demo GIF.
fn screenshots() -> std::io::Result<()> {
    std::fs::create_dir_all("target/todo-gif")?;
    let file = PathBuf::from("target/todo-screenshot.md");
    for light in [false, true] {
        let mut app = App::<TasksApp>::new(
            Tasks {
                light,
                ..sample(file.clone())
            },
            SIZE,
        );
        app.frame(&FrameInput::default());
        app.frame(&FrameInput::default());
        let name = if light { "light" } else { "dark" };
        app.write_ppm(&format!("target/todo-{name}.ppm"))?;
    }

    // A short scripted session for the GIF: add a task, tick one off,
    // drag one to the top, filter, then switch theme.
    let mut h = TestHarness::<TasksApp>::new(sample(file), SIZE);
    let mut n = 0;
    let mut shot = |h: &mut TestHarness<TasksApp>, hold: usize| -> std::io::Result<()> {
        for _ in 0..hold {
            h.app.write_ppm(&format!("target/todo-gif/{n:03}.ppm"))?;
            n += 1;
        }
        Ok(())
    };
    let center = |r: Rect| Point::new(r.x + r.w / 2.0, r.y + r.h / 2.0);
    shot(&mut h, 4)?;
    h.click_text("What needs doing?");
    for word in ["Ship ", "the ", "demo ", "app"] {
        h.type_text(word);
        shot(&mut h, 1)?;
    }
    h.press(KeyAction::Enter);
    h.app.settle(std::time::Duration::from_secs(2));
    h.frame(&FrameInput::default());
    shot(&mut h, 4)?;
    h.click_text("Record the demo GIF");
    h.app.settle(std::time::Duration::from_secs(2));
    h.frame(&FrameInput::default());
    shot(&mut h, 4)?;
    // Grab the "::" handle at the left edge of the row, not the checkbox.
    let from = h.app.find_rect("Ship the demo app").map(center).unwrap();
    let to = h
        .app
        .find_rect("Write the release notes")
        .map(center)
        .unwrap();
    let x = 42.0;
    h.click_at(Point::new(x, from.y));
    for k in 1..=6 {
        let f = k as f32 / 6.0;
        let p = Point::new(x, from.y + (to.y - from.y) * f);
        h.frame(&FrameInput {
            mouse: Some(p),
            mouse_down: true,
            ..Default::default()
        });
        shot(&mut h, 1)?;
    }
    h.hover(Point::new(x, to.y));
    h.app.settle(std::time::Duration::from_secs(2));
    h.frame(&FrameInput::default());
    shot(&mut h, 4)?;
    h.click_text("Active");
    shot(&mut h, 4)?;
    h.click_text("All");
    h.click_text("Light");
    shot(&mut h, 6)?;
    println!("Wrote target/todo-dark.ppm, target/todo-light.ppm and target/todo-gif/*.ppm");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    fn temp_file(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("irui-todo-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        dir.join("tasks.md")
    }

    fn harness(name: &str) -> (TestHarness<TasksApp>, PathBuf) {
        let file = temp_file(name);
        (TestHarness::new(Tasks::open(file.clone()), SIZE), file)
    }

    fn settle(h: &mut TestHarness<TasksApp>) {
        assert!(h.app.settle(Duration::from_secs(5)));
        h.frame(&FrameInput::default());
    }

    #[test]
    fn parse_and_render_round_trip() {
        let text = "- [ ] One\n- [x] Two\nnot a task\n- [X] Three\n";
        let items = parse(text);
        assert_eq!(items.len(), 3);
        assert!(!items[0].done && items[1].done && items[2].done);
        assert_eq!(render(&items), "- [ ] One\n- [x] Two\n- [x] Three\n");
    }

    #[test]
    fn add_with_enter_saves_to_disk() {
        let (mut h, file) = harness("add");
        assert!(h.texts().iter().any(|t| t.starts_with("Nothing yet")));
        h.click_text("What needs doing?");
        h.type_text("Buy milk");
        h.press(KeyAction::Enter);
        settle(&mut h);
        assert_eq!(h.app.model.items.len(), 1);
        assert!(h.app.model.draft.is_empty());
        assert_eq!(h.app.model.save, SaveState::Saved);
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "- [ ] Buy milk\n");
        // Reopening reads it back.
        assert_eq!(Tasks::open(file).items[0].text, "Buy milk");
    }

    #[test]
    fn add_button_is_disabled_for_blank_input() {
        let (mut h, _) = harness("blank");
        h.click_text("What needs doing?");
        h.type_text("   ");
        h.click_text("Add");
        assert!(h.app.model.items.is_empty());
    }

    #[test]
    fn toggle_filter_and_delete() {
        let (mut h, file) = harness("toggle");
        h.app.model = sample(file.clone());
        h.frame(&FrameInput::default());
        h.click_text("Write the release notes");
        settle(&mut h);
        assert!(h.app.model.items[0].done);
        assert!(h.texts().iter().any(|t| t == "2 left"));
        h.click_text("Active");
        assert!(!h.texts().iter().any(|t| t == "Write the release notes"));
        h.click_text("All");
        let first_delete = h
            .app
            .accessibility_tree()
            .into_iter()
            .find(|n| n.label == "Delete")
            .unwrap();
        h.click_access(first_delete.id);
        settle(&mut h);
        assert_eq!(h.app.model.items.len(), 4);
        assert!(!std::fs::read_to_string(&file)
            .unwrap()
            .contains("release notes"));
    }

    #[test]
    fn drag_moves_a_task_before_another() {
        let (mut h, file) = harness("drag");
        h.app.model = sample(file);
        h.frame(&FrameInput::default());
        let center = |r: Rect| Point::new(r.x + 20.0, r.y + r.h / 2.0);
        let from = center(h.app.find_rect("Review the Win32 host PR").unwrap());
        let to = center(h.app.find_rect("Write the release notes").unwrap());
        let grab = Point::new(from.x - 40.0, from.y);
        h.click_at(grab);
        h.frame(&FrameInput {
            mouse: Some(Point::new(grab.x, (grab.y + to.y) / 2.0)),
            mouse_down: true,
            ..Default::default()
        });
        h.frame(&FrameInput {
            mouse: Some(Point::new(grab.x, to.y)),
            mouse_down: true,
            ..Default::default()
        });
        h.hover(Point::new(grab.x, to.y));
        settle(&mut h);
        assert_eq!(h.app.model.items[0].text, "Review the Win32 host PR");
        assert_eq!(h.app.model.items[1].text, "Write the release notes");
    }

    #[test]
    fn clear_done_asks_first() {
        let (mut h, file) = harness("clear");
        h.app.model = sample(file);
        h.frame(&FrameInput::default());
        h.click_text("More");
        h.click_text("Clear done...");
        assert!(h.texts().iter().any(|t| t.starts_with("This removes 2")));
        h.click_text("Cancel");
        assert_eq!(h.app.model.items.len(), 5);
        h.click_text("More");
        h.click_text("Clear done...");
        h.click_text("Clear");
        settle(&mut h);
        assert_eq!(h.app.model.items.len(), 3);
        assert!(h.app.model.items.iter().all(|i| !i.done));
    }

    #[test]
    fn a_failed_save_is_shown() {
        // A directory where the file should be makes the rename fail.
        let file = temp_file("fail");
        std::fs::create_dir_all(&file).unwrap();
        let mut h = TestHarness::<TasksApp>::new(Tasks::open(file), SIZE);
        h.click_text("What needs doing?");
        h.type_text("Doomed");
        h.press(KeyAction::Enter);
        settle(&mut h);
        assert!(matches!(h.app.model.save, SaveState::Failed(_)));
        assert!(h.texts().iter().any(|t| t == "Could not save"));
    }

    #[test]
    fn idle_frames_are_skipped() {
        let (mut h, file) = harness("idle");
        h.app.model = sample(file);
        h.frame(&FrameInput::default());
        h.frame(&FrameInput::default());
        assert!(h.frame(&FrameInput::default()).skipped);
    }
}
