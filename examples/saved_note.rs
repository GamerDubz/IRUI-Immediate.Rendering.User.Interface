//! Edit and save a local UTF-8 note without blocking the UI.
//! `cargo run --locked --no-default-features --features window --example saved_note -- note.txt`
//! Omit `--features window` for a read-only headless preview of the same file.
//! App architecture reference: <https://github.com/BriteSnow/rust-gpui-blueprint>.
use irui::*;
use std::{
    fs,
    io::{self, Write},
    path::{Path, PathBuf},
};

const SIZE: Size = Size { w: 540.0, h: 330.0 };

struct Note {
    path: PathBuf,
    draft: TextEditor,
    saved: String,
    saving: bool,
    error: Option<String>,
}

impl Note {
    fn open(path: PathBuf) -> io::Result<Self> {
        let saved = match fs::read_to_string(&path) {
            Ok(text) => text,
            Err(e) if e.kind() == io::ErrorKind::NotFound => String::new(),
            Err(e) => return Err(e),
        };
        Ok(Self {
            path,
            draft: TextEditor::new(saved.clone()),
            saved,
            saving: false,
            error: None,
        })
    }

    fn can_save(&self) -> bool {
        !self.saving && self.draft.text != self.saved
    }
}

fn save(path: &Path, text: &str) -> io::Result<()> {
    // Publish only after the complete snapshot has been written. Never remove
    // a temp file that this attempt did not create.
    let mut name = path
        .file_name()
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "note needs a file name"))?
        .to_os_string();
    name.push(format!(".{}.tmp", std::process::id()));
    let temp = path.with_file_name(name);
    let mut file = fs::File::create_new(&temp)?;
    let result = file
        .write_all(text.as_bytes())
        .and_then(|()| file.sync_all());
    drop(file);
    let result = result.and_then(|()| fs::rename(&temp, path));
    if result.is_err() {
        let _ = fs::remove_file(&temp);
    }
    result
}

#[derive(Clone)]
enum Msg {
    Save,
    Saved(Result<String, String>),
}

struct SavedNote;

impl Program for SavedNote {
    type Model = Note;
    type Msg = Msg;

    fn update(note: &mut Note, msg: Msg) -> Task<Msg> {
        match msg {
            Msg::Save if note.can_save() => {
                note.saving = true;
                note.error = None;
                let path = note.path.clone();
                let snapshot = note.draft.text.clone();
                Task::spawn_blocking(
                    move || {
                        save(&path, &snapshot)
                            .map(|()| snapshot)
                            .map_err(|e| e.to_string())
                    },
                    Msg::Saved,
                )
            }
            Msg::Saved(result) => {
                note.saving = false;
                match result {
                    Ok(snapshot) => note.saved = snapshot,
                    Err(error) => note.error = Some(error),
                }
                Task::none()
            }
            Msg::Save => Task::none(),
        }
    }

    fn view(note: &mut Note, ui: &mut Ui<'_, Msg>) {
        ui.column(
            Style::default().padding_all(16.0).gap(8.0).grow(1.0),
            |ui| {
                ui.label("Saved note");
                ui.text_editor(
                    &mut note.draft,
                    "Write a note…",
                    Style::default().height(220.0).grow(1.0),
                );
                ui.add(
                    Button::new("Save")
                        .focusable(true)
                        .on_press_maybe(note.can_save().then_some(Msg::Save)),
                );
                let status = if note.saving {
                    "Saving…"
                } else if note.error.is_some() {
                    "Save failed; draft kept"
                } else if note.can_save() {
                    "Unsaved changes"
                } else {
                    "No unsaved changes"
                };
                ui.label(status);
                if let Some(error) = &note.error {
                    ui.label(error);
                }
            },
        );
    }
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let path = std::env::args_os()
        .nth(1)
        .ok_or("usage: saved_note <path>")?;
    let note = Note::open(path.into())?;

    #[cfg(feature = "window")]
    run_windowed::<SavedNote>(note, "IRUI saved note", SIZE)?;

    #[cfg(not(feature = "window"))]
    {
        let app = TestHarness::<SavedNote>::new(note, SIZE);
        println!("{}", app.app.model.draft.text);
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn edit(app: &mut TestHarness<SavedNote>, text: &str) {
        app.press(KeyAction::Tab);
        app.command(EditCommand::SelectAll);
        app.paste(text);
        assert_eq!(app.app.model.draft.text, text);
    }

    fn click_save_and_settle(app: &mut TestHarness<SavedNote>) {
        assert!(app.click_text("Save"));
        assert!(app.app.settle(std::time::Duration::from_secs(5)));
        app.frame(&FrameInput::default());
        assert_eq!(app.app.effects_in_flight(), 0);
        assert_eq!(app.app.wake_deadline(), None);
    }

    #[test]
    fn saves_an_edit_and_reopens_it() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("note.txt");
        fs::write(&path, "old note").unwrap();
        let mut app = TestHarness::<SavedNote>::new(Note::open(path.clone()).unwrap(), SIZE);
        edit(&mut app, "new note\nsecond line");
        click_save_and_settle(&mut app);
        assert!(app.texts().iter().any(|s| s == "No unsaved changes"));
        assert_eq!(
            Note::open(path).unwrap().draft.text,
            "new note\nsecond line"
        );
    }

    #[test]
    fn failed_save_preserves_draft_and_can_be_retried() {
        let dir = tempfile::tempdir().unwrap();
        let parent = dir.path().join("not-yet-created");
        let path = parent.join("note.txt");
        let mut app = TestHarness::<SavedNote>::new(Note::open(path.clone()).unwrap(), SIZE);
        edit(&mut app, "keep this draft");
        click_save_and_settle(&mut app);
        assert!(app.texts().iter().any(|s| s == "Save failed; draft kept"));
        assert_eq!(app.app.model.draft.text, "keep this draft");
        assert!(!path.exists());

        fs::create_dir(parent).unwrap();
        click_save_and_settle(&mut app);
        assert!(app.texts().iter().any(|s| s == "No unsaved changes"));
        assert_eq!(fs::read_to_string(path).unwrap(), "keep this draft");
    }

    #[test]
    fn save_completion_does_not_overwrite_a_newer_edit() {
        let dir = tempfile::tempdir().unwrap();
        let mut note = Note::open(dir.path().join("note.txt")).unwrap();
        note.draft.text = "newer draft".into();
        note.saving = true;
        let _ = SavedNote::update(&mut note, Msg::Saved(Ok("older snapshot".into())));
        assert_eq!(note.draft.text, "newer draft");
        assert_eq!(note.saved, "older snapshot");
        assert!(note.can_save());
    }
}
