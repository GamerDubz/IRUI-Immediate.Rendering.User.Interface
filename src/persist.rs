//! Remember app state between runs: settings, window layout, recent files.
//!
//! [`Store`] keeps one JSON file per key in the platform's config folder and
//! writes it atomically (temp file, flush, rename), so a crash mid-save
//! leaves the old file intact. A save whose content did not change since the
//! last load or save is skipped, so calling [`Store::save`] after every
//! `update` costs a serialisation and no disk write.
//!
//! ```no_run
//! use irui::persist::Store;
//! # #[derive(Default, serde::Serialize, serde::Deserialize)]
//! # struct Settings { dark: bool, recent: Vec<String> }
//!
//! let mut store = Store::new("my-app").expect("config folder");
//! let mut settings: Settings = store.load_or_default("settings").expect("load settings");
//! settings.dark = true;
//! store.save("settings", &settings).expect("save");
//! ```
//!
//! Folders: `%APPDATA%\<app>` on Windows, `~/Library/Application Support/<app>`
//! on macOS, `$XDG_CONFIG_HOME/<app>` (or `~/.config/<app>`) elsewhere.
//! `IRUI_CONFIG_DIR` overrides all of them, which tests and portable
//! installs use. Enable with the `persist` feature; your types need
//! `serde::Serialize` / `Deserialize`.

use serde::de::DeserializeOwned;
use serde::Serialize;
use std::collections::HashMap;
use std::fmt;
use std::io::Write;
use std::path::{Path, PathBuf};

/// A load or save failure, with the file it concerns.
#[derive(Debug)]
pub enum PersistError {
    /// Reading or writing the file failed.
    Io(PathBuf, std::io::Error),
    /// The file is not valid JSON for the type, or the value cannot be
    /// serialised.
    Format(PathBuf, serde_json::Error),
}

impl fmt::Display for PersistError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            PersistError::Io(p, e) => write!(f, "{}: {e}", p.display()),
            PersistError::Format(p, e) => write!(f, "{}: {e}", p.display()),
        }
    }
}

impl std::error::Error for PersistError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            PersistError::Io(_, e) => Some(e),
            PersistError::Format(_, e) => Some(e),
        }
    }
}

/// The config folder for `app` on this platform (see the module docs), or
/// `None` when the environment names none.
pub fn config_dir(app: &str) -> Option<PathBuf> {
    let env = |k: &str| {
        std::env::var_os(k)
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
    };
    if let Some(d) = env("IRUI_CONFIG_DIR") {
        return Some(d.join(app));
    }
    let base = if cfg!(windows) {
        env("APPDATA")
    } else if cfg!(target_os = "macos") {
        env("HOME").map(|h| h.join("Library").join("Application Support"))
    } else {
        env("XDG_CONFIG_HOME").or_else(|| env("HOME").map(|h| h.join(".config")))
    };
    base.map(|b| b.join(app))
}

fn hash(bytes: &[u8]) -> u64 {
    irui_core::core::fnv1a(0xcbf2_9ce4_8422_2325, bytes)
}

/// A folder of JSON documents, one per key.
#[derive(Debug, Clone)]
pub struct Store {
    dir: PathBuf,
    saved: HashMap<String, u64>,
}

impl Store {
    /// The store for `app` in the platform config folder. Fails only when
    /// no folder can be named (no `HOME`/`APPDATA`); the folder itself is
    /// created on the first save.
    pub fn new(app: &str) -> std::io::Result<Self> {
        check_key(app);
        config_dir(app).map(Self::at).ok_or_else(|| {
            std::io::Error::new(
                std::io::ErrorKind::NotFound,
                "no config folder: set HOME, APPDATA or IRUI_CONFIG_DIR",
            )
        })
    }

    /// A store in `dir`.
    pub fn at(dir: impl Into<PathBuf>) -> Self {
        Self {
            dir: dir.into(),
            saved: HashMap::new(),
        }
    }

    /// The folder this store uses.
    pub fn dir(&self) -> &Path {
        &self.dir
    }

    /// The file that holds `key`.
    pub fn path(&self, key: &str) -> PathBuf {
        check_key(key);
        self.dir.join(format!("{key}.json"))
    }

    /// Load `key`. `Ok(None)` when it was never saved.
    pub fn load<T: DeserializeOwned>(&mut self, key: &str) -> Result<Option<T>, PersistError> {
        self.load_inner(key, false)
    }

    fn load_inner<T: DeserializeOwned>(
        &mut self,
        key: &str,
        recover: bool,
    ) -> Result<Option<T>, PersistError> {
        let path = self.path(key);
        let bytes = match std::fs::read(&path) {
            Ok(b) => b,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                self.saved.remove(key);
                return Ok(None);
            }
            Err(e) => return Err(PersistError::Io(path, e)),
        };
        match serde_json::from_slice(&bytes) {
            Ok(value) => {
                self.saved.insert(key.to_owned(), hash(&bytes));
                Ok(Some(value))
            }
            Err(_) if recover => {
                backup_corrupt(&path, &bytes).map_err(|e| PersistError::Io(path, e))?;
                self.saved.remove(key);
                Ok(None)
            }
            Err(e) => Err(PersistError::Format(path, e)),
        }
    }

    /// Load `key`, or use `T::default()` when it was never saved or cannot be decoded.
    /// Before recovering, copy the original bytes to `<key>.json.bad` (or a numbered
    /// backup) without replacing a previous backup. The original stays in place until
    /// a save. Returns read and backup errors so the caller can choose how to proceed.
    pub fn load_or_default<T: DeserializeOwned + Default>(
        &mut self,
        key: &str,
    ) -> Result<T, PersistError> {
        self.load_inner(key, true).map(Option::unwrap_or_default)
    }

    /// Save `value` under `key`. Returns `Ok(false)` without touching the
    /// disk when the JSON equals what was last loaded or saved for `key`.
    pub fn save<T: Serialize + ?Sized>(
        &mut self,
        key: &str,
        value: &T,
    ) -> Result<bool, PersistError> {
        let path = self.path(key);
        let mut bytes =
            serde_json::to_vec_pretty(value).map_err(|e| PersistError::Format(path.clone(), e))?;
        bytes.push(b'\n');
        let h = hash(&bytes);
        if self.saved.get(key) == Some(&h) {
            return Ok(false);
        }
        write_atomic(&path, &bytes).map_err(|e| PersistError::Io(path, e))?;
        self.saved.insert(key.to_owned(), h);
        Ok(true)
    }

    /// Delete `key`'s file. Returns whether it existed.
    pub fn remove(&mut self, key: &str) -> Result<bool, PersistError> {
        let path = self.path(key);
        self.saved.remove(key);
        match std::fs::remove_file(&path) {
            Ok(()) => Ok(true),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(false),
            Err(e) => Err(PersistError::Io(path, e)),
        }
    }
}

fn check_key(key: &str) {
    assert!(
        !key.is_empty()
            && !key.starts_with('.')
            && key
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.')),
        "persist key {key:?}: use ASCII letters, digits, '_', '-' and '.'"
    );
}

fn temporary_write(path: &Path, bytes: &[u8]) -> std::io::Result<tempfile::NamedTempFile> {
    let dir = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    std::fs::create_dir_all(dir)?;
    let mut file = tempfile::NamedTempFile::new_in(dir)?;
    file.write_all(bytes)?;
    file.as_file().sync_all()?;
    Ok(file)
}

fn write_atomic(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    // Close the temp handle before publishing it, so Windows can replace it again.
    temporary_write(path, bytes)?
        .into_temp_path()
        .persist(path)?;
    Ok(())
}

fn backup_corrupt(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let mut temp = temporary_write(path, bytes)?.into_temp_path();
    let mut index = 0;
    loop {
        let backup = if index == 0 {
            path.with_extension("json.bad")
        } else {
            path.with_extension(format!("json.bad.{index}"))
        };
        match temp.persist_noclobber(&backup) {
            Ok(_) => return Ok(()),
            Err(e) if e.error.kind() == std::io::ErrorKind::AlreadyExists => {
                if std::fs::read(&backup).is_ok_and(|previous| previous == bytes) {
                    return Ok(());
                }
                temp = e.path;
                index += 1;
            }
            Err(e) => return Err(e.error),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde::Deserialize;

    #[derive(Debug, Default, PartialEq, Serialize, Deserialize)]
    struct Settings {
        dark: bool,
        zoom: f32,
        recent: Vec<String>,
    }

    #[test]
    fn roundtrip_and_skip_unchanged() {
        let scratch = tempfile::tempdir().unwrap();
        let dir = scratch.path();
        let mut s = Store::at(dir);
        assert_eq!(s.load::<Settings>("settings").unwrap(), None);
        let mut v = Settings {
            dark: true,
            zoom: 1.25,
            recent: vec!["a.txt".into()],
        };
        assert!(s.save("settings", &v).unwrap());
        assert!(!s.save("settings", &v).unwrap(), "unchanged: no write");
        v.zoom = 2.0;
        assert!(s.save("settings", &v).unwrap());
        // A fresh store reads it back and knows it is current.
        let mut s2 = Store::at(dir);
        assert_eq!(s2.load::<Settings>("settings").unwrap(), Some(v));
        let same: Settings = Store::at(dir).load_or_default("settings").unwrap();
        assert!(!s2.save("settings", &same).unwrap());
        assert!(std::fs::read_dir(dir)
            .unwrap()
            .all(|e| { !e.unwrap().file_name().to_string_lossy().contains(".tmp") }));
        assert!(s2.remove("settings").unwrap() && !s2.remove("settings").unwrap());
    }

    #[test]
    fn corrupt_file_is_kept_aside() {
        let scratch = tempfile::tempdir().unwrap();
        let dir = scratch.path();
        std::fs::write(dir.join("settings.json"), "{ not json").unwrap();
        let mut s = Store::at(dir);
        assert!(matches!(
            s.load::<Settings>("settings"),
            Err(PersistError::Format(..))
        ));
        let previous = dir.join("settings.json.bad");
        std::fs::write(&previous, "previous backup").unwrap();
        let v: Settings = s.load_or_default("settings").unwrap();
        assert_eq!(v, Settings::default());
        assert_eq!(
            std::fs::read_to_string(s.path("settings")).unwrap(),
            "{ not json"
        );
        assert!(s.save("settings", &v).unwrap());
        assert_eq!(
            std::fs::read_to_string(previous).unwrap(),
            "previous backup"
        );
        assert_eq!(
            std::fs::read_to_string(dir.join("settings.json.bad.1")).unwrap(),
            "{ not json"
        );
    }

    #[test]
    fn separate_writers_commit_complete_json() {
        let scratch = tempfile::tempdir().unwrap();
        let dir = scratch.path();
        let barrier = std::sync::Barrier::new(2);
        let values = ["a".repeat(64 * 1024), "b".repeat(64 * 1024)];
        std::thread::scope(|scope| {
            for value in &values {
                let barrier = &barrier;
                scope.spawn(move || {
                    let mut store = Store::at(dir);
                    barrier.wait();
                    assert!(store.save("shared", value).unwrap());
                });
            }
        });
        let value = Store::at(dir).load::<String>("shared").unwrap().unwrap();
        assert!(values.contains(&value));
        assert_eq!(std::fs::read_dir(dir).unwrap().count(), 1);
    }

    #[test]
    #[should_panic(expected = "persist key")]
    fn keys_cannot_escape_the_folder() {
        Store::at("x").path("../etc/passwd");
    }

    #[test]
    fn config_dir_names_the_app() {
        // Whatever the platform, the app name is the last component.
        if let Some(d) = config_dir("irui-test") {
            assert_eq!(d.file_name().unwrap(), "irui-test");
        }
    }
}
