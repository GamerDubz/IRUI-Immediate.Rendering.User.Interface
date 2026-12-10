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
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

const SIZE: Size = Size { w: 560.0, h: 640.0 };
const ROOT_PADDING: f32 = 24.0;
const CONTROL_HEIGHT: f32 = 44.0;
const FOOTER_HEIGHT: f32 = 24.0;
const ROW_HEIGHT: f32 = CONTROL_HEIGHT + 4.0;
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
    scroll: ScrollController,
    light: bool,
    confirm_clear: bool,
    save: SaveState,
    /// Bumped on every change so an older save finishing late can't mark
    /// a newer state as saved.
    revision: u64,
    persisted: Arc<Mutex<PersistedList>>,
}

struct PersistedList {
    revision: u64,
    text: Option<String>,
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
    fn open(file: PathBuf) -> io::Result<Self> {
        let open = || {
            let text = read_list(&file)?;
            let items = parse(text.as_deref().unwrap_or_default())?;
            Ok::<_, io::Error>((text, items))
        };
        let (text, items) = open().map_err(|error| {
            io::Error::new(error.kind(), format!("open {}: {error}", file.display()))
        })?;
        let next_id = items.len() as u64 + 1;
        Ok(Self {
            file,
            items,
            next_id,
            draft: String::new(),
            filter: 0,
            scroll: ScrollController::new(ROW_HEIGHT),
            light: false,
            confirm_clear: false,
            save: SaveState::Saved,
            revision: 0,
            persisted: Arc::new(Mutex::new(PersistedList { revision: 0, text })),
        })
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

    fn save(&mut self) -> Task<Msg> {
        self.revision += 1;
        if self.save == SaveState::Saving {
            return Task::none();
        }
        self.start_save()
    }

    fn start_save(&mut self) -> Task<Msg> {
        self.save = SaveState::Saving;
        let (revision, path, text) = (self.revision, self.file.clone(), render(&self.items));
        let persisted = Arc::clone(&self.persisted);
        Task::spawn_blocking(
            move || persist(&path, text, revision, &persisted).map_err(|error| error.to_string()),
            move |result| Msg::Saved(revision, result),
        )
    }
}

impl Drop for Tasks {
    fn drop(&mut self) {
        // The event loop can close before it handles the pending save reply.
        if self.save == SaveState::Saving {
            if let Err(error) = persist(
                &self.file,
                render(&self.items),
                self.revision,
                &self.persisted,
            ) {
                eprintln!("Could not save {}: {error}", self.file.display());
            }
        }
    }
}

/// One task per line, in Markdown task-list form.
fn render(items: &[Item]) -> String {
    items
        .iter()
        .map(|i| format!("- [{}] {}\n", if i.done { 'x' } else { ' ' }, i.text))
        .collect()
}

fn parse(text: &str) -> io::Result<Vec<Item>> {
    let mut items = Vec::new();
    for (index, line) in text.lines().enumerate() {
        if line.trim().is_empty() {
            continue;
        }
        let task = line
            .strip_prefix("- [ ] ")
            .map(|text| (false, text))
            .or_else(|| {
                line.strip_prefix("- [x] ")
                    .or_else(|| line.strip_prefix("- [X] "))
                    .map(|text| (true, text))
            });
        let (done, task) = task
            .filter(|(_, task)| !task.trim().is_empty())
            .ok_or_else(|| {
                io::Error::new(
                    io::ErrorKind::InvalidData,
                    format!(
                        "line {} is not a task. Choose a plain Markdown task list",
                        index + 1
                    ),
                )
            })?;
        items.push(Item {
            id: items.len() as u64 + 1,
            text: task.to_owned(),
            done,
        });
    }
    Ok(items)
}

fn read_list(path: &Path) -> io::Result<Option<String>> {
    match std::fs::read_to_string(path) {
        Ok(text) => Ok(Some(text)),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error),
    }
}

fn persist(
    path: &Path,
    text: String,
    revision: u64,
    saved: &Mutex<PersistedList>,
) -> io::Result<()> {
    let mut saved = saved
        .lock()
        .map_err(|_| io::Error::other("list writer stopped"))?;
    if revision <= saved.revision {
        return Ok(());
    }
    let dir = path
        .parent()
        .filter(|dir| !dir.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    std::fs::create_dir_all(dir)?;
    let mut staged = tempfile::NamedTempFile::new_in(dir)?;
    staged.write_all(text.as_bytes())?;
    staged.as_file().sync_all()?;
    let staged = staged.into_temp_path();
    if read_list(path)? != saved.text {
        return Err(io::Error::other(
            "the list changed on disk. Reopen it before editing",
        ));
    }
    if saved.text.is_some() {
        staged.persist(path)?;
    } else {
        staged.persist_noclobber(path)?;
    }
    saved.text = Some(text);
    saved.revision = revision;
    Ok(())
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
            Msg::Saved(revision, result) => {
                if revision != m.revision {
                    return m.start_save();
                }
                m.save = match result {
                    Ok(()) => SaveState::Saved,
                    Err(error) => SaveState::Failed(error),
                };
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
        ui.root_style(Style::default().padding_all(ROOT_PADDING).gap(t.space_lg));
        let controls = Style::default().height(CONTROL_HEIGHT).align(Align::Center);
        let page_height = ui.viewport().unwrap_or(SIZE).h
            - 2.0 * (ROOT_PADDING + t.space_sm)
            - 4.0 * t.space_lg
            - 3.0 * CONTROL_HEIGHT
            - FOOTER_HEIGHT;

        // Header: title, count, theme switch.
        ui.row(controls.clone().gap(t.space_md), |ui| {
            ui.label_styled("Tasks", Style::default().font_size(28.0));
            let left = m.left();
            ui.label_fmt_styled(
                format_args!("{left} left"),
                Style::default().fg(t.text_muted).grow(1.0),
            );
            ui.toggle(&mut m.light, "Light");
            ui.tooltip("Switch between the dark and light theme");
        });

        // New task: type and press Enter, or click Add.
        ui.row(controls.clone().gap(t.space_md), |ui| {
            let input = ui.add(
                TextEdit::singleline(&mut m.draft)
                    .hint_text("What needs doing?")
                    .style(Style::default().grow(1.0)),
            );
            let can_add = !m.draft.trim().is_empty();
            let add = ui.add(Button::new("Add").enabled(can_add));
            if (add.clicked() || input.submitted()) && can_add {
                ui.pending.push(Msg::Add);
            }
        });

        ui.row(controls.gap(t.space_md), |ui| {
            let previous_filter = m.filter;
            ui.tabs(&mut m.filter, &FILTERS);
            if previous_filter != m.filter {
                m.scroll.scroll_to_row(0);
            }
            ui.spacer(Style::default().grow(1.0));
            ui.menu_button("More", |ui| {
                if ui.menu_item("Mark all done") {
                    ui.pending.push(Msg::MarkAllDone);
                }
                if ui.menu_item("Clear done...") {
                    ui.pending.push(Msg::AskClearDone);
                }
            });
        });

        // The list. Each row is both a drag source and a drop target, so a
        // task dropped on another lands just before it.
        let list = Style::default()
            .bg(t.surface)
            .border(t.border)
            .radius(t.radius_lg)
            .shadow(Shadow::soft())
            .padding_all(t.space_sm)
            .grow(1.0);
        ui.column(list, |ui| {
            let shown: Vec<&Item> = m.items.iter().filter(|item| m.visible(item)).collect();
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
                return;
            }
            ui.virtual_scroll(
                &mut m.scroll,
                shown.len(),
                page_height,
                |index| shown[index].id,
                |id| shown.iter().position(|item| item.id == id),
                |ui, index, _| {
                    let item = shown[index];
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
                            if ui
                                .add(Button::new("Delete").style(del).focusable(true))
                                .clicked()
                            {
                                ui.pending.push(Msg::Delete(item.id));
                            }
                        });
                    });
                    if let Some(from) = dropped {
                        ui.pending.push(Msg::MoveBefore(from, item.id));
                    }
                },
            );
        });

        // Footer: where the list lives and whether it is saved.
        let (status, color) = match &m.save {
            SaveState::Saved => ("Saved", t.text_muted),
            SaveState::Saving => ("Saving...", t.text_muted),
            SaveState::Failed(_) => ("Could not save", t.danger),
        };
        ui.row(
            Style::default().height(FOOTER_HEIGHT).gap(t.space_md),
            |ui| {
                ui.label_styled(status, Style::default().fg(color).font_size(t.font_size_sm));
                if let SaveState::Failed(e) = &m.save {
                    ui.tooltip(e);
                }
                let path = m.file.display().to_string();
                let name = m
                    .file
                    .file_name()
                    .and_then(std::ffi::OsStr::to_str)
                    .unwrap_or(&path);
                ui.label_styled(
                    name,
                    Style::default().fg(t.text_muted).font_size(t.font_size_sm),
                );
                ui.tooltip(&path);
            },
        );

        if m.confirm_clear {
            if ui.escape_pressed() {
                ui.pending.push(Msg::CancelClear);
            }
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
                        if ui
                            .add(Button::new("Cancel").style(cancel).focusable(true))
                            .clicked()
                        {
                            ui.pending.push(Msg::CancelClear);
                        }
                        let clear = Button::new("Clear")
                            .style(Style::default().bg(t.danger))
                            .focusable(true);
                        if ui.add(clear).clicked() {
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

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.iter().any(|a| a == "--screenshots") {
        screenshots()?;
        return Ok(());
    }
    let file = args
        .iter()
        .find(|a| !a.starts_with("--"))
        .map(PathBuf::from)
        .unwrap_or_else(default_file);
    #[cfg(feature = "window")]
    {
        run::<TasksApp>(Tasks::open(file)?, "Tasks", SIZE)
    }
    #[cfg(not(feature = "window"))]
    {
        let _ = file;
        Err(
            io::Error::other("the window needs the default window feature; try --screenshots")
                .into(),
        )
    }
}

fn sample(file: PathBuf) -> Tasks {
    let mut m = Tasks::open(file).expect("open an empty screenshot or test list");
    m.items = parse(
        "- [ ] Write the release notes\n\
         - [x] Add light and dark themes\n\
         - [ ] Record the demo GIF\n\
         - [ ] Review the Win32 host PR\n\
         - [x] Fix the column layout bug\n",
    )
    .expect("valid sample task list");
    m.next_id = 6;
    m
}

/// Render the README screenshots and the frames of the demo GIF.
fn screenshots() -> std::io::Result<()> {
    std::fs::create_dir_all("target/todo-gif")?;
    let directory = tempfile::tempdir()?;
    let file = directory.path().join("tasks.md");
    #[cfg(feature = "shaped-text")]
    let text_sys = std::rc::Rc::new(CosmicTextSystem::new());
    for light in [false, true] {
        let mut model = sample(file.clone());
        model.light = light;
        let mut app = App::<TasksApp>::new(model, SIZE);
        #[cfg(feature = "shaped-text")]
        app.set_text_system(text_sys.clone());
        app.set_scale_factor(2.0);
        app.frame(&FrameInput::default());
        app.frame(&FrameInput::default());
        let name = if light { "light" } else { "dark" };
        app.write_ppm(&format!("target/todo-{name}.ppm"))?;
    }

    // A short scripted session for the GIF: add a task, tick one off,
    // drag one to the top, filter, then switch theme.
    let mut h = TestHarness::<TasksApp>::new(sample(file), SIZE);
    #[cfg(feature = "shaped-text")]
    h.app.set_text_system(text_sys);
    h.app.frame(&FrameInput::default());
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

    fn harness() -> (TestHarness<TasksApp>, tempfile::TempDir, PathBuf) {
        let directory = tempfile::tempdir().unwrap();
        let file = directory.path().join("tasks.md");
        (
            TestHarness::new(Tasks::open(file.clone()).unwrap(), SIZE),
            directory,
            file,
        )
    }

    fn settle(h: &mut TestHarness<TasksApp>) {
        assert!(h.app.settle(Duration::from_secs(5)));
        h.frame(&FrameInput::default());
    }

    #[test]
    fn parse_and_render_round_trip() {
        let text = "- [ ] One\n- [x] Two\n\n- [X] Three\n";
        let items = parse(text).unwrap();
        assert_eq!(items.len(), 3);
        assert!(!items[0].done && items[1].done && items[2].done);
        assert_eq!(render(&items), "- [ ] One\n- [x] Two\n- [x] Three\n");
    }

    #[test]
    fn add_with_enter_saves_to_disk() {
        let (mut h, _directory, file) = harness();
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
        assert_eq!(Tasks::open(file).unwrap().items[0].text, "Buy milk");
    }

    #[test]
    fn add_button_is_disabled_for_blank_input() {
        let (mut h, _directory, _) = harness();
        h.click_text("What needs doing?");
        h.type_text("   ");
        h.click_text("Add");
        assert!(h.app.model.items.is_empty());
    }

    #[test]
    fn toggle_filter_and_delete() {
        let (mut h, _directory, file) = harness();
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
        let (mut h, _directory, file) = harness();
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
        let (mut h, _directory, file) = harness();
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
        let (mut h, _directory, file) = harness();
        // Make the path unwritable after the app has opened.
        std::fs::create_dir(&file).unwrap();
        h.click_text("What needs doing?");
        h.type_text("Doomed");
        h.press(KeyAction::Enter);
        settle(&mut h);
        assert!(matches!(h.app.model.save, SaveState::Failed(_)));
        assert!(h.texts().iter().any(|t| t == "Could not save"));
    }

    #[test]
    fn rapid_edits_save_the_newest_revision_when_the_app_closes() {
        let (mut h, _directory, file) = harness();
        for text in ["First", "Second", "Third"] {
            h.app.model.draft = text.to_owned();
            h.app.dispatch(Msg::Add);
            h.frame(&FrameInput::default());
        }
        drop(h);
        assert_eq!(
            std::fs::read_to_string(&file).unwrap(),
            "- [ ] First\n- [ ] Second\n- [ ] Third\n"
        );
    }

    #[test]
    fn late_save_cannot_replace_a_newer_file() {
        let (h, _directory, file) = harness();
        let saved = &h.app.model.persisted;
        persist(&file, "- [ ] New\n".to_owned(), 2, saved).unwrap();
        persist(&file, "- [ ] Old\n".to_owned(), 1, saved).unwrap();
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "- [ ] New\n");
    }

    #[test]
    fn an_unrelated_markdown_file_is_not_opened_as_a_list() {
        let directory = tempfile::tempdir().unwrap();
        let file = directory.path().join("notes.md");
        let notes = "# Project notes\n- [ ] Review PR\n";
        std::fs::write(&file, notes).unwrap();
        assert!(
            matches!(Tasks::open(file.clone()), Err(error) if error.kind() == io::ErrorKind::InvalidData)
        );
        assert_eq!(std::fs::read_to_string(&file).unwrap(), notes);
    }

    #[test]
    fn outside_edits_are_preserved() {
        let (mut h, _directory, file) = harness();
        let outside = "- [ ] Added outside the app\n";
        std::fs::write(&file, outside).unwrap();
        h.app.model.draft = "My task".to_owned();
        h.app.dispatch(Msg::Add);
        h.frame(&FrameInput::default());
        settle(&mut h);
        assert!(matches!(h.app.model.save, SaveState::Failed(_)));
        assert_eq!(std::fs::read_to_string(&file).unwrap(), outside);
    }

    #[test]
    fn long_lists_can_scroll_to_the_last_task() {
        let (mut h, _directory, _) = harness();
        h.app.model.items = parse(
            &(0..40)
                .map(|n| format!("- [ ] Task {n}\n"))
                .collect::<String>(),
        )
        .unwrap();
        h.frame(&FrameInput::default());
        assert!(!h.texts().iter().any(|text| text == "Task 39"));
        let row = h.app.find_rect("Task 0").unwrap();
        h.frame(&FrameInput {
            mouse: Some(Point::new(row.x + row.w / 2.0, row.y + row.h / 2.0)),
            scroll_y: 40.0 * ROW_HEIGHT,
            ..Default::default()
        });
        assert!(h.texts().iter().any(|text| text == "Task 39"));
    }

    #[test]
    fn idle_frames_are_skipped() {
        let (mut h, _directory, file) = harness();
        h.app.model = sample(file);
        h.frame(&FrameInput::default());
        h.frame(&FrameInput::default());
        assert!(h.frame(&FrameInput::default()).skipped);
    }
}
