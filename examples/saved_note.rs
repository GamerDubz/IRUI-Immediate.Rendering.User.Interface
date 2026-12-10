//! Edit and save a local UTF-8 note without blocking the UI.
//! `cargo run --locked --no-default-features --features window --example saved_note -- note.txt`
//! Omit `--features window` for a read-only headless preview of the same file.
//! App architecture reference: <https://github.com/BriteSnow/rust-gpui-blueprint>.
use irui::*;
use std::{
    fs,
    io::{self, Write},
    path::{Path, PathBuf},
    sync::{Arc, OnceLock},
};

const SIZE: Size = Size { w: 540.0, h: 330.0 };

struct Note {
    path: PathBuf,
    draft: TextEditor,
    saved: Option<String>,
    pending: Option<Arc<PendingSave>>,
    error: Option<String>,
}

impl Note {
    fn open(path: PathBuf) -> io::Result<Self> {
        let saved = read_note(&path)?;
        let path = if saved.is_some() {
            path.canonicalize()?
        } else {
            path
        };
        Ok(Self {
            path,
            draft: TextEditor::new(saved.as_deref().unwrap_or_default().to_owned()),
            saved,
            pending: None,
            error: None,
        })
    }

    fn can_save(&self) -> bool {
        self.pending.is_none() && self.draft.text != self.saved.as_deref().unwrap_or_default()
    }
}

impl Drop for Note {
    fn drop(&mut self) {
        if let Some(pending) = &self.pending {
            if let Err(error) = pending.write(&self.path) {
                eprintln!("Could not save {}: {error}", self.path.display());
            }
        }
    }
}

struct PendingSave {
    text: String,
    previous: Option<String>,
    result: OnceLock<Result<(), String>>,
}

impl PendingSave {
    fn write(&self, path: &Path) -> Result<(), String> {
        // Closing may drop the task before it starts. Finish the same requested save once.
        self.result
            .get_or_init(|| {
                save(path, self.previous.as_deref(), &self.text).map_err(|e| e.to_string())
            })
            .clone()
    }
}

fn read_note(path: &Path) -> io::Result<Option<String>> {
    match fs::read_to_string(path) {
        Ok(text) => Ok(Some(text)),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error),
    }
}

fn save(path: &Path, previous: Option<&str>, text: &str) -> io::Result<()> {
    let parent = path
        .parent()
        .filter(|dir| !dir.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let mut staged = tempfile::NamedTempFile::new_in(parent)?;
    staged.write_all(text.as_bytes())?;
    staged.as_file().sync_all()?;
    let staged = staged.into_temp_path();

    if read_note(path)?.as_deref() != previous {
        return Err(io::Error::other(
            "The note changed on disk. Copy your draft before reopening the file.",
        ));
    }
    if previous.is_some() {
        staged.persist(path)?;
    } else {
        staged.persist_noclobber(path)?;
    }
    Ok(())
}

#[derive(Clone)]
enum Msg {
    Save,
    Saved(Result<(), String>),
}

struct SavedNote;

impl Program for SavedNote {
    type Model = Note;
    type Msg = Msg;

    fn update(note: &mut Note, msg: Msg) -> Task<Msg> {
        match msg {
            Msg::Save if note.can_save() => {
                note.error = None;
                let path = note.path.clone();
                let pending = Arc::new(PendingSave {
                    text: note.draft.text.clone(),
                    previous: note.saved.clone(),
                    result: OnceLock::new(),
                });
                note.pending = Some(Arc::clone(&pending));
                Task::spawn_blocking(move || pending.write(&path), Msg::Saved)
            }
            Msg::Saved(result) => {
                if let Some(pending) = note.pending.take() {
                    match result {
                        Ok(()) => note.saved = Some(pending.text.clone()),
                        Err(error) => note.error = Some(error),
                    }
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
                let status = if note.pending.is_some() {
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
        note.draft.text = "older snapshot".into();
        let _task = SavedNote::update(&mut note, Msg::Save);
        note.draft.text = "newer draft".into();
        let _ = SavedNote::update(&mut note, Msg::Saved(Ok(())));
        assert_eq!(note.draft.text, "newer draft");
        assert_eq!(note.saved.as_deref(), Some("older snapshot"));
        assert!(note.can_save());
    }

    #[test]
    fn preserves_external_edits_and_new_files() {
        for exists_at_open in [false, true] {
            let dir = tempfile::tempdir().unwrap();
            let path = dir.path().join("note.txt");
            if exists_at_open {
                fs::write(&path, "original").unwrap();
            }
            let mut app = TestHarness::<SavedNote>::new(Note::open(path.clone()).unwrap(), SIZE);
            fs::write(&path, "outside edit").unwrap();
            edit(&mut app, "local draft");
            click_save_and_settle(&mut app);

            assert_eq!(fs::read_to_string(&path).unwrap(), "outside edit");
            assert_eq!(app.app.model.draft.text, "local draft");
            assert!(app.texts().iter().any(|s| s == "Save failed; draft kept"));
            assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1);
        }
    }

    #[test]
    fn closing_finishes_the_requested_save() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("note.txt");
        let mut note = Note::open(path.clone()).unwrap();
        note.draft.text = "requested snapshot".into();
        let task = SavedNote::update(&mut note, Msg::Save);
        note.draft.text = "unrequested edit".into();
        drop(task);
        drop(note);
        assert_eq!(fs::read_to_string(path).unwrap(), "requested snapshot");
    }
}
